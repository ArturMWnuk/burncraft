//! Import Gerber RS-274X/X2 (REQ-02-082) i Excellon (REQ-02-083): geometria liczona
//! niezależnie ze wzorów na pole, polaryzacja, makra, formaty liczb, czytelne błędy.

use std::f64::consts::PI;
use std::path::Path;

use bc_geom::ops::area;
use bc_geom::{bbox, Point, Rect};
use bc_io::gerber::{self, Gerber, Side};
use bc_io::{apply, excellon, import_file, Format, ImportOptions};

const TOP: &[u8] = include_bytes!("fixtures/pcb/demo-F_Cu.gbr");
const BOTTOM: &[u8] = include_bytes!("fixtures/pcb/demo-B_Cu.gbr");
const EDGE: &[u8] = include_bytes!("fixtures/pcb/demo-Edge_Cuts.gbr");
const DRILL: &[u8] = include_bytes!("fixtures/pcb/demo-PTH.drl");

const MM: &str = "%FSLAX46Y46*%\n%MOMM*%\n";

fn g(body: &str) -> Gerber {
    gerber::read(format!("{MM}{body}\nM02*\n").as_bytes()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn err(text: &str) -> String {
    match gerber::read(text.as_bytes()) {
        Ok(_) => panic!("oczekiwano błędu: {text}"),
        Err(e) => e.to_string(),
    }
}

fn near(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() < eps, "{a} ≠ {b} (±{eps})");
}

fn bounds(r: &Gerber) -> Rect {
    r.image
        .iter()
        .filter_map(bbox)
        .reduce(|a, b| a.union(b))
        .expect("pusty obraz")
}

// ---------- współrzędne i jednostki ----------

#[test]
fn req_02_082_coordinate_formats_and_units() {
    // ten sam kwadrat 2 × 2 mm w (10, 20) zapisany czterema sposobami
    for text in [
        "%FSLAX46Y46*%%MOMM*%%ADD10R,2X2*%D10*X10000000Y20000000D03*M02*",
        "%FSLAX23Y23*%\r\n%MOMM*%\r\n%ADD10R,2.0X2.0*%\r\nD10*\r\nX10000Y20000D03*\r\nM02*\r\n",
        // zera końcowe pominięte: 010 = 010.000, 02 = 020.000
        "%FSTAX33Y33*%%MOMM*%%ADD10R,2X2*%D10*X010Y02D03*M02*",
        // cale; stary zapis G54 i jednostki przez G70
        "%FSLAX24Y24*%G70*%ADD10R,0.0787402X0.0787402*%G54D10*X3937Y7874D03*M02*",
        // przyrostowo
        "%FSLIX46Y46*%%MOMM*%%ADD10R,2X2*%D10*X4000000Y5000000D02*X6000000Y15000000D03*M02*",
    ] {
        let r = gerber::read(text.as_bytes()).unwrap_or_else(|e| panic!("{text}: {e}"));
        let b = bounds(&r);
        near(b.x0, 9.0, 0.002);
        near(b.y1, 21.0, 0.002);
        near(area(&r.image), 4.0, 0.001);
    }
    // współrzędne modalne: brak X albo Y = poprzednia wartość
    let r = g("%ADD10R,1X1*%D10*X1000000Y1000000D03*X5000000D03*Y9000000D03*");
    assert_eq!(r.flashes.len(), 3);
    assert!((r.flashes[2].0 - Point::new(5.0, 9.0)).hypot() < 1e-9);
}

// ---------- apertury ----------

#[test]
fn req_02_082_standard_apertures() {
    let one = |ap: &str| area(&g(&format!("%ADD10{ap}*%D10*X0Y0D03*")).image);
    near(one("C,2"), PI, 0.005);
    near(one("C,2X1"), PI - PI / 4.0, 0.005);
    near(one("C,2X1X0.5"), PI - 0.5, 0.005);
    near(one("R,3X2"), 6.0, 1e-3);
    near(one("R,3X2X1"), 6.0 - PI / 4.0, 0.005);
    near(one("O,3X1"), 2.0 + PI / 4.0, 0.005);
    near(one("O,1X3X0.5"), 2.0 + PI / 4.0 - PI / 16.0, 0.005);
    // sześciokąt o średnicy opisanej 2: 3√3/2
    near(one("P,2X6"), 1.5 * 3f64.sqrt(), 1e-3);
    near(one("P,2X4X45"), 2.0, 1e-3);
    let b = bounds(&g("%ADD10P,2X4X45*%D10*X0Y0D03*"));
    near(b.width(), 2f64.sqrt(), 1e-3);
    // apertura o zerowej średnicy jest dozwolona i nic nie rysuje
    assert!(g("%ADD10C,0*%D10*X0Y0D02*X5000000D01*").image.is_empty());
}

#[test]
fn req_02_082_draws_have_aperture_shape() {
    // linia okrągłą aperturą: prostokąt i dwa półkola
    let r = g("%ADD10C,0.5*%D10*G01*X0Y0D02*X10000000D01*");
    assert_eq!(r.image.len(), 1);
    near(area(&r.image), 10.0 * 0.5 + PI / 16.0, 0.002);
    // po skosie, bez kodu D przy drugim odcinku (zapis modalny)
    let r = g("%ADD10C,0.5*%D10*G01*X0Y0D02*X3000000Y4000000D01*X6000000Y0*");
    near(bounds(&r).x1, 6.25, 0.002);
    // linia aperturą prostokątną: obszar zamieciony
    let r = g("%ADD10R,1X2*%D10*G01*X0Y0D02*X10000000D01*");
    near(area(&r.image), 22.0, 1e-3);
    let r = g("%ADD10R,1X1*%D10*G01*X0Y0D02*X3000000Y3000000D01*");
    near(area(&r.image), 1.0 + 6.0, 1e-3);
    // rysunek w miejscu = kropka
    near(area(&g("%ADD10C,2*%D10*X0Y0D02*X0Y0D01*").image), PI, 0.005);
}

#[test]
fn req_02_082_arcs_single_and_multi_quadrant() {
    // pełny okrąg G75: pierścień o promieniu 5 i szerokości 0,4
    let r = g("%ADD10C,0.4*%D10*G75*G01*X5000000Y0D02*G03*X5000000Y0I-5000000J0D01*");
    near(area(&r.image), 2.0 * PI * 5.0 * 0.4, 0.02);
    // ćwierć okręgu: G75 i G74 dają to samo
    let quarter = 0.5 * PI * 5.0 * 0.4 + PI * 0.04;
    let a = g("%ADD10C,0.4*%D10*G75*X5000000Y0D02*G03*X0Y5000000I-5000000J0D01*");
    let b = g("%ADD10C,0.4*%D10*G74*X5000000Y0D02*G03*X0Y5000000I5000000J0D01*");
    near(area(&a.image), quarter, 0.01);
    near(area(&b.image), quarter, 0.01);
    near(bounds(&a).x0, bounds(&b).x0, 0.002);
    // zgodnie z zegarem ten sam początek i koniec to 270°
    let c = g("%ADD10C,0.4*%D10*G75*X5000000Y0D02*G02*X0Y5000000I-5000000J0D01*");
    near(area(&c.image), 1.5 * PI * 5.0 * 0.4 + PI * 0.04, 0.02);
    near(bounds(&c).y0, -5.2, 0.002);
}

#[test]
fn req_02_082_regions_with_arcs_and_cut_ins() {
    // półkole: odcinek i łuk
    let r = g("G75*G36*X-5000000Y0D02*G01*X5000000D01*G03*X-5000000Y0I-5000000J0D01*G37*");
    near(area(&r.image), PI * 12.5, 0.02);
    // dwa kontury w jednym regionie
    let sq = |x: i64| {
        format!(
            "X{0}Y0D02*X{1}D01*Y1000000D01*X{0}D01*Y0D01*",
            x * 1_000_000,
            (x + 1) * 1_000_000
        )
    };
    let r = g(&format!("G01*G36*{}{}G37*", sq(0), sq(5)));
    assert_eq!(r.image.len(), 2);
    near(area(&r.image), 2.0, 1e-3);
    // otwór przez nacięcie (tak zapisują wylewki programy EDA)
    let r = g(
        "G01*G36*X0Y0D02*X10000000D01*Y10000000D01*X0D01*Y5000000D01*X4000000D01*\
               Y6000000D01*X6000000D01*Y4000000D01*X4000000D01*Y5000000D01*X0D01*Y0D01*G37*",
    );
    near(area(&r.image), 96.0, 1e-2);
}

// ---------- polaryzacja, powtórzenia, bloki ----------

#[test]
fn req_02_082_polarity_follows_file_order() {
    let r = g("%ADD10R,10X10*%%ADD11C,4*%%ADD12C,2*%\
               D10*X0Y0D03*%LPC*%D11*X0Y0D03*%LPD*%D12*X0Y0D03*");
    near(area(&r.image), 100.0 - 4.0 * PI + PI, 0.02);
    assert_eq!(r.image.len(), 2, "ramka z otworem i pad w otworze");
    // czyszczenie działa tylko na to, co już narysowano
    let r = g("%ADD10R,10X10*%%ADD11C,4*%%LPC*%D11*X0Y0D03*%LPD*%D10*X0Y0D03*");
    near(area(&r.image), 100.0, 1e-3);
}

#[test]
fn req_02_082_step_and_repeat() {
    let r = g("%ADD10R,1X1*%D10*%SRX3Y2I5.0J4.0*%X0Y0D03*%SR*%X50000000Y0D03*");
    assert_eq!(r.image.len(), 7);
    let b = bounds(&r);
    near(b.y1, 4.5, 1e-3);
    near(b.x1, 50.5, 1e-3);
    // blok powtarza się z własną polaryzacją
    let r = g("%ADD10R,4X4*%%ADD11R,2X2*%\
               %SRX2Y1I5.0J0*%%LPD*%D10*X0Y0D03*%LPC*%D11*X0Y0D03*%SR*%");
    near(area(&r.image), 2.0 * 12.0, 1e-3);
}

#[test]
fn req_02_082_aperture_transform_and_blocks() {
    // LR obraca, LS skaluje, LM odbija aperturę
    let r = g("%ADD10R,4X1*%%LR90*%D10*X0Y0D03*");
    near(bounds(&r).height(), 4.0, 1e-3);
    let r = g("%ADD10R,4X1*%%LS0.5*%D10*X0Y0D03*");
    near(area(&r.image), 1.0, 1e-3);
    let r = g("%AMTRI*4,1,3,0,0,3,0,0,1,0,0,0*%%ADD10TRI*%%LMX*%D10*X0Y0D03*");
    near(bounds(&r).x0, -3.0, 1e-3);
    // blok apertur użyty dwa razy
    let r = g("%ADD10R,1X1*%%ABD20*%D10*X0Y0D03*X3000000Y0D03*%AB*%D20*X0Y0D03*X0Y10000000D03*");
    assert_eq!(r.image.len(), 4);
    near(bounds(&r).y1, 10.5, 1e-3);
}

// ---------- makra ----------

#[test]
fn req_02_082_aperture_macros() {
    let one = |body: &str, args: &str| {
        area(&g(&format!("%AMT*{body}*%\n%ADD10T{args}*%D10*X0Y0D03*")).image)
    };
    near(one("1,1,2,0,0", ""), PI, 0.005);
    near(one("1,1,2,1,0,90", ""), PI, 0.005);
    // linia wektorowa, linia środkowa
    near(one("20,1,0.5,0,0,4,0,0", ""), 2.0, 1e-3);
    near(one("21,1,3,2,0,0,30", ""), 6.0, 1e-3);
    // kontur trójkąta
    near(one("4,1,3,0,0,3,0,0,1,0,0,0", ""), 1.5, 1e-3);
    near(one("5,1,6,0,0,2,0", ""), 1.5 * 3f64.sqrt(), 1e-3);
    // termiczny: pierścień 4/3 z czterema przerwami 0,5
    let ring = PI * (4.0 - 2.25);
    let cut = one("7,0,0,4,3,0.5,45", "");
    assert!(cut < ring - 0.9 && cut > ring - 1.2, "{cut} / {ring}");
    // zmienne i wyrażenia; ekspozycja 0 wycina wcześniejsze prymitywy makra
    near(one("21,1,$1,$1,0,0,0*1,0,$2,0,0", ",4X2"), 16.0 - PI, 0.005);
    near(
        one("$3=($1+$2)x0.5*21,1,$3,$1/$2-1,0,0,0", ",6X2"),
        4.0 * 2.0,
        1e-3,
    );
    // wycięcie w makrze nie kasuje tego, co leży pod aperturą
    let r = g("%AMT*1,1,4,0,0*1,0,2,0,0*%%ADD10T*%%ADD11R,1X1*%D11*X0Y0D03*D10*X0Y0D03*");
    near(area(&r.image), 3.0 * PI + 1.0, 0.01);
}

// ---------- X2, strona, błędy ----------

#[test]
fn req_02_082_file_function_and_side() {
    let top = gerber::read(TOP).unwrap();
    assert_eq!(top.function.as_deref(), Some("Copper,L1,Top"));
    let p = Path::new("x.gbr");
    assert_eq!(gerber::side(top.function.as_deref(), p), Some(Side::Top));
    let bot = gerber::read(BOTTOM).unwrap();
    assert_eq!(gerber::side(bot.function.as_deref(), p), Some(Side::Bottom));
    // X1: atrybut w komentarzu
    let r = g("G04 #@! TF.FileFunction,Copper,L2,Bot*");
    assert_eq!(gerber::side(r.function.as_deref(), p), Some(Side::Bottom));
    // bez atrybutu: nazwa pliku
    for (n, s) in [
        ("plytka.GTL", Some(Side::Top)),
        ("plytka.gbl", Some(Side::Bottom)),
        ("amp-F_Cu.gbr", Some(Side::Top)),
        ("amp-B.Cu.gbr", Some(Side::Bottom)),
        ("Bottom Layer.gbr", Some(Side::Bottom)),
        ("plytka.gbr", None),
    ] {
        assert_eq!(gerber::side(None, Path::new(n)), s, "{n}");
    }
}

#[test]
fn req_02_082_errors_name_the_problem() {
    // brak formatu, jednostek, apertury
    assert!(err("%MOMM*%%ADD10C,1*%D10*X1Y1D03*M02*").contains("FS"));
    assert!(err("%FSLAX46Y46*%%ADD10C,1*%D10*X1Y1D03*M02*").contains("jednost"));
    assert!(err(&format!("{MM}D15*X0Y0D03*M02*")).contains("D15"));
    assert!(err(&format!("{MM}X0Y0D03*M02*")).contains("apertur"));
    assert!(err(&format!("{MM}%ADD10BRAK,1*%D10*X0Y0D03*M02*")).contains("BRAK"));
    // obraz negatywowy i stare transformacje całego pliku
    assert!(err(&format!("{MM}%IPNEG*%M02*")).contains("IPNEG"));
    assert!(err(&format!("{MM}%SFA2.0B1.0*%M02*")).contains("SF"));
    // plik ucięty: w regionie, w bloku %…% i w poleceniu
    assert!(err(&format!("{MM}G36*X0Y0D02*X1000000D01*")).contains("ucięty"));
    assert!(err(&format!("{MM}%ADD10C,1*")).contains("ucięty"));
    assert!(err(&format!("{MM}%ADD10C,1*%D10*X100")).contains("ucięty"));
    // to nie jest Gerber
    assert!(gerber::read(b"M48\nMETRIC\n%\nM30\n").is_err());
    assert!(gerber::read(b"").is_err());
    // numer wiersza w komunikacie
    assert!(err(&format!("{MM}D15*\nX0Y0D03*M02*")).contains("wiersz 4"));
    // brak M02: import z ostrzeżeniem
    let r = gerber::read(format!("{MM}%ADD10C,1*%D10*X0Y0D03*").as_bytes()).unwrap();
    assert!(
        r.warnings.iter().any(|w| w.contains("M02")),
        "{:?}",
        r.warnings
    );
}

#[test]
fn req_02_082_demo_board_image() {
    let r = gerber::read(TOP).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(
        r.image.len(),
        6,
        "dwie sieci, wylewka, pad w wylewce, dwie ścieżki"
    );
    let b = bounds(&r);
    near(b.x0, 104.0, 0.002);
    near(b.y1, -103.85, 0.002);
    // wylewka 25 × 8 z otworem ⌀3 i padem ⌀2
    let pour: Vec<_> = r
        .image
        .iter()
        .filter(|p| bbox(p).unwrap().y1 < -119.0)
        .cloned()
        .collect();
    near(area(&pour), 200.0 - PI * 2.25 + PI, 0.02);
    // makro RoundRect: 2 × 3 z promieniem 0,4
    let rr = g(&format!(
        "{}%ADD14RoundRect,2X3X0.4*%D14*X0Y0D03*",
        std::str::from_utf8(TOP)
            .unwrap()
            .split_once("%AMRoundRect")
            .map(|(_, t)| format!("%AMRoundRect{}%", t.split_once('%').unwrap().0))
            .unwrap()
    ));
    near(area(&rr.image), 6.0 - (4.0 - PI) * 0.16, 0.003);
}

#[test]
fn req_11_039_board_outline_from_profile_file() {
    let b = gerber::board_outline(EDGE).unwrap();
    near(area(&b), 1200.0, 0.02);
    let r = bbox(&b[0]).unwrap();
    near(r.x0, 100.0, 1e-3);
    near(r.y1, -100.0, 1e-3);
    // zaokrąglone rogi i okrągłe wycięcie
    let text = format!(
        "{MM}%ADD10C,0.1*%D10*G75*G01*X2000000Y0D02*X20000000D01*Y10000000D01*X0D01*Y2000000D01*\
         G03*X2000000Y0I2000000J0D01*G01*X12000000Y5000000D02*G02*X12000000Y5000000I-2000000J0D01*M02*"
    );
    let b = gerber::board_outline(text.as_bytes()).unwrap();
    near(area(&b), 200.0 - (4.0 - PI) - 4.0 * PI, 0.02);
    // profil narysowany jako region
    let text = format!("{MM}G01*G36*X0Y0D02*X20000000D01*Y10000000D01*X0D01*Y0D01*G37*M02*");
    near(
        area(&gerber::board_outline(text.as_bytes()).unwrap()),
        200.0,
        0.01,
    );
    // kontur otwarty
    let text = format!("{MM}%ADD10C,0.1*%D10*G01*X0Y0D02*X20000000D01*Y10000000D01*M02*");
    let e = gerber::board_outline(text.as_bytes()).unwrap_err();
    assert!(e.to_string().contains("zamknięt"), "{e}");
}

// ---------- Excellon ----------

fn holes(text: &str) -> Vec<excellon::Hole> {
    excellon::read(text.as_bytes())
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .holes
}

#[test]
fn req_02_083_excellon_number_formats() {
    // otwór ⌀0,8 w (10,5; 20) mm w różnych zapisach
    for text in [
        "M48\nMETRIC\nT1C0.800\n%\nG90\nG05\nT1\nX10.5Y20.0\nM30\n",
        // zera wiodące zachowane (LZ): brakujące cyfry z prawej
        "M48\nMETRIC,LZ,000.000\nT01C0.8\n%\nT01\nX0105Y02\nT00\nM30\n",
        // zera końcowe zachowane (TZ): brakujące cyfry z lewej
        "M48\r\nMETRIC,TZ\r\nT01F00S00C0.8\r\n%\r\nT01\r\nX10500Y20000\r\nM30\r\n",
        // cale 2.4
        "M48\nINCH,TZ\nT1C0.0315\n%\nT1\nX4134Y7874\nM30\n",
        // format z komentarza
        "M48\n;FILE_FORMAT=4:4\nMETRIC,LZ\nT1C0.8\n%\nT1\nX00105Y0020\nM30\n",
        "M48\nM71\nT1C0.8\nM95\nT1\nX10.5Y20\nM30\n",
        // przyrostowo
        "M48\nMETRIC\nT1C0.8\n%\nT1\nG91\nX10.5Y20.0\nM30\n",
    ] {
        let h = holes(text);
        assert_eq!(h.len(), 1, "{text}");
        near(h[0].from.x, 10.5, 0.003);
        near(h[0].from.y, 20.0, 0.003);
        near(h[0].diameter, 0.8, 0.001);
        assert_eq!(h[0].from, h[0].to);
    }
}

#[test]
fn req_02_083_excellon_slots_repeat_and_modal() {
    let h = holes("M48\nMETRIC\nT1C1.0\nT2C2.0\n%\nT1\nX1.0Y1.0\nX5.0\nR3X2.0\nT2\nX10.0Y10.0G85X14.0Y10.0\nG00X20.0Y0.0\nM15\nG01X20.0Y5.0\nX25.0Y5.0\nM16\nG05\nX30.0Y1.0\nM30\n");
    assert_eq!(h.len(), 2 + 3 + 1 + 2 + 1);
    assert_eq!(h[1].from, Point::new(5.0, 1.0));
    assert_eq!(h[4].from, Point::new(11.0, 1.0));
    assert_eq!((h[5].from.x, h[5].to.x, h[5].diameter), (10.0, 14.0, 2.0));
    assert_eq!(h[7].to, Point::new(25.0, 5.0));
    assert_eq!(h[8].from, h[8].to);
}

#[test]
fn req_02_083_excellon_errors() {
    let e = |t: &str| excellon::read(t.as_bytes()).unwrap_err().to_string();
    assert!(e("M48\nMETRIC\nT1C0.8\n%\nT3\nX1.0Y1.0\nM30\n").contains("T3"));
    assert!(e("M48\nT1C0.8\n%\nT1\nX1.0Y1.0\nM30\n").contains("jednost"));
    assert!(e("M48\nMETRIC\nT1C0.8\n%\nX1.0Y1.0\nM30\n").contains("narzędzi"));
    assert!(excellon::read(b"").is_err());
    // liczby bez kropki i bez LZ/TZ: przyjęty format jest w ostrzeżeniu
    let r = excellon::read(b"M48\nMETRIC\nT1C0.8\n%\nT1\nX10500Y20000\nM30\n").unwrap();
    near(r.holes[0].from.x, 10.5, 1e-6);
    assert!(!r.warnings.is_empty());
}

// ---------- wspólna droga importu ----------

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/pcb")
        .join(name)
}

