//! Silnik tekstu na fontach z `tools/fixtures/gen_text_fonts.py` (ADR 0019 §8).
//!
//! Wysokość 7 mm daje skalę 0,01 mm na jednostkę: litera ma 6 mm szerokości z odstępem,
//! prostokąt od 0,5 do 5,5 mm, wielka litera 7 mm, mała 5 mm, spacja 3 mm, wiersz 10 mm.

use bc_doc::text::{Align, Flow, FontRef, Run, TextSpec, Warp};
use bc_geom::{bbox, subpaths};
use bc_text::{layout, shx, svg_font, FontKind, FontSource, Laid, Library};

const REGULAR: &[u8] = include_bytes!("fonts/BurnTest-Regular.ttf");
const BOLD: &[u8] = include_bytes!("fonts/BurnTest-Bold.ttf");
const CFF: &[u8] = include_bytes!("fonts/BurnCff-Regular.otf");
const LOCKED: &[u8] = include_bytes!("fonts/BurnLocked-Regular.ttf");

/// Folder tymczasowy usuwany po teście.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("bc-text-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn lib() -> Library {
    let mut l = Library::empty();
    for (n, d) in [
        ("BurnTest-Regular.ttf", REGULAR),
        ("BurnTest-Bold.ttf", BOLD),
        ("BurnCff-Regular.otf", CFF),
        ("BurnLocked-Regular.ttf", LOCKED),
    ] {
        l.add_data(n, d.to_vec(), FontSource::User).unwrap();
    }
    l
}

fn run(text: &str) -> Run {
    Run {
        text: text.into(),
        font: FontRef::new("BurnTest", "Regular"),
        size: 7.0,
        ..Run::default()
    }
}

fn spec(text: &str) -> TextSpec {
    TextSpec {
        runs: vec![run(text)],
        ..TextSpec::default()
    }
}

fn lay(s: &TextSpec) -> Laid {
    layout(&lib(), s, None).unwrap()
}

/// Prostokąty konturów [x0, y0, x1, y1], od lewej.
fn boxes(l: &Laid) -> Vec<[f64; 4]> {
    let mut v: Vec<[f64; 4]> = subpaths(&l.path)
        .iter()
        .filter_map(bbox)
        .map(|r| [r.x0, r.y0, r.x1, r.y1])
        .collect();
    v.sort_by(|a, b| a[0].total_cmp(&b[0]).then(b[1].total_cmp(&a[1])));
    v
}

#[track_caller]
fn near(a: &[[f64; 4]], b: &[[f64; 4]]) {
    assert_eq!(a.len(), b.len(), "{a:?}");
    for (x, y) in a.iter().zip(b) {
        for k in 0..4 {
            assert!((x[k] - y[k]).abs() < 1e-3, "{a:?}\noczekiwane {b:?}");
        }
    }
}

// ---------- fonty ----------

#[test]
fn req_05_001_system_fonts_are_listed_and_usable() {
    let l = Library::with_system();
    let sys: Vec<_> = l
        .faces()
        .into_iter()
        .filter(|f| f.source == FontSource::System)
        .collect();
    // maszyna CI bez fontów: lista jest pusta, a program działa dalej
    if let Some(f) = sys
        .iter()
        .find(|f| f.family.contains("Arial") || f.family.contains("DejaVu Sans"))
    {
        let mut s = spec("Ala");
        s.runs[0].font = FontRef::new(&f.family, &f.style);
        let r = layout(&l, &s, None).unwrap();
        assert!(!r.path.elements().is_empty());
    }
    // wbudowane kreskowe są zawsze
    assert!(l.faces().iter().any(|f| f.source == FontSource::BuiltIn));
}

