//! Każdy kod: kontury → obraz → niezależny dekoder (ADR 0020 §5).

use bc_codes::{layout, CodeSpec, Laid, Symbology};
use rxing::{BarcodeFormat, DecodeHints, RXingResultMetadataType};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// Obraz wypalonego kodu. `growth` = o ile mm plamka poszerza każdą krawędź.
fn burn(l: &Laid, invert: bool, growth: f64, scale: f64) -> (Vec<u8>, u32, u32) {
    let margin = 3.0 * scale;
    let (w, h) = (
        (l.size[0] * scale + 2.0 * margin).ceil() as u32,
        (l.size[1] * scale + 2.0 * margin).ceil() as u32,
    );
    let mut px = Pixmap::new(w, h).unwrap();
    // ciemny ślad na jasnym materiale albo jasny ślad na ciemnym (anodowane aluminium)
    let (ground, mark) = if invert { (30, 230) } else { (230, 30) };
    px.fill(tiny_skia::Color::from_rgba8(ground, ground, ground, 255));
    let mut b = PathBuilder::new();
    let at = |p: bc_geom::Point| {
        (
            (p.x * scale + margin) as f32,
            (h as f64 - p.y * scale - margin) as f32,
        )
    };
    for ring in bc_geom::flatten(&l.path, 0.005) {
        for (i, p) in ring.iter().enumerate() {
            let (x, y) = at(*p);
            if i == 0 {
                b.move_to(x, y);
            } else {
                b.line_to(x, y);
            }
        }
        b.close();
    }
    let path = b.finish().expect("kontury");
    let mut paint = Paint::default();
    paint.set_color_rgba8(mark, mark, mark, 255);
    px.fill_path(
        &path,
        &paint,
        FillRule::EvenOdd,
        Transform::identity(),
        None,
    );
    if growth > 0.0 {
        let stroke = Stroke {
            width: (2.0 * growth * scale) as f32,
            ..Stroke::default()
        };
        px.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
    (px.data().chunks(4).map(|c| c[0]).collect(), w, h)
}

fn format_of(s: Symbology) -> BarcodeFormat {
    use Symbology as S;
    match s {
        S::Code128 | S::Gs1_128 => BarcodeFormat::CODE_128,
        S::Code39 => BarcodeFormat::CODE_39,
        S::Code93 => BarcodeFormat::CODE_93,
        S::Ean8 => BarcodeFormat::EAN_8,
        S::Ean13 => BarcodeFormat::EAN_13,
        S::UpcA => BarcodeFormat::UPC_A,
        S::UpcE => BarcodeFormat::UPC_E,
        S::Itf => BarcodeFormat::ITF,
        S::Codabar => BarcodeFormat::CODABAR,
        S::Qr => BarcodeFormat::QR_CODE,
        S::DataMatrix | S::Gs1DataMatrix => BarcodeFormat::DATA_MATRIX,
        S::Pdf417 => BarcodeFormat::PDF_417,
        S::Aztec => BarcodeFormat::AZTEC,
        S::MaxiCode => BarcodeFormat::MAXICODE,
        S::AprilTag | S::Aruco => panic!("rxing nie czyta znaczników"),
    }
}

/// Dekoder MaxiCode dzieli prostokąt ciemnych pikseli na siatkę 30 × 33 i nie szuka kodu na
/// obrazie: obcinamy margines z cichą strefą i zaznaczamy dwa narożniki pola.
fn crop(luma: &[u8], w: u32, h: u32, scale: f64) -> (Vec<u8>, u32, u32) {
    // margines 3 mm i cicha strefa jednego modułu (6 pikseli)
    let edge = (3.0 * scale + 6.0).round() as usize;
    let (cw, ch) = (w as usize - 2 * edge, h as usize - 2 * edge);
    let mut out = Vec::with_capacity(cw * ch);
    for row in luma.chunks(w as usize).skip(edge).take(ch) {
        out.extend_from_slice(&row[edge..edge + cw]);
    }
    out[0] = 0;
    out[cw * ch - 1] = 0;
    (out, cw as u32, ch as u32)
}

fn read(spec: &CodeSpec, growth: f64) -> Result<rxing::RXingResult, String> {
    let l = layout(spec).map_err(|e| e.to_string())?;
    // 6 pikseli na moduł
    let scale = 6.0 / spec.module;
    let (mut luma, mut w, mut h) = burn(&l, spec.invert, growth, scale);
    if spec.symbology == Symbology::MaxiCode {
        (luma, w, h) = crop(&luma, w, h, scale);
    }
    let mut hints = DecodeHints {
        AllowedLengths: Some((2..=40).step_by(2).collect()),
        AssumeGs1: Some(spec.symbology == Symbology::Gs1_128),
        // MaxiCode: bez detektora obrotu, prosto z pikseli
        TryHarder: Some(spec.symbology != Symbology::MaxiCode),
        ..DecodeHints::default()
    };
    rxing::helpers::detect_in_luma_with_hints(
        luma,
        w,
        h,
        Some(format_of(spec.symbology)),
        &mut hints,
    )
    .map_err(|e| format!("{:?}: {e:?}", spec.symbology))
}

/// Zwykły, odwrócony i kompensowany kod niosą tę samą treść.
fn check(spec: CodeSpec, expected: &str) {
    for invert in [false, true] {
        for compensation in [0.0, spec.module * 0.2] {
            let s = CodeSpec {
                invert,
                compensation,
                ..spec.clone()
            };
            let r = read(&s, compensation).unwrap_or_else(|e| {
                panic!(
                    "{e} (inwersja {invert}, kompensacja {compensation}, treść {:?})",
                    s.data
                )
            });
            assert_eq!(
                r.getText(),
                expected,
                "inwersja {invert}, kompensacja {compensation}"
            );
        }
    }
}

fn spec(s: Symbology, data: &str) -> CodeSpec {
    CodeSpec::new(s, data)
}

fn fails(s: Symbology, data: &str, part: &str) {
    let e = layout(&spec(s, data)).expect_err(data).to_string();
    assert!(e.contains(part), "{e}");
}

// ---------- kody 1D ----------

#[test]
fn req_05_037_code128() {
    check(spec(Symbology::Code128, "BurnCraft-128"), "BurnCraft-128");
    // pary cyfr w zestawie C, litery w B, znaki sterujące w A
    check(spec(Symbology::Code128, "AB12345678cd"), "AB12345678cd");
    check(spec(Symbology::Code128, "12345"), "12345");
    check(spec(Symbology::Code128, "A\tb"), "A\tb");
    // same cyfry są krótsze niż tyle samo liter
    let w = |d| layout(&spec(Symbology::Code128, d)).unwrap().size[0];
    assert!(w("12345678") < w("ABCDEFGH"));
    fails(Symbology::Code128, "żółw", "ASCII");
    fails(Symbology::Code128, "", "pust");
}

#[test]
fn req_05_038_code39() {
    check(
        spec(Symbology::Code39, "K40-LASER $/+%."),
        "K40-LASER $/+%.",
    );
    fails(Symbology::Code39, "małe", "Code 39");
    let with = CodeSpec {
        check: true,
        ..spec(Symbology::Code39, "CODE39")
    };
    // suma: C12 O24 D13 E14 3 9 = 75 → 75 mod 43 = 32 → W
    check(with, "CODE39W");
}

#[test]
fn req_05_039_code93() {
    check(spec(Symbology::Code93, "TEST93"), "TEST93");
    check(
        spec(Symbology::Code93, "Pełne".replace('ł', "l").as_str()),
        "Pelne",
    );
    check(spec(Symbology::Code93, "a@b.pl/?x=1"), "a@b.pl/?x=1");
}

#[test]
fn req_05_040_ean8() {
    check(spec(Symbology::Ean8, "9638507"), "96385074");
    check(spec(Symbology::Ean8, "96385074"), "96385074");
    fails(Symbology::Ean8, "96385075", "cyfra kontrolna");
}

#[test]
fn req_05_041_ean13() {
    check(spec(Symbology::Ean13, "590123412345"), "5901234123457");
    check(spec(Symbology::Ean13, "4006381333931"), "4006381333931");
    fails(Symbology::Ean13, "4006381333932", "cyfra kontrolna");
    fails(Symbology::Ean13, "12345", "12 albo 13");
    // każda pierwsza cyfra ma inny układ zestawów
    for first in 0..10 {
        let d = format!("{first}00638133393");
        let r = read(&spec(Symbology::Ean13, &d), 0.0).unwrap();
        assert!(r.getText().starts_with(&d), "{first}: {}", r.getText());
    }
}

#[test]
fn req_05_042_upc_a() {
    check(spec(Symbology::UpcA, "03600029145"), "036000291452");
    fails(Symbology::UpcA, "036000291453", "cyfra kontrolna");
}

#[test]
fn req_05_043_upc_e() {
    check(spec(Symbology::UpcE, "01234565"), "01234565");
    // wszystkie sposoby skracania (ostatnia cyfra 0–9)
    for last in 0..10 {
        let r = read(&spec(Symbology::UpcE, &format!("012345{last}")), 0.0).unwrap();
        assert!(r.getText().starts_with(&format!("012345{last}")), "{last}");
    }
    fails(Symbology::UpcE, "2123456", "0 albo 1");
}

#[test]
fn req_05_044_itf() {
    check(spec(Symbology::Itf, "00123456789012"), "00123456789012");
    fails(Symbology::Itf, "123", "parzyst");
    let with = CodeSpec {
        check: true,
        ..spec(Symbology::Itf, "1540014128876")
    };
    check(with, "15400141288763");
}

#[test]
fn req_05_045_codabar() {
    check(spec(Symbology::Codabar, "1234-5678$"), "1234-5678$");
    check(spec(Symbology::Codabar, "B40156C"), "40156");
    fails(Symbology::Codabar, "12X", "Codabar");
}

#[test]
fn req_05_046_gs1_128() {
    // po polu zmiennej długości (10) stoi FNC1, po stałej (01) nie
    check(
        spec(Symbology::Gs1_128, "(01)05901234123457(10)PARTIA7(21)123"),
        "]C1010590123412345710PARTIA7\u{1d}21123",
    );
    fails(Symbology::Gs1_128, "(01)05901234123458", "cyfra kontrolna");
    fails(Symbology::Gs1_128, "(01)123", "14");
    fails(Symbology::Gs1_128, "0105901234123457", "nawias");
}

// ---------- kody 2D ----------

#[test]
fn req_05_047_qr_with_error_correction_levels() {
    for level in ["L", "M", "Q", "H"] {
        let s = CodeSpec {
            correction: Some(level.into()),
            ..spec(Symbology::Qr, "https://example.com/Zażółć")
        };
        let r = read(&s, 0.0).unwrap();
        assert_eq!(r.getText(), "https://example.com/Zażółć");
        let got = &r.getRXingResultMetadata()[&RXingResultMetadataType::ERROR_CORRECTION_LEVEL];
        assert!(
            format!("{got:?}").contains(&format!("\"{level}\"")),
            "{level}: {got:?}"
        );
    }
    check(spec(Symbology::Qr, "0123456789012345"), "0123456789012345");
    check(spec(Symbology::Qr, "K40 LASER"), "K40 LASER");
    // wyższy poziom = więcej modułów
    let n = |l: &str| {
        let s = CodeSpec {
            correction: Some(l.into()),
            ..spec(Symbology::Qr, "korekcja błędów kosztuje miejsce")
        };
        layout(&s).unwrap().modules[0]
    };
    assert!(n("H") > n("L"));
    let bad = CodeSpec {
        correction: Some("X".into()),
        ..spec(Symbology::Qr, "a")
    };
    assert!(layout(&bad).unwrap_err().to_string().contains("L, M, Q"));
}

/// Wszystkie 40 wersji i 4 poziomy: treść dokładnie wypełnia symbol.
#[test]
fn req_05_047_qr_all_versions() {
    use rxing::common::BitMatrix;
    use rxing::qrcode::decoder::qrcode_decoder;
    for version in 1..=40u32 {
        for level in ["L", "M", "Q", "H"] {
            let data = "7".repeat(bc_codes::qr::digits_capacity(version, level).unwrap());
            let m = bc_codes::qr::encode(data.as_bytes(), level).unwrap();
            assert_eq!(m.width, 17 + 4 * version as usize, "{version}{level}");
            let mut bits = BitMatrix::with_single_dimension(m.width as u32).unwrap();
            for y in 0..m.height {
                for x in 0..m.width {
                    if m.get(x, y) {
                        bits.set(x as u32, y as u32);
                    }
                }
            }
            let r = qrcode_decoder::decode_bitmatrix(&bits)
                .unwrap_or_else(|e| panic!("{version}{level}: {e:?}"));
            assert_eq!(r.getText(), data, "{version}{level}");
        }
    }
}

#[test]
fn req_05_048_data_matrix() {
    check(spec(Symbology::DataMatrix, "BC-2026/0001"), "BC-2026/0001");
    check(spec(Symbology::DataMatrix, "123456"), "123456");
    check(spec(Symbology::DataMatrix, "Łódź"), "Łódź");
    // coraz dłuższa treść przechodzi przez wszystkie rozmiary, także z wieloma blokami
    let mut sizes = std::collections::BTreeSet::new();
    for n in [
        1, 4, 8, 12, 18, 22, 30, 36, 44, 62, 86, 114, 144, 174, 204, 280, 368, 456, 576, 696, 816,
        1050, 1304, 1558,
    ] {
        let data: String = (0..n).map(|i| (b'A' + (i % 26) as u8) as char).collect();
        let s = CodeSpec {
            module: 0.5,
            ..spec(Symbology::DataMatrix, &data)
        };
        sizes.insert(layout(&s).unwrap().modules[0]);
        let r = read(&s, 0.0).unwrap_or_else(|e| panic!("{n}: {e}"));
        assert_eq!(r.getText(), data, "{n}");
    }
    assert_eq!(sizes.len(), 24);
}

#[test]
fn req_05_049_gs1_data_matrix() {
    let s = spec(Symbology::Gs1DataMatrix, "(01)05901234123457(10)A1(21)7");
    let r = read(&s, 0.0).unwrap();
    assert!(
        r.getText().ends_with("010590123412345710A1\u{1d}217"),
        "{:?}",
        r.getText()
    );
    // identyfikator symbologii: Data Matrix z FNC1 na początku
    let id = format!(
        "{:?}",
        r.getRXingResultMetadata()
            .get(&RXingResultMetadataType::SYMBOLOGY_IDENTIFIER)
    );
    assert!(id.contains("]d2"), "{id}");
    for (invert, compensation) in [(true, 0.0), (false, 0.1), (true, 0.1)] {
        let s = CodeSpec {
            invert,
            compensation,
            ..s.clone()
        };
        assert_eq!(read(&s, compensation).unwrap().getText(), r.getText());
    }
}

#[test]
fn req_05_050_pdf417() {
    check(
        spec(Symbology::Pdf417, "PDF417 text; Mixed 123, (ok)?"),
        "PDF417 text; Mixed 123, (ok)?",
    );
    check(
        spec(Symbology::Pdf417, "Zażółć gęślą jaźń"),
        "Zażółć gęślą jaźń",
    );
    check(
        spec(
            Symbology::Pdf417,
            "12345678901234567890123456789012345678901234567890",
        ),
        "12345678901234567890123456789012345678901234567890",
    );
    for level in 0..=8 {
        for columns in [3, 6] {
            let s = CodeSpec {
                correction: Some(level.to_string()),
                columns: Some(columns),
                ..spec(Symbology::Pdf417, "Poziom korekcji i liczba kolumn")
            };
            match read(&s, 0.0) {
                Ok(r) => assert_eq!(r.getText(), "Poziom korekcji i liczba kolumn"),
                // 512 słów korekcji nie mieści się w 3 kolumnach × 90 wierszy
                Err(e) => assert!(level >= 7 && e.contains("kolumn"), "{level}/{columns}: {e}"),
            }
        }
    }
}

#[test]
fn req_05_051_aztec() {
    check(
        spec(Symbology::Aztec, "Aztec 12.5, [ok] {~}"),
        "Aztec 12.5, [ok] {~}",
    );
    check(spec(Symbology::Aztec, "Zażółć"), "Zażółć");
    // od najmniejszego symbolu po pełne, z liniami odniesienia
    let mut sizes = std::collections::BTreeSet::new();
    for n in [1, 10, 25, 50, 90, 150, 300, 600, 900, 1500] {
        let data: String = (0..n)
            .map(|i| b"abcXYZ 0123.,\x01!"[(i * 7 + i / 15) % 15] as char)
            .collect();
        let s = spec(Symbology::Aztec, &data);
        sizes.insert(layout(&s).unwrap().modules[0]);
        let r = read(&s, 0.0).unwrap_or_else(|e| panic!("{n}: {e}"));
        assert_eq!(r.getText(), data, "{n}");
    }
    assert!(sizes.len() >= 8, "{sizes:?}");
}

#[test]
fn req_05_052_maxi_code() {
    for (data, text) in [
        ("MAXICODE 93 ZNAKI", "MAXICODE 93 ZNAKI"),
        (
            "Male i WIELKIE litery, 123456789012 oraz znaki: @!?",
            "Male i WIELKIE litery, 123456789012 oraz znaki: @!?",
        ),
        ("Größe à é", "Größe à é"),
    ] {
        check(spec(Symbology::MaxiCode, data), text);
    }
    let strong = CodeSpec {
        correction: Some("5".into()),
        ..spec(Symbology::MaxiCode, "TRYB 5")
    };
    check(strong, "TRYB 5");
    fails(Symbology::MaxiCode, "żółw", "Latin-1");
    fails(Symbology::MaxiCode, &"A1".repeat(60), "93");
}

// ---------- znaczniki ----------

/// Moduły znacznika odczytane z obrazu (1 = jasny), bez cichej strefy.
fn cells(s: &CodeSpec) -> Vec<Vec<bool>> {
    let l = layout(s).unwrap();
    let scale = 10.0 / s.module;
    let (luma, w, h) = burn(&l, s.invert, s.compensation, scale);
    let n = l.modules[0] as usize;
    let quiet = (l.size[0] / s.module).round() as usize - n;
    let at = |i: usize| (3.0 * scale + (quiet as f64 / 2.0 + i as f64 + 0.5) * 10.0) as u32;
    (0..n)
        .map(|r| {
            (0..n)
                .map(|c| luma[((at(r) + (h - w)) * w + at(c)) as usize] > 128)
                .collect()
        })
        .collect()
}

fn inner(c: &[Vec<bool>]) -> u64 {
    let n = c.len();
    // ramka: wszystkie moduły ciemne
    assert!(c[0].iter().chain(&c[n - 1]).all(|m| !m));
    assert!(c.iter().all(|r| !r[0] && !r[n - 1]));
    c[1..n - 1]
        .iter()
        .flat_map(|r| r[1..n - 1].iter())
        .fold(0, |a, b| (a << 1) | u64::from(*b))
}

#[test]
fn req_05_053_april_tag() {
    // wzory opublikowane przez autorów AprilTag; w OpenCV znacznik jest obrócony o 180°
    for (family, id, published) in [
        ("16h5", "0", 0x231b_u64),
        ("25h9", "0", 0x155cbf1),
        ("36h11", "0", 0xd5d628584),
        ("36h11", "1", 0xd97f18b49),
    ] {
        for (invert, compensation) in [(false, 0.0), (true, 0.2)] {
            let s = CodeSpec {
                family: Some(family.into()),
                invert,
                compensation,
                ..spec(Symbology::AprilTag, id)
            };
            let c = cells(&s);
            let bits = (c.len() - 2) * (c.len() - 2);
            let turned = inner(&c).reverse_bits() >> (64 - bits);
            assert_eq!(turned, published, "{family}/{id}");
        }
    }
    let mut s = spec(Symbology::AprilTag, "587");
    assert!(layout(&s).unwrap_err().to_string().contains("0–586"));
    s.data = "abc".into();
    assert!(layout(&s).unwrap_err().to_string().contains("numer"));
}

#[test]
fn req_05_054_aruco() {
    // klasyczny ArUco: każdy wiersz to 2 bity numeru zapisane jednym z czterech słów
    let words = [0b10000u64, 0b10111, 0b01001, 0b01110];
    for id in [0u64, 7, 512, 1023] {
        let s = CodeSpec {
            family: Some("aruco".into()),
            ..spec(Symbology::Aruco, &id.to_string())
        };
        let want = (0..5).fold(0, |a, r| a << 5 | words[(id >> (8 - 2 * r) & 3) as usize]);
        assert_eq!(inner(&cells(&s)), want, "{id}");
    }
    for (family, n) in [("4x4", 6), ("5x5", 7), ("6x6", 8), ("7x7", 9)] {
        let s = CodeSpec {
            family: Some(family.into()),
            ..spec(Symbology::Aruco, "999")
        };
        assert_eq!(cells(&s).len(), n);
    }
    let bad = CodeSpec {
        family: Some("8x8".into()),
        ..spec(Symbology::Aruco, "0")
    };
    assert!(layout(&bad).unwrap_err().to_string().contains("4x4"));
}

/// Znaczniki jednej rodziny różnią się przy każdym obrocie (inaczej detektor by je pomylił).
#[test]
fn req_05_053_marker_tables_are_distinct() {
    for (family, distance) in [
        ("16h5", 5),
        ("25h9", 9),
        ("36h11", 11),
        ("4x4", 2),
        ("6x6", 9),
    ] {
        let (bits, codes) = bc_codes::markers::family(family).unwrap();
        let turn = |c: u64| {
            (0..bits * bits).fold(0u64, |a, i| {
                let (r, q) = (i / bits, i % bits);
                a << 1 | c >> (bits * bits - 1 - ((bits - 1 - q) * bits + r)) & 1
            })
        };
        for (i, a) in codes.iter().enumerate().take(200) {
            let mut t = *a;
            for k in 0..4 {
                for (j, b) in codes.iter().enumerate().take(200) {
                    if (k, i) != (0, j) {
                        let d = (t ^ b).count_ones();
                        assert!(d >= distance, "{family}: {i} i {j}, obrót {k}: {d}");
                    }
                }
                t = turn(t);
            }
        }
    }
}

// ---------- parametry ----------

#[test]
fn req_05_055_module_size() {
    for s in Symbology::ALL {
        let data = sample(s);
        let at = |module| {
            layout(&CodeSpec {
                module,
                ..spec(s, data)
            })
            .unwrap()
        };
        let (a, b) = (at(0.4), at(0.8));
        assert!((b.size[0] / a.size[0] - 2.0).abs() < 1e-9, "{s:?}");
        assert_eq!(a.modules, b.modules);
    }
    for bad in [0.0, -1.0, f64::NAN, 1e9] {
        assert!(layout(&CodeSpec {
            module: bad,
            ..spec(Symbology::Qr, "a")
        })
        .is_err());
    }
    // QR 21 × 21 modułów i cicha strefa 4: dokładnie 29 modułów
    let l = layout(&CodeSpec {
        module: 0.5,
        ..spec(Symbology::Qr, "a")
    })
    .unwrap();
    assert_eq!((l.modules, l.size), ([21, 21], [14.5, 14.5]));
    let b = bc_geom::bbox(&l.path).unwrap();
    assert!(
        (b.x0 - 2.0).abs() < 1e-9 && (b.x1 - 12.5).abs() < 1e-9,
        "{b:?}"
    );
}

#[test]
fn req_05_056_quiet_zone() {
    let size = |s, quiet| {
        layout(&CodeSpec {
            module: 1.0,
            quiet,
            ..spec(s, sample(s))
        })
        .unwrap()
    };
    // wymagane przez normy: po tyle modułów z każdej strony
    for (s, q) in [
        (Symbology::Qr, 4.0),
        (Symbology::DataMatrix, 1.0),
        (Symbology::Code128, 10.0),
        (Symbology::Pdf417, 2.0),
        (Symbology::MaxiCode, 1.0),
    ] {
        let (std, none) = (size(s, None), size(s, Some(0)));
        assert!((std.size[0] - none.size[0] - 2.0 * q).abs() < 1e-9, "{s:?}");
    }
    // EAN-13: 11 modułów z lewej i 7 z prawej
    let e = size(Symbology::Ean13, None);
    let b = bc_geom::bbox(&e.path).unwrap();
    assert_eq!((b.x0, e.size[0] - b.x1), (11.0, 7.0));
    // własna strefa
    assert_eq!(
        size(Symbology::Qr, Some(6)).size[0] - size(Symbology::Qr, Some(0)).size[0],
        12.0
    );
}

#[test]
fn req_05_057_inversion_burns_the_background() {
    for s in Symbology::ALL {
        let l = |invert| {
            layout(&CodeSpec {
                invert,
                ..spec(s, sample(s))
            })
            .unwrap()
        };
        let (a, b) = (l(false), l(true));
        assert_eq!(a.modules, b.modules, "{s:?}");
        // odwrócony obejmuje cichą strefę aż do brzegu
        let r = bc_geom::bbox(&b.path).unwrap();
        assert!(
            (r.width() - b.size[0]).abs() < 2e-4 && (r.height() - b.size[1]).abs() < 2e-4,
            "{s:?}"
        );
        // razem pokrywają całe pole (kody 1D mają w inwersji dodatkowy pas nad i pod paskami)
        let area = |l: &Laid| bc_geom::ops::area(std::slice::from_ref(&l.path));
        let missing = b.size[0] * b.size[1] - area(&a) - area(&b);
        assert!(
            missing.abs() < 0.02 * b.size[0] * b.size[1],
            "{s:?}: {missing}"
        );
    }
}

#[test]
fn req_05_058_burn_compensation() {
    // poszerzony ślad skompensowanego kodu odtwarza kod nominalny co do piksela
    for s in [
        Symbology::Qr,
        Symbology::Code128,
        Symbology::DataMatrix,
        Symbology::AprilTag,
    ] {
        for invert in [false, true] {
            let base = CodeSpec {
                invert,
                module: 1.0,
                ..spec(s, sample(s))
            };
            let comp = CodeSpec {
                compensation: 0.2,
                ..base.clone()
            };
            let (want, ..) = burn(&layout(&base).unwrap(), invert, 0.0, 20.0);
            let (got, w, _) = burn(&layout(&comp).unwrap(), invert, 0.2, 20.0);
            let (plain, ..) = burn(&layout(&base).unwrap(), invert, 0.2, 20.0);
            let diff = |a: &[u8]| {
                a.iter()
                    .zip(&want)
                    .filter(|(x, y)| x.abs_diff(**y) > 128)
                    .count()
            };
            assert!(
                diff(&got) < want.len() / 200,
                "{s:?} {invert}: {} px, szer. {w}",
                diff(&got)
            );
            assert!(
                diff(&plain) > want.len() / 50,
                "{s:?} {invert}: bez kompensacji widać różnicę"
            );
        }
    }
    // ślad nie może zniknąć
    let e = layout(&CodeSpec {
        module: 0.4,
        compensation: 0.2,
        ..spec(Symbology::Qr, "a")
    });
    assert!(e.unwrap_err().to_string().contains("pół modułu"));
}

fn sample(s: Symbology) -> &'static str {
    use Symbology as S;
    match s {
        S::Ean8 => "9638507",
        S::Ean13 => "590123412345",
        S::UpcA => "03600029145",
        S::UpcE => "0123456",
        S::Itf => "123456",
        S::Gs1_128 | S::Gs1DataMatrix => "(01)05901234123457",
        S::AprilTag | S::Aruco => "5",
        _ => "123456",
    }
}