#[test]
fn req_02_082_083_import_file_into_document() {
    let opt = ImportOptions::default();
    let mut doc = bc_doc::Document::new("t");
    let imp = import_file(&fixture("demo-F_Cu.gbr"), &opt).unwrap();
    assert_eq!(imp.items.len(), 6);
    let a = apply(&mut doc, &imp, &opt).unwrap();
    assert_eq!(a.ids.len(), 1, "jedna grupa");
    assert!(doc.layers.iter().any(|l| l.name == "Copper Top"));
    let imp = import_file(&fixture("demo-PTH.drl"), &opt).unwrap();
    assert_eq!(imp.items.len(), 5);
    apply(&mut doc, &imp, &opt).unwrap();
    assert!(doc.layers.iter().any(|l| l.name == "Drill"));
    doc.validate().unwrap();
    // rozszerzenia
    for (n, f) in [
        ("a.gbr", Format::Gerber),
        ("a.GTL", Format::Gerber),
        ("a.gm1", Format::Gerber),
        ("a.drl", Format::Excellon),
        ("a.xln", Format::Excellon),
    ] {
        assert_eq!(Format::from_path(Path::new(n)), Some(f), "{n}");
    }
    // nietypowe rozszerzenie: decyduje zawartość (wiercenia bywają w .txt)
    let d = std::env::temp_dir().join(format!("bc-io-pcb-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("otwory.txt"), DRILL).unwrap();
    std::fs::write(d.join("miedz.g2l"), TOP).unwrap();
    // otwory w pliku z rozszerzeniem Gerber
    std::fs::write(d.join("zle.gbr"), DRILL).unwrap();
    assert_eq!(
        import_file(&d.join("otwory.txt"), &opt)
            .unwrap()
            .items
            .len(),
        5
    );
    assert_eq!(
        import_file(&d.join("miedz.g2l"), &opt).unwrap().items.len(),
        6
    );
    assert_eq!(
        import_file(&d.join("zle.gbr"), &opt).unwrap().items.len(),
        5
    );
    let _ = std::fs::remove_dir_all(&d);
}

// ---------- odporność ----------

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

#[test]
fn req_02_082_083_mutated_files_never_panic_or_hang() {
    let mut rng = Lcg(0x9cb);
    let t = std::time::Instant::now();
    for seed in [TOP, EDGE, DRILL] {
        for _ in 0..250 {
            let mut m = seed.to_vec();
            for _ in 0..(1 + rng.next() % 6) {
                let i = rng.next() as usize % m.len().max(1);
                match rng.next() % 4 {
                    0 if i < m.len() => m[i] = rng.next() as u8,
                    1 if i < m.len() => {
                        m.remove(i);
                    }
                    2 => m.insert(i, b"0123456789-.*%XYIJDGMT,$x"[rng.next() as usize % 25]),
                    _ => {
                        let n = m.len();
                        let j = rng.next() as usize % n.max(1);
                        m.swap(i.min(n - 1), j);
                    }
                }
            }
            let _ = gerber::read(&m);
            let _ = gerber::board_outline(&m);
            let _ = excellon::read(&m);
        }
    }
    // powtórzenia i liczby, które mnożą geometrię ponad pamięć
    for bad in [
        "%FSLAX46Y46*%%MOMM*%%ADD10C,1*%D10*%SRX99999Y99999I1J1*%X0Y0D03*%SR*%M02*",
        "%FSLAX46Y46*%%MOMM*%%ADD10C,1e300*%D10*X0Y0D03*M02*",
        "%FSLAX46Y46*%%MOMM*%%AMT*5,1,4000000000,0,0,1,0*%%ADD10T*%D10*X0Y0D03*M02*",
        "%FSLAX46Y46*%%MOMM*%%ABD10*%D10*X0Y0D03*%AB*%D10*X0Y0D03*M02*",
        "M48\nMETRIC\nT1C1\n%\nT1\nX1.0Y1.0\nR999999999X1.0\nM30\n",
    ] {
        assert!(
            gerber::read(bad.as_bytes()).is_err() && excellon::read(bad.as_bytes()).is_err(),
            "{bad}"
        );
    }
    assert!(t.elapsed().as_secs() < 90, "{:?}", t.elapsed());
}