#[test]
fn req_05_002_user_folder_fonts_are_loaded_and_bad_files_reported() {
    let dir = TempDir::new();
    std::fs::create_dir(dir.path().join("pod")).unwrap();
    std::fs::write(dir.path().join("a.ttf"), REGULAR).unwrap();
    std::fs::write(dir.path().join("pod/b.otf"), CFF).unwrap();
    std::fs::write(dir.path().join("zly.ttf"), b"to nie jest font").unwrap();
    std::fs::write(dir.path().join("opis.txt"), b"tekst").unwrap();
    let mut l = Library::empty();
    let r = l.add_dir(dir.path()).unwrap();
    assert_eq!(r.added, 2);
    assert_eq!(r.failed.len(), 1);
    assert!(r.failed[0].0.ends_with("zly.ttf"));
    let f = l.find(&FontRef::new("BurnTest", "Regular")).unwrap();
    assert_eq!((f.source, f.kind), (FontSource::User, FontKind::Outline));
    assert!(l.add_dir(std::path::Path::new("nie/ma/takiego")).is_err());
}

#[test]
fn req_05_001_truetype_and_cff_give_the_same_outlines() {
    let a = lay(&spec("AO"));
    let mut s = spec("AO");
    s.runs[0].font = FontRef::new("BurnCff", "Regular");
    near(&boxes(&a), &boxes(&lay(&s)));
    near(
        &boxes(&a),
        &[
            [0.5, 0.0, 5.5, 7.0],
            [6.5, 0.0, 11.5, 7.0],
            [7.5, 1.0, 10.5, 6.0],
        ],
    );
}

/// Skompilowany plik SHX: nagłówek, tabela kształtów, opisy.
fn shx_file(shapes: &[(u16, &[u8])]) -> Vec<u8> {
    let mut out = b"AutoCAD-86 shapes V1.0\r\n\x1a".to_vec();
    let first = shapes.iter().map(|s| s.0).min().unwrap();
    let last = shapes.iter().map(|s| s.0).max().unwrap();
    for v in [first, last, shapes.len() as u16] {
        out.extend(v.to_le_bytes());
    }
    for (code, data) in shapes {
        out.extend(code.to_le_bytes());
        out.extend((data.len() as u16).to_le_bytes());
    }
    for (_, data) in shapes {
        out.extend(*data);
    }
    out
}

fn shx_font() -> Vec<u8> {
    shx_file(&[
        // 0: nazwa, wysokość 7 nad linią, 2 pod, tryby 0
        (0, b"PROBA\0\x07\x02\x00\x00"),
        // „I”: 7 w górę, podnieś pióro, wróć w dół i 3 w prawo
        (73, b"\0\x74\x02\x7c\x30\x00"),
        // „L”: w górę bez pióra, w dół 7, w prawo 4, odstęp 2
        (76, b"\0\x02\x74\x01\x7c\x40\x02\x20\x00"),
        // „O”: pełny okrąg oktantami, promień 2, od godziny 3
        (79, b"\0\x02\x40\x01\x0a\x02\x00\x02\x20\x00"),
        // „M”: podkształt „I” dwa razy
        (77, b"\0\x07\x49\x01\x07\x49\x00"),
    ])
}

#[test]
fn req_05_004_shx_font_gives_open_strokes() {
    let mut l = Library::empty();
    l.add_data("proba.shx", shx_font(), FontSource::User)
        .unwrap();
    let f = l.find(&FontRef::new("PROBA", "Regular")).unwrap();
    assert_eq!(f.kind, FontKind::Stroke);
    let mut s = spec("IL");
    s.runs[0].font = FontRef::new("PROBA", "Regular");
    let r = layout(&l, &s, None).unwrap();
    // wysokość 7 mm = 7 jednostek, więc skala 1: „I” w x = 0, „L” od x = 3 do 7
    near(&boxes(&r), &[[0.0, 0.0, 0.0, 7.0], [3.0, 0.0, 7.0, 7.0]]);
    assert!(subpaths(&r.path).iter().all(|p| !bc_geom::is_closed(p)));

    s.runs[0].text = "O".into();
    let r = layout(&l, &s, None).unwrap();
    let b = bbox(&r.path).unwrap();
    assert!(
        (b.width() - 4.0).abs() < 0.01 && (b.height() - 4.0).abs() < 0.01,
        "{b:?}"
    );

    s.runs[0].text = "M".into();
    let r = layout(&l, &s, None).unwrap();
    near(&boxes(&r), &[[0.0, 0.0, 0.0, 7.0], [3.0, 0.0, 3.0, 7.0]]);
}

