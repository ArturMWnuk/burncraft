//! Import i eksport PDF oraz import .ai (REQ-02-076, 077, 078; ADR 0021 §1, §2).

use bc_doc::{Document, ImageMode, ImageSettings, Kind, LayerMode};
use bc_geom::{bbox, parse_svg_path, Affine, Rect};
use bc_io::{
    apply, export, import_file, ExportFormat, ExportOptions, ImportOptions, Imported, LayerKey,
};
use lopdf::{dictionary, Document as Pdf, Object, Stream, StringFormat};

const MM: f64 = 25.4 / 72.0;

/// Jednostronicowy PDF z podaną treścią i zasobami.
fn pdf(content: &str, build: impl FnOnce(&mut Pdf) -> lopdf::Dictionary) -> Vec<u8> {
    pages(&[content], build, dictionary! {})
}

fn pages(
    contents: &[&str],
    build: impl FnOnce(&mut Pdf) -> lopdf::Dictionary,
    extra: lopdf::Dictionary,
) -> Vec<u8> {
    let mut d = Pdf::with_version("1.5");
    let tree = d.new_object_id();
    let res = build(&mut d);
    let oc = d.trailer.remove(b"TestOC");
    let mut kids = Vec::new();
    for c in contents {
        let c = d.add_object(Stream::new(dictionary! {}, c.as_bytes().to_vec()));
        let mut p = dictionary! {
            "Type" => "Page", "Parent" => tree, "Contents" => c,
            "Resources" => res.clone(),
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 100.into()],
        };
        p.extend(&extra);
        kids.push(d.add_object(p).into());
    }
    let n = kids.len() as i64;
    d.objects.insert(
        tree,
        dictionary! {"Type" => "Pages", "Kids" => Object::Array(kids), "Count" => n}.into(),
    );
    let mut cat = dictionary! {"Type" => "Catalog", "Pages" => tree};
    if let Some(oc) = oc {
        cat.set("OCProperties", oc);
    }
    let cat = d.add_object(cat);
    d.trailer.set("Root", cat);
    let mut out = Vec::new();
    d.save_to(&mut out).unwrap();
    out
}

fn import(data: &[u8]) -> Imported {
    bc_io::pdf::import(data, &ImportOptions::default()).unwrap()
}

fn plain(content: &str) -> Imported {
    import(&pdf(content, |_| dictionary! {}))
}

fn frame(i: &Imported, n: usize) -> Rect {
    match &i.items[n].kind {
        Kind::Path { d } => bbox(&parse_svg_path(d).unwrap()).unwrap(),
        k => panic!("{k:?}"),
    }
}

/// Ramka w punktach PDF.
#[track_caller]
fn is_pt(r: Rect, want: [f64; 4]) {
    let got = [r.x0, r.y0, r.x1, r.y1].map(|v| v / MM);
    assert!(
        got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3),
        "{got:?} ≠ {want:?}"
    );
}

fn color(i: &Imported, n: usize) -> String {
    match &i.items[n].color_key {
        Some(LayerKey::Color(c)) => c.clone(),
        k => panic!("{k:?}"),
    }
}

#[test]
fn req_02_077_paths_transforms_and_colours() {
    let i = plain(
        "1 0 0 RG 10 20 30 40 re S\n\
         q 2 0 0 2 100 10 cm 0 0 1 rg 0 0 m 10 0 l 10 10 l h f Q\n\
         0 1 1 0 K 0 0 m 5 5 l S\n\
         0 g 10 10 m 10 20 20 20 20 10 c 30 0 40 10 v 50 20 60 10 y B",
    );
    assert_eq!(i.items.len(), 4, "{:?}", i.warnings);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    is_pt(frame(&i, 0), [10., 20., 40., 60.]);
    is_pt(frame(&i, 1), [100., 10., 120., 30.]);
    assert_eq!(color(&i, 0), "#ff0000");
    assert_eq!(color(&i, 1), "#0000ff");
    assert_eq!(color(&i, 2), "#ff0000", "CMYK 0 1 1 0");
    assert_eq!(frame(&i, 3).x1, 60.0 * MM);
}