// ---------- porównanie z obcym koderem ----------

/// Ciemne moduły obrazu obcięte do kodu.
fn trimmed(dark: &dyn Fn(u32, u32) -> bool, w: u32, h: u32) -> Vec<Vec<bool>> {
    let xs: Vec<u32> = (0..w).filter(|x| (0..h).any(|y| dark(*x, y))).collect();
    let ys: Vec<u32> = (0..h).filter(|y| (0..w).any(|x| dark(x, *y))).collect();
    (ys[0]..=ys[ys.len() - 1])
        .map(|y| (xs[0]..=xs[xs.len() - 1]).map(|x| dark(x, y)).collect())
        .collect()
}

/// Dekoder naprawia uszkodzenia, więc sam odczyt nie dowodzi, że każdy moduł jest dobry.
/// Tam, gdzie zapis treści jest jednoznaczny, kod musi być identyczny z wynikiem obcego kodera.
fn same_as_other(s: Symbology, data: &str, level: &str) {
    use rxing::{EncodeHintValue, EncodeHints, MultiFormatWriter, Writer};
    let hints = |mask: usize| {
        EncodeHints::default()
            .with(EncodeHintValue::DataMatrixShape(
                rxing::datamatrix::encoder::SymbolShapeHint::FORCE_SQUARE,
            ))
            .with(EncodeHintValue::ErrorCorrection(level.into()))
            .with(EncodeHintValue::QrMaskPattern(mask.to_string()))
    };
    let l = layout(&CodeSpec {
        module: 1.0,
        ..spec(s, data)
    })
    .unwrap();
    let (luma, w, h) = burn(&l, false, 0.0, 1.0);
    let mine = trimmed(&|x, y| luma[(y * w + x) as usize] < 128, w, h);
    let what = format!("{s:?}, {} znaków", data.len());
    // koder może wybrać dowolną z ośmiu masek QR
    let masks = if s == Symbology::Qr { 8 } else { 1 };
    let same = (0..masks).any(|mask| {
        let other = MultiFormatWriter
            .encode_with_hints(data, &format_of(s), 0, 0, &hints(mask))
            .unwrap();
        let theirs = trimmed(&|x, y| other.get(x, y), other.width(), other.height());
        assert_eq!(mine.len(), theirs.len(), "{what}");
        mine == theirs
    });
    assert!(same, "{what}: inne moduły");
}

fn digits(n: usize) -> String {
    (0..n)
        .map(|i| char::from(b'0' + (i * 7 % 10) as u8))
        .collect()
}

// 144 × 144 pominięte: dla tego rozmiaru są w użyciu dwa układy słów korekcji. Obcy koder
// stosuje dosłowny z normy, my przesunięty, przyjęty w praktyce; dekoder czyta oba.
#[test]
fn req_05_048_modules_match_another_encoder() {
    for n in [4, 60, 300, 900] {
        same_as_other(Symbology::DataMatrix, &digits(n), "M");
    }
}

#[test]
fn req_05_051_modules_match_another_encoder() {
    for n in [8, 60, 200, 700] {
        let upper: String = (0..n)
            .map(|i| char::from(b'A' + (i * 11 % 26) as u8))
            .collect();
        same_as_other(Symbology::Aztec, &upper, "23");
    }
}

#[test]
fn req_05_047_modules_match_another_encoder() {
    for n in [10, 100, 1000] {
        same_as_other(Symbology::Qr, &digits(n), "M");
    }
}