#[test]
fn req_05_004_broken_shx_is_an_error_not_a_crash() {
    let good = shx_font();
    for n in 0..good.len() {
        let _ = shx::parse(&good[..n]);
    }
    // podkształt wywołujący sam siebie
    let e = shx::parse(&shx_file(&[
        (0, b"X\0\x07\x02\x00\x00"),
        (65, b"\0\x07\x41\x00"),
    ]));
    if let Ok(f) = e {
        assert!(f.glyph('A').is_none_or(|g| g.strokes.len() < 100));
    }
    let e = shx::parse(b"AutoCAD-86 bigfont 1.0\r\n\x1a\0\0\0\0").unwrap_err();
    assert!(e.to_string().contains("bigfont"), "{e}");
}

const SVG_FONT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg"><defs>
<font id="t" horiz-adv-x="600">
<font-face font-family="Kreska" units-per-em="1000" cap-height="700" ascent="800" descent="-200"/>
<missing-glyph horiz-adv-x="500"/>
<glyph unicode=" " horiz-adv-x="300"/>
<glyph glyph-name="I" unicode="I" horiz-adv-x="400" d="M200 0 L200 700"/>
<glyph unicode="&#x105;" d="M0 0 H400 V500"/>
<hkern u1="I" u2="&#x105;" k="100"/>
</font></defs></svg>"#;