#[test]
fn req_02_077_page_box_rotation_and_unit() {
    let page = |extra| import(&pages(&["0 0 m 20 10 l S"], |_| dictionary! {}, extra));
    let crop = vec![0.into(), Object::Integer(0), 100.into(), 50.into()];
    let i = page(dictionary! {"CropBox" => crop, "Rotate" => 90});
    // obrót w prawo: strona 50 × 100, początek układu w lewym górnym rogu
    is_pt(frame(&i, 0), [0., 80., 10., 100.]);
    let i = page(dictionary! {"UserUnit" => 2});
    is_pt(frame(&i, 0), [0., 0., 40., 20.]);
    let i = page(dictionary! {"Rotate" => 270});
    is_pt(frame(&i, 0), [90., 0., 100., 20.]);
}

#[test]
fn req_02_077_page_choice() {
    let data = pages(
        &["0 0 10 10 re f", "0 0 20 20 re f"],
        |_| dictionary! {},
        dictionary! {},
    );
    let i = import(&data);
    is_pt(frame(&i, 0), [0., 0., 10., 10.]);
    assert!(i.warnings[0].contains("2 stron"), "{:?}", i.warnings);
    let two = |p| {
        bc_io::pdf::import(
            &data,
            &ImportOptions {
                page: Some(p),
                ..Default::default()
            },
        )
    };
    let i = two(2).unwrap();
    is_pt(frame(&i, 0), [0., 0., 20., 20.]);
    assert!(i.warnings.is_empty());
    assert!(two(3).unwrap_err().to_string().contains("nie ma strony 3"));
}

#[test]
fn req_02_077_clipping_cuts_fills_and_skips_outside() {
    let i = plain(
        "q 10 10 20 20 re W n\n\
         0 0 20 20 re f\n\
         12 12 5 5 re f\n\
         50 50 5 5 re f\n\
         0 20 m 100 20 l S Q\n\
         50 50 5 5 re f",
    );
    assert_eq!(i.items.len(), 4);
    is_pt(frame(&i, 0), [10., 10., 20., 20.]);
    is_pt(frame(&i, 1), [12., 12., 17., 17.]);
    is_pt(frame(&i, 2), [0., 20., 100., 20.]);
    is_pt(frame(&i, 3), [50., 50., 55., 55.]);
    assert_eq!(i.warnings.len(), 1, "{:?}", i.warnings);
}

#[test]
fn req_02_077_clip_path_may_be_open() {
    // tak zapisują kształty Cairo i Inkscape: bez `h` albo z samotnym `m` na końcu
    for tail in ["", "h 50 10 m"] {
        let i = plain(&format!(
            "50 10 m 70 30 l 50 50 l 30 30 l {tail} W n 30 10 40 20 re f 0 0 m 100 60 l S"
        ));
        let Kind::Path { d } = &i.items[0].kind else {
            panic!()
        };
        let a = bc_geom::ops::area(&[parse_svg_path(d).unwrap()]).abs();
        assert!((a / (MM * MM) - 400.0).abs() < 0.1, "{a}");
        assert_eq!(i.warnings.len(), 1);
    }
    let i = plain("0 0 m 10 0 l 10 10 l f");
    let Kind::Path { d } = &i.items[0].kind else {
        panic!()
    };
    assert!(bc_geom::is_closed(&parse_svg_path(d).unwrap()));
}

#[test]
fn req_02_077_forms_layers_and_hidden_layers() {
    let data = pdf(
        "/OC /A BDC 0 0 10 10 re f EMC /OC /B BDC 0 0 9 9 re f EMC /X Do",
        |d| {
            let a = d.add_object(dictionary! {"Type" => "OCG", "Name" => Object::string_literal("Cięcie".encode_utf16().fold(vec![0xFE, 0xFF], |mut v, c| { v.extend(c.to_be_bytes()); v }))});
            let b = d.add_object(
                dictionary! {"Type" => "OCG", "Name" => Object::string_literal("Notatki")},
            );
            d.trailer.set(
                "TestOC",
                dictionary! {"OCGs" => vec![a.into(), b.into()], "D" => dictionary!{"OFF" => vec![Object::Reference(b)]}},
            );
            let x = d.add_object(Stream::new(
                dictionary! {
                    "Type" => "XObject", "Subtype" => "Form",
                    "Matrix" => vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 0.into()],
                    "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()],
                },
                b"0 0 30 5 re f".to_vec(),
            ));
            dictionary! {
                "Properties" => dictionary!{"A" => a, "B" => b},
                "XObject" => dictionary!{"X" => x},
            }
        },
    );
    let i = import(&data);
    assert_eq!(i.items.len(), 2, "ukryta warstwa pominięta");
    assert_eq!(i.items[0].name_key, Some(LayerKey::Name("Cięcie".into())));
    is_pt(frame(&i, 1), [50., 0., 60., 5.]);
    assert!(i.warnings.iter().any(|w| w.contains("ukrytych")));
}