#[test]
fn req_05_005_svg_font_strokes_advance_and_kerning() {
    let mut l = Library::empty();
    l.add_data("kreska.svg", SVG_FONT.as_bytes().to_vec(), FontSource::User)
        .unwrap();
    let mut s = spec("I ą");
    s.runs[0].font = FontRef::new("Kreska", "Regular");
    let r = layout(&l, &s, None).unwrap();
    near(&boxes(&r), &[[2.0, 0.0, 2.0, 7.0], [7.0, 0.0, 11.0, 5.0]]);
    s.runs[0].text = "Ią".into();
    let r = layout(&l, &s, None).unwrap();
    near(&boxes(&r), &[[2.0, 0.0, 2.0, 7.0], [3.0, 0.0, 7.0, 5.0]]);
    assert!(svg_font::parse(b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_err());
}

#[test]
fn req_05_006_stick_fonts_are_built_in() {
    let l = Library::empty();
    let sticks: Vec<_> = l
        .faces()
        .into_iter()
        .filter(|f| f.kind == FontKind::Stroke && f.source == FontSource::BuiltIn)
        .collect();
    assert_eq!(sticks.len(), 4);
    for f in sticks {
        let mut s = spec("Zażółć gęślą jaźń");
        s.runs[0].font = FontRef::new(&f.family, &f.style);
        let r = layout(&l, &s, None).unwrap();
        assert!(r.missing.is_empty(), "{}: {:?}", f.family, r.missing);
        assert!(subpaths(&r.path).len() > 20);
    }
}

// ---------- kształtowanie ----------

#[test]
fn req_05_018_kerning_moves_the_pair_and_can_be_off() {
    let mut s = spec("AV");
    near(
        &boxes(&lay(&s)),
        &[[0.5, 0.0, 5.5, 7.0], [5.5, 0.0, 10.5, 7.0]],
    );
    s.runs[0].kerning = false;
    near(
        &boxes(&lay(&s)),
        &[[0.5, 0.0, 5.5, 7.0], [6.5, 0.0, 11.5, 7.0]],
    );
}

#[test]
fn req_05_023_ligature_joins_letters_and_can_be_off() {
    let mut s = spec("fi");
    near(&boxes(&lay(&s)), &[[0.5, 0.0, 8.5, 7.0]]);
    s.runs[0].ligatures = false;
    assert_eq!(boxes(&lay(&s)).len(), 2);
}

#[test]
fn req_05_022_alternate_glyph_by_feature() {
    let mut s = spec("a");
    near(&boxes(&lay(&s)), &[[0.5, 0.0, 5.5, 5.0]]);
    s.runs[0].features = vec!["ss01".into()];
    near(&boxes(&lay(&s)), &[[0.5, 0.0, 5.5, 3.0]]);
    // font mówi, które cechy ma, żeby okno mogło je pokazać
    let l = lib();
    let f = l.features(&FontRef::new("BurnTest", "Regular"));
    assert!(
        f.iter().any(|x| x == "ss01") && f.iter().any(|x| x == "liga"),
        "{f:?}"
    );
    s.runs[0].features = vec!["za-dluga-cecha".into()];
    assert!(layout(&l, &s, None).is_err());
}

// ---------- układ ----------

#[test]
fn req_05_014_lines_go_down_by_font_height() {
    let r = lay(&spec("A\nB"));
    near(&boxes(&r), &[[0.5, 0.0, 5.5, 7.0], [0.5, -10.0, 5.5, -3.0]]);
    assert_eq!(r.lines.len(), 2);
    // pusty wiersz też zajmuje miejsce
    assert_eq!(boxes(&lay(&spec("A\n\nB")))[1][1], -20.0);
}

#[test]
fn req_05_017_letter_and_line_spacing() {
    let mut s = spec("AB\nC");
    s.letter_spacing = 2.0;
    s.line_spacing = 1.5;
    near(
        &boxes(&lay(&s)),
        &[
            [0.5, 0.0, 5.5, 7.0],
            [0.5, -15.0, 5.5, -8.0],
            [8.5, 0.0, 13.5, 7.0],
        ],
    );
}

#[test]
fn req_05_016_alignment() {
    // szerokość wiersza to suma odstępów liter: 12 i 6 mm
    let at = |a| {
        let mut s = spec("AB\nC");
        s.align = a;
        lay(&s).lines.iter().map(|l| l.x).collect::<Vec<_>>()
    };
    assert_eq!(at(Align::Left), [0.0, 0.0]);
    assert_eq!(at(Align::Center), [-6.0, -3.0]);
    assert_eq!(at(Align::Right), [-12.0, -6.0]);
}

#[test]
fn req_05_015_rich_text_mixes_fonts_and_sizes() {
    let s = TextSpec {
        runs: vec![
            run("A"),
            Run {
                font: FontRef::new("BurnTest", "Bold"),
                size: 14.0,
                ..run("B")
            },
        ],
        ..TextSpec::default()
    };
    let r = lay(&s);
    // wspólna linia bazowa; pogrubiony ma brzeg 20 jednostek × 0,02
    near(&boxes(&r), &[[0.5, 0.0, 5.5, 7.0], [6.4, 0.0, 17.6, 14.0]]);
}

#[test]
fn req_05_019_vertical_text_stacks_letters() {
    let mut s = spec("AB\nC");
    s.vertical = true;
    let r = lay(&s);
    // litery pod sobą co wysokość wiersza, następna kolumna po lewej
    near(
        &boxes(&r),
        &[
            [-9.5, 0.0, -4.5, 7.0],
            [0.5, 0.0, 5.5, 7.0],
            [0.5, -10.0, 5.5, -3.0],
        ],
    );
}

#[test]
fn req_05_020_text_wraps_in_frame_and_reports_overflow() {
    // „AB CD” = 12 + 3 + 12 = 27 mm; ramka 20 mm łamie po spacji
    let mut s = spec("AB CD EF");
    s.flow = Flow::Frame { w: 20.0, h: 25.0 };
    let r = lay(&s);
    let texts: Vec<&str> = r.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["AB", "CD", "EF"]);
    // początek układu to lewy górny róg ramki; górna krawędź wielkiej litery przy krawędzi
    assert!((r.lines[0].y + 7.0).abs() < 1e-6, "{:?}", r.lines[0]);
    assert!(r.overflow, "trzy wiersze potrzebują 27 mm");
    s.flow = Flow::Frame { w: 27.0, h: 25.0 };
    let r = lay(&s);
    assert_eq!(r.lines.len(), 2);
    assert!(!r.overflow);
    // słowo szersze od ramki jest dzielone, a nie wychodzi poza nią
    s = spec("ABCDE");
    s.flow = Flow::Frame { w: 13.0, h: 100.0 };
    assert_eq!(lay(&s).lines.len(), 3);
    assert!(lay(&s).lines.iter().all(|l| l.width <= 13.0 + 1e-9));
}

#[test]
fn req_05_016_justify_and_alignment_in_frame() {
    let mut s = spec("AB CD EF");
    s.flow = Flow::Frame { w: 30.0, h: 50.0 };
    s.align = Align::Justify;
    let r = lay(&s);
    // „AB CD” rozciągnięte do 30 mm; ostatni wiersz bez rozciągania
    assert!((r.lines[0].width - 30.0).abs() < 1e-6);
    assert!((r.lines[1].width - 12.0).abs() < 1e-6);
    s.align = Align::Right;
    let r = lay(&s);
    assert!((r.lines[0].x - 3.0).abs() < 1e-6 && (r.lines[1].x - 18.0).abs() < 1e-6);
    s.align = Align::Center;
    assert!((lay(&s).lines[1].x - 9.0).abs() < 1e-6);
}

#[test]
fn req_04_079_text_follows_a_path() {
    let l = lib();
    let mut s = spec("AB");
    s.flow = Flow::Path {
        object: 1,
        offset: 4.0,
        flip: false,
    };
    // odcinek pionowy w górę: litery obrócone o 90°, linia bazowa na ścieżce
    let up = bc_geom::parse_svg_path("M10 0 L10 100").unwrap();
    let r = layout(&l, &s, Some(&up)).unwrap();
    let mut b = boxes(&r);
    b.sort_by(|a, b| a[1].total_cmp(&b[1]));
    near(&b, &[[3.0, 4.5, 10.0, 9.5], [3.0, 10.5, 10.0, 15.5]]);
    // druga strona ścieżki
    s.flow = Flow::Path {
        object: 1,
        offset: 0.0,
        flip: true,
    };
    let b = bbox(&layout(&l, &s, Some(&up)).unwrap().path).unwrap();
    assert!(
        (b.x0 - 10.0).abs() < 1e-3 && (b.x1 - 17.0).abs() < 1e-3,
        "{b:?}"
    );
    // tekst dłuższy niż ścieżka: reszta jest pominięta i zgłoszona
    let short = bc_geom::parse_svg_path("M0 0 L8 0").unwrap();
    let r = layout(&l, &s, Some(&short)).unwrap();
    assert!(r.overflow);
    assert_eq!(boxes(&r).len(), 1);
    // na ścieżce zamkniętej koniec tekstu zachodzi na początek: też zgłoszone
    for (loop_, over) in [
        ("M0 0 L2 0 L2 2 L0 2 Z", true),
        ("M0 0 L9 0 L9 9 L0 9 Z", false),
    ] {
        let p = bc_geom::parse_svg_path(loop_).unwrap();
        assert_eq!(layout(&l, &s, Some(&p)).unwrap().overflow, over, "{loop_}");
    }
    assert!(layout(&l, &s, None).is_err(), "brak ścieżki to błąd");
}

#[test]
fn req_02_013_text_on_circle_keeps_letters_on_the_curve() {
    let mut s = spec("ABCDEFGH");
    s.flow = Flow::Path {
        object: 1,
        offset: 0.0,
        flip: true,
    };
    let c = bc_geom::ellipse_path(0.0, 0.0, 30.0, 30.0);
    let r = layout(&lib(), &s, Some(&c)).unwrap();
    for p in subpaths(&r.path) {
        let q = bbox(&p).unwrap().center();
        let d = q.to_vec2().hypot();
        assert!(
            (33.0..34.0).contains(&d),
            "środek litery 3,5 mm nad okręgiem: {d}"
        );
    }
}