#[test]
fn req_02_077_form_loop_ends() {
    let data = pdf("/X Do", |d| {
        let id = d.new_object_id();
        let res = dictionary! {"XObject" => dictionary!{"X" => id}};
        d.objects.insert(
            id,
            Stream::new(
                dictionary! {"Subtype" => "Form", "Resources" => res.clone()},
                b"0 0 1 1 re f /X Do /X Do".to_vec(),
            )
            .into(),
        );
        res
    });
    assert!(!import(&data).items.is_empty());
}

fn image_dict(w: i64, h: i64, cs: impl Into<Object>, bits: i64) -> lopdf::Dictionary {
    dictionary! {
        "Type" => "XObject", "Subtype" => "Image", "Width" => w, "Height" => h,
        "ColorSpace" => cs, "BitsPerComponent" => bits,
    }
}

fn pixels(i: &Imported, n: usize) -> image::RgbaImage {
    let Kind::Image { source, .. } = &i.items[n].kind else {
        panic!("{:?}", i.items[n].kind)
    };
    image::load_from_memory(&i.images[source])
        .unwrap()
        .to_rgba8()
}

#[test]
fn req_02_076_ai_file_keeps_image_alpha() {
    let data = pdf("q 40 0 0 20 10 30 cm /I Do Q", |d| {
        let m = d.add_object(Stream::new(
            image_dict(2, 1, "DeviceGray", 8),
            vec![255, 64],
        ));
        let mut dict = image_dict(2, 1, "DeviceRGB", 8);
        dict.set("SMask", m);
        let mut s = Stream::new(dict, vec![200, 10, 20, 30, 40, 50]);
        s.compress().unwrap();
        let i = d.add_object(s);
        dictionary! {"XObject" => dictionary!{"I" => i}}
    });
    let dir = std::env::temp_dir().join(format!("bc-pdf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("logo.ai");
    std::fs::write(&f, data).unwrap();
    let i = import_file(&f, &ImportOptions::default()).unwrap();
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let px = pixels(&i, 0);
    assert_eq!(px.get_pixel(0, 0).0, [200, 10, 20, 255]);
    assert_eq!(px.get_pixel(1, 0).0, [30, 40, 50, 64]);
    let Kind::Image { w, h, .. } = i.items[0].kind else {
        panic!()
    };
    assert!((w - 40.0 * MM).abs() < 1e-9 && (h - 20.0 * MM).abs() < 1e-9);
    // stary format AI to PostScript
    std::fs::write(&f, b"%!PS-Adobe-3.0\n%%Creator: x").unwrap();
    let e = import_file(&f, &ImportOptions::default())
        .unwrap_err()
        .to_string();
    assert!(e.contains("PDF"), "{e}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn req_02_077_image_formats() {
    let jpeg = {
        let mut b = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(8, 8, image::Rgb([250, 10, 10]))
            .write_to(&mut b, image::ImageFormat::Jpeg)
            .unwrap();
        b.into_inner()
    };
    let data = pdf(
        "q 9 0 0 9 0 0 cm /A Do /B Do /C Do /D Do /E Do /F Do Q\n\
         q 9 0 0 9 0 0 cm BI /W 2 /H 1 /BPC 8 /CS /G ID \x20\x7f EI Q",
        |d| {
            let indexed = vec![
                "Indexed".into(),
                "DeviceRGB".into(),
                1.into(),
                Object::String(vec![1, 2, 3, 4, 5, 6], StringFormat::Hexadecimal),
            ];
            let a = d.add_object(Stream::new(image_dict(3, 1, indexed, 1), vec![0b0100_0000]));
            let b = d.add_object(Stream::new(
                image_dict(1, 1, "DeviceCMYK", 8),
                vec![0, 255, 255, 0],
            ));
            let mut j = image_dict(8, 8, "DeviceRGB", 8);
            j.set("Filter", "DCTDecode");
            let c = d.add_object(Stream::new(j, jpeg));
            let e = d.add_object(Stream::new(
                dictionary! {"Subtype" => "Image", "Width" => 2, "Height" => 1, "ImageMask" => true, "BitsPerComponent" => 1},
                vec![0b0100_0000],
            ));
            let mut x = image_dict(8, 8, "DeviceRGB", 8);
            x.set("Filter", "JPXDecode");
            let f = d.add_object(Stream::new(x, vec![0; 9]));
            let g = d.add_object(Stream::new(
                image_dict(1, 1, "DeviceGray", 16),
                vec![0x12, 0x34],
            ));
            dictionary! {"XObject" => dictionary!{"A" => a, "B" => b, "C" => c, "D" => e, "E" => f, "F" => g}}
        },
    );
    let i = import(&data);
    assert_eq!(i.items.len(), 6, "{:?}", i.warnings);
    let a = pixels(&i, 0);
    assert_eq!(a.get_pixel(0, 0).0, [1, 2, 3, 255]);
    assert_eq!(a.get_pixel(1, 0).0, [4, 5, 6, 255]);
    assert_eq!(pixels(&i, 1).get_pixel(0, 0).0, [255, 0, 0, 255]);
    let c = pixels(&i, 2).get_pixel(4, 4).0;
    assert!(c[0] > 235 && c[1] < 30, "{c:?}");
    let m = pixels(&i, 3);
    assert_eq!((m.get_pixel(0, 0).0[3], m.get_pixel(1, 0).0[3]), (255, 0));
    let Kind::Image { source, .. } = &i.items[4].kind else {
        panic!()
    };
    let deep = image::load_from_memory(&i.images[source]).unwrap();
    assert_eq!(deep.to_luma16().get_pixel(0, 0).0, [0x1234], "16 bitów");
    assert_eq!(pixels(&i, 5).get_pixel(1, 0).0, [0x7f, 0x7f, 0x7f, 255]);
    assert_eq!(i.warnings.len(), 1);
    assert!(i.warnings[0].contains("JPXDecode"), "{:?}", i.warnings);
}

#[test]
fn req_02_077_clipped_image_gets_a_mask() {
    let i = import(&pdf("5 0 5 10 re W n q 10 0 0 10 0 0 cm /I Do Q", |d| {
        let i = d.add_object(Stream::new(image_dict(1, 1, "DeviceGray", 8), vec![9]));
        dictionary! {"XObject" => dictionary!{"I" => i}}
    }));
    let Kind::Image { settings, .. } = &i.items[0].kind else {
        panic!()
    };
    let m = parse_svg_path(&settings.mask.as_ref().unwrap().d).unwrap();
    is_pt(bbox(&m).unwrap(), [5., 0., 10., 10.]);
}

fn text_pdf(font: impl FnOnce(&mut Pdf) -> lopdf::Dictionary, show: &str) -> Vec<u8> {
    pdf(&format!("BT /F 20 Tf 10 50 Td {show} ET"), |d| {
        let f = font(d);
        let f = d.add_object(f);
        dictionary! {"Font" => dictionary!{"F" => f}}
    })
}

fn test_font(name: &str) -> Vec<u8> {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../bc-text/tests/fonts/");
    std::fs::read(format!("{p}{name}")).unwrap()
}
#[test]
fn req_02_077_embedded_font_becomes_curves() {
    let data = test_font("BurnTest-Regular.ttf");
    let face = ttf_parser::Face::parse(&data, 0).unwrap();
    let g = face.glyph_index('A').unwrap();
    let b = face.glyph_bounding_box(g).unwrap();
    let k = 20.0 / f64::from(face.units_per_em());
    let want = [
        10.0 + f64::from(b.x_min) * k,
        50.0 + f64::from(b.y_min) * k,
        10.0 + f64::from(b.x_max) * k,
        50.0 + f64::from(b.y_max) * k,
    ];
    let descriptor = |d: &mut Pdf| {
        let f = d.add_object(Stream::new(dictionary! {}, data.clone()));
        d.add_object(dictionary! {"Type" => "FontDescriptor", "Flags" => 32, "FontFile2" => f})
    };
    let simple = text_pdf(
        |d| {
            let desc = descriptor(d);
            dictionary! {
                "Type" => "Font", "Subtype" => "TrueType", "BaseFont" => "ABCDEF+Test",
                "FirstChar" => 65, "Widths" => vec![500.into()],
                "Encoding" => "WinAnsiEncoding", "FontDescriptor" => desc,
            }
        },
        "(A) Tj",
    );
    is_pt(frame(&import(&simple), 0), want);
    let gid = g.0;
    let wide = text_pdf(
        |d| {
            let desc = descriptor(d);
            let c = d.add_object(dictionary! {
                "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "Test",
                "CIDToGIDMap" => "Identity", "DW" => 1000, "FontDescriptor" => desc,
            });
            dictionary! {
                "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "Test",
                "Encoding" => "Identity-H", "DescendantFonts" => vec![c.into()],
            }
        },
        &format!("<{gid:04x}{gid:04x}> Tj"),
    );
    let r = frame(&import(&wide), 0);
    is_pt(r, [want[0], want[1], want[2] + 20.0, want[3]]);
    // bez tekstu na życzenie
    let i = bc_io::pdf::import(
        &simple,
        &ImportOptions {
            ignore_text: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(i.items.is_empty());
}

#[test]
fn req_02_077_embedded_cff_font_becomes_curves() {
    let otf = test_font("BurnCff-Regular.otf");
    let face = ttf_parser::Face::parse(&otf, 0).unwrap();
    let b = face
        .glyph_bounding_box(face.glyph_index('A').unwrap())
        .unwrap();
    let cff = face
        .raw_face()
        .table(ttf_parser::Tag::from_bytes(b"CFF "))
        .unwrap()
        .to_vec();
    for (data, subtype) in [(otf.clone(), "OpenType"), (cff, "Type1C")] {
        for enc in [
            Object::from("WinAnsiEncoding"),
            dictionary! {"Differences" => vec![65.into(), "A".into()]}.into(),
        ] {
            let i = import(&text_pdf(
                |d| {
                    let f = d.add_object(Stream::new(
                        dictionary! {"Subtype" => subtype},
                        data.clone(),
                    ));
                    let desc = d.add_object(
                        dictionary! {"Type" => "FontDescriptor", "Flags" => 32, "FontFile3" => f},
                    );
                    dictionary! {
                        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "T",
                        "FirstChar" => 65, "Widths" => vec![500.into()],
                        "Encoding" => enc, "FontDescriptor" => desc,
                    }
                },
                "(A) Tj",
            ));
            let k = 20.0 / f64::from(face.units_per_em());
            is_pt(
                frame(&i, 0),
                [
                    10.0 + f64::from(b.x_min) * k,
                    50.0 + f64::from(b.y_min) * k,
                    10.0 + f64::from(b.x_max) * k,
                    50.0 + f64::from(b.y_max) * k,
                ],
            );
        }
    }
}

#[test]
fn req_02_077_text_without_font_stays_editable() {
    let i = import(&text_pdf(
        |_| {
            dictionary! {
                "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Arial-BoldMT",
                "Encoding" => "WinAnsiEncoding",
            }
        },
        "[(Ala) -300 (ma kota)] TJ",
    ));
    let Kind::Text { spec, .. } = &i.items[0].kind else {
        panic!("{:?}", i.items)
    };
    assert_eq!(spec.runs[0].text, "Ala ma kota");
    assert_eq!(spec.runs[0].font.family, "Arial");
    assert_eq!(spec.runs[0].font.style, "Bold");
    assert!((spec.runs[0].size - 14.0 * MM).abs() < 1e-6);
    let c = i.items[0].transform.as_coeffs();
    assert!((c[4] - 10.0 * MM).abs() < 1e-6 && (c[5] - 50.0 * MM).abs() < 1e-6);
}

#[test]
fn req_02_077_type3_font_draws_its_glyphs() {
    let i = import(&text_pdf(
        |d| {
            let g = d.add_object(Stream::new(
                dictionary! {},
                b"1000 0 0 0 500 500 d1 0 0 500 500 re f".to_vec(),
            ));
            dictionary! {
                "Type" => "Font", "Subtype" => "Type3",
                "FontMatrix" => vec![0.001.into(), 0.into(), 0.into(), 0.001.into(), 0.into(), 0.into()],
                "CharProcs" => dictionary!{"kw" => g},
                "Encoding" => dictionary!{"Differences" => vec![97.into(), "kw".into()]},
                "FirstChar" => 97, "Widths" => vec![1000.into()],
            }
        },
        "(aa) Tj",
    ));
    assert_eq!(i.items.len(), 2);
    is_pt(frame(&i, 1), [30., 50., 40., 60.]);
}

#[test]
fn req_02_077_damaged_and_encrypted_files() {
    assert!(bc_io::pdf::import(b"%PDF-1.4 koniec", &ImportOptions::default()).is_err());
    let data = pdf("0 0 10 10 re f", |_| dictionary! {});
    for n in [20, data.len() / 3, data.len() / 2, data.len() - 30] {
        let _ = bc_io::pdf::import(&data[..n], &ImportOptions::default());
    }
}

/// Dokument z kształtami na dwóch warstwach i obrazem.
fn sample() -> Document {
    let mut d = Document::new("Próba (PDF)");
    d.layer_mut(0).unwrap().name = "Cięcie".into();
    d.add(
        0,
        Kind::Rect {
            x: 10.0,
            y: 20.0,
            w: 100.0,
            h: 50.0,
            radius: 5.0,
        },
    )
    .unwrap();
    let e = d
        .add(
            1,
            Kind::Path {
                d: "M0 0 Q 10 20 20 0 C 30 10 40 -10 50 0 Z".into(),
            },
        )
        .unwrap();
    d.find_mut(e).unwrap().transform =
        (Affine::translate((200., 150.)) * Affine::rotate(0.4)).as_coeffs();
    let png = bc_image::png_raw(&[0, 80, 160, 255], 2, 2, 1).unwrap();
    let source = d.add_image(png.into()).unwrap();
    let i = d
        .add(
            2,
            Kind::Image {
                source,
                w: 30.0,
                h: 20.0,
                settings: Box::new(ImageSettings {
                    mode: ImageMode::Grayscale,
                    ..Default::default()
                }),
            },
        )
        .unwrap();
    d.layer_mut(2).unwrap().mode = LayerMode::Image;
    d.find_mut(i).unwrap().transform = [1.0, 0.0, 0.0, 1.0, 50.0, 100.0];
    d
}

#[test]
fn req_02_078_export_and_reimport_match() {
    let d = sample();
    let bytes = export(&d, ExportFormat::Pdf, &ExportOptions::default()).unwrap();
    let i = import(&bytes);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(i.items.len(), 3);
    let Kind::Image { w, h, .. } = i.items[0].kind else {
        panic!("obraz pod kształtami")
    };
    assert!((w - 30.0).abs() < 1e-3 && (h - 20.0).abs() < 1e-3);
    let c = i.items[0].transform.as_coeffs();
    assert!((c[4] - 50.0).abs() < 1e-3 && (c[5] - 100.0).abs() < 1e-3);
    let px = pixels(&i, 0);
    assert_eq!(
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| px.get_pixel(x, y).0[0]),
        [0, 80, 160, 255]
    );
    for (n, o) in d.objects[..2].iter().enumerate() {
        let mut p = o.local_path().unwrap();
        p.apply_affine(o.affine());
        let (a, b) = (bbox(&p).unwrap(), frame(&i, n + 1));
        for (x, y) in [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)] {
            assert!((x - y).abs() < 2e-3, "{a:?} {b:?}");
        }
        let Kind::Path { d } = &i.items[n + 1].kind else {
            panic!()
        };
        let q = parse_svg_path(d).unwrap();
        assert!((bc_geom::path_length(&p) - bc_geom::path_length(&q)).abs() < 0.01);
    }
    assert_eq!(i.items[1].name_key, Some(LayerKey::Name("Cięcie".into())));
    assert_eq!(color(&i, 1), d.layer(0).unwrap().color);
    // po wstawieniu kolory trafiają na te same warstwy
    let mut back = Document::new("t");
    apply(&mut back, &i, &ImportOptions::default()).unwrap();
    let layers: Vec<u8> = back.objects[0].children().iter().map(|o| o.layer).collect();
    assert_eq!(layers[1..], [0, 1]);
}

#[test]
fn req_02_078_huge_workspace_uses_user_unit() {
    let mut d = Document::new("t");
    (d.workspace.width, d.workspace.height) = (12_000.0, 3_000.0);
    d.add(
        0,
        Kind::Rect {
            x: 1.0,
            y: 2.0,
            w: 11_000.0,
            h: 5.0,
            radius: 0.0,
        },
    )
    .unwrap();
    let i = import(&export(&d, ExportFormat::Pdf, &ExportOptions::default()).unwrap());
    let r = frame(&i, 0);
    assert!(
        (r.x1 - 11_001.0).abs() < 0.01 && (r.y0 - 2.0).abs() < 0.01,
        "{r:?}"
    );
}