#[test]
fn req_04_049_text_fills_a_shape() {
    let mut s = spec("ABCD");
    // trójkąt o podstawie 80 mm: wysokość liter rośnie do środka
    s.warp = Some(Warp {
        shape: "M0 0 L80 0 L40 40 Z".into(),
    });
    let r = lay(&s);
    let b = bbox(&r.path).unwrap();
    assert!(
        b.x0 >= -0.01 && b.x1 <= 80.01 && b.y0 >= -0.01 && b.y1 <= 40.01,
        "{b:?}"
    );
    let v = boxes(&r);
    assert_eq!(v.len(), 4);
    assert!(v[1][3] > v[0][3] + 5.0 && v[2][3] > v[3][3] + 5.0, "{v:?}");
    // górna krawędź litery idzie za bokiem trójkąta, a nie po cięciwie
    let first = bc_geom::flatten(&subpaths(&r.path)[0], 0.01);
    for p in &first[0] {
        assert!(p.y <= p.x.min(80.0 - p.x) + 0.05, "{p:?} poza kształtem");
    }
    s.warp = Some(Warp {
        shape: "M0 0 L10 0".into(),
    });
    assert!(layout(&lib(), &s, None).is_err(), "otwarty kształt");
}

#[test]
fn req_05_024_weld_joins_overlapping_letters() {
    let mut s = spec("AB");
    s.letter_spacing = -2.0;
    assert_eq!(boxes(&lay(&s)).len(), 2);
    s.weld = true;
    near(&boxes(&lay(&s)), &[[0.5, 0.0, 9.5, 7.0]]);
    // otwór w „O” zostaje
    s = spec("O");
    s.weld = true;
    assert_eq!(boxes(&lay(&s)).len(), 2);
}

#[test]
fn req_05_024_weld_leaves_single_line_fonts_open() {
    let mut s = spec("AB");
    s.runs[0].font = FontRef::default();
    s.weld = true;
    let r = layout(&Library::empty(), &s, None).unwrap();
    assert!(subpaths(&r.path).iter().any(|p| !bc_geom::is_closed(p)));
}

#[test]
fn req_05_012_carets_for_editing() {
    let r = lay(&spec("Aą\nB"));
    // kursor przed każdym znakiem i na końcu; indeksy w znakach, nie w bajtach
    let c: Vec<(usize, f64, f64)> = r.carets.iter().map(|c| (c.index, c.x, c.y)).collect();
    assert_eq!(
        c,
        [
            (0, 0.0, 0.0),
            (1, 6.0, 0.0),
            (2, 12.0, 0.0),
            (3, 0.0, -10.0),
            (4, 6.0, -10.0)
        ]
    );
    assert_eq!(r.carets[0].height, 7.0);
    // ligatura dzieli swoją szerokość między litery
    let r = lay(&spec("fi"));
    assert_eq!(r.carets.len(), 3);
    assert!((r.carets[1].x - 4.5).abs() < 1e-9);
}

// ---------- braki i ograniczenia ----------

#[test]
fn req_05_001_missing_font_and_glyph_are_reported() {
    let mut s = spec("A☃");
    let r = lay(&s);
    assert_eq!(r.missing, ['☃']);
    s.runs[0].font = FontRef::new("Nie Ma Takiego", "Regular");
    let e = layout(&lib(), &s, None).unwrap_err();
    assert!(
        matches!(&e, bc_text::TextError::MissingFont(n) if n.contains("Nie Ma Takiego")),
        "{e}"
    );
}

#[test]
fn req_02_049_font_that_forbids_embedding_is_refused() {
    let l = lib();
    let (name, data) = l.embeddable(&FontRef::new("BurnTest", "Regular")).unwrap();
    assert!(name.ends_with(".ttf"));
    assert_eq!(&data[..], REGULAR);
    let e = l
        .embeddable(&FontRef::new("BurnLocked", "Regular"))
        .unwrap_err();
    assert!(e.to_string().contains("osadz"), "{e}");
}

#[test]
fn limits_and_bad_values_are_errors() {
    let mut s = spec("A");
    s.runs[0].size = f64::NAN;
    assert!(layout(&lib(), &s, None).is_err());
    s.runs[0].size = 0.0;
    assert!(layout(&lib(), &s, None).is_err());
    let s = spec(&"A".repeat(100_001));
    assert!(layout(&lib(), &s, None).is_err());
    assert!(Library::empty()
        .add_data("x.ttf", vec![0; 64], FontSource::User)
        .is_err());
    // pusty tekst jest poprawny i nic nie rysuje
    assert!(lay(&spec("")).path.elements().is_empty());
}
