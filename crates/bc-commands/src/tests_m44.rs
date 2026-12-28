//! Polecenia tekstu M4.4 (ADR 0019). Wymiary fontu testowego: patrz `bc-text/tests/text.rs`.

use bc_doc::text::{Align, Flow, TextSpec};
use bc_doc::Kind;
use serde_json::{json, Value};

use crate::prefs::PrefStore;
use crate::{Registry, Session, Workbench};

const REGULAR: &[u8] = include_bytes!("../../bc-text/tests/fonts/BurnTest-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../bc-text/tests/fonts/BurnTest-Bold.ttf");
const LOCKED: &[u8] = include_bytes!("../../bc-text/tests/fonts/BurnLocked-Regular.ttf");

/// Folder tymczasowy usuwany po teście.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("bc-m44-{}-{n}", std::process::id()));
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
struct T {
    r: Registry,
    w: Workbench,
    dir: TempDir,
}

impl T {
    /// Program z folderem fontów użytkownika i pustymi preferencjami.
    fn new() -> T {
        let dir = TempDir::new();
        let fonts = dir.path().join("fonty");
        std::fs::create_dir(&fonts).unwrap();
        for (n, d) in [
            ("BurnTest-Regular.ttf", REGULAR),
            ("BurnTest-Bold.ttf", BOLD),
            ("BurnLocked-Regular.ttf", LOCKED),
        ] {
            std::fs::write(fonts.join(n), d).unwrap();
        }
        let mut t = T {
            r: Registry::builtin(),
            w: Workbench::new(Session::default()),
            dir,
        };
        t.w.prefs = Some(PrefStore::new(t.dir.path().join("prefs")));
        let p = t.path("fonty");
        t.run("font.folders", json!({"add": p}));
        t
    }

    fn path(&self, n: &str) -> String {
        self.dir.path().join(n).to_string_lossy().into_owned()
    }

    fn run(&mut self, id: &str, p: Value) -> Value {
        self.w
            .execute(&self.r, id, p.clone())
            .unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    fn err(&mut self, id: &str, p: Value) -> String {
        self.w.execute(&self.r, id, p).unwrap_err().to_string()
    }

    fn add(&mut self, extra: Value) -> u64 {
        let mut p = json!({"text": "AB", "x": 10, "y": 20, "font": "BurnTest", "size": 7});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        self.run("text.add", p)["id"].as_u64().unwrap()
    }

    fn spec(&self, id: u64) -> TextSpec {
        match &self.w.active().doc.find(id).unwrap().kind {
            Kind::Text { spec, .. } => (**spec).clone(),
            k => panic!("{k:?}"),
        }
    }

    #[track_caller]
    fn bbox(&self, id: u64, want: [f64; 4]) {
        let b = self.w.active().doc.bbox_of(id).unwrap().unwrap();
        let got = [b.x0, b.y0, b.x1, b.y1];
        assert!(
            got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3),
            "{got:?} zamiast {want:?}"
        );
    }

    fn faces(&mut self, p: Value) -> Vec<String> {
        self.run("font.list", p)["fonts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["family"].as_str().unwrap().to_string())
            .collect()
    }
}

// ---------- obiekt tekstu ----------

#[test]
fn req_02_012_text_object_stays_editable() {
    let mut t = T::new();
    let id = t.add(json!({}));
    // x, y to początek linii bazowej
    t.bbox(id, [10.5, 20.0, 21.5, 27.0]);
    t.run("text.set", json!({"id": id, "text": "A\nB", "size": 14}));
    t.bbox(id, [11.0, 0.0, 21.0, 34.0]);
    assert_eq!(t.spec(id).plain(), "A\nB");
    t.run("edit.undo", json!({}));
    t.bbox(id, [10.5, 20.0, 21.5, 27.0]);
    // obrót i skala obiektu przeżywają edycję treści
    t.run(
        "object.transform",
        json!({"ids": [id], "scale": [2, 2], "anchor": [10, 20]}),
    );
    t.run("text.set", json!({"id": id, "text": "A"}));
    t.bbox(id, [11.0, 20.0, 21.0, 34.0]);
}

#[test]
fn req_02_012_text_survives_save_and_missing_font() {
    let mut t = T::new();
    let id = t.add(json!({"text": "Ząb"}));
    let f = t.path("tekst.bcraft");
    t.run("file.save", json!({"path": f}));
    let before = t.w.active().doc.bbox_of(id).unwrap();
    // drugi komputer: bez fontu
    let r = Registry::builtin();
    let mut w = Workbench::new(Session::default());
    w.execute(&r, "file.open", json!({"path": f})).unwrap();
    assert_eq!(w.active().doc.bbox_of(id).unwrap(), before);
    let i = w.execute(&r, "text.info", json!({"id": id})).unwrap();
    assert_eq!(i["missing_fonts"], json!(["BurnTest Regular"]));
    // edycja nie podmienia fontu po cichu
    let e = w
        .execute(&r, "text.set", json!({"id": id, "text": "x"}))
        .unwrap_err();
    assert!(e.to_string().contains("BurnTest"), "{e}");
    assert_eq!(w.active().doc.bbox_of(id).unwrap(), before);
    w.execute(&r, "text.set", json!({"id": id, "font": "Hershey Sans"}))
        .unwrap();
}

#[test]
fn req_02_049_embedded_fonts_work_on_another_computer() {
    let mut t = T::new();
    let id = t.add(json!({}));
    let locked = t.add(json!({"font": "BurnLocked"}));
    let r = t.run("font.embed", json!({"on": true}));
    assert_eq!(r["embedded"], json!(["BurnTest Regular"]));
    assert_eq!(r["refused"].as_array().unwrap().len(), 1);
    let f = t.path("osadzony.bcraft");
    t.run("file.save", json!({"path": f}));
    let r = Registry::builtin();
    let mut w = Workbench::new(Session::default());
    w.execute(&r, "file.open", json!({"path": f})).unwrap();
    w.execute(&r, "text.set", json!({"id": id, "text": "A"}))
        .unwrap();
    assert!(w
        .execute(&r, "text.set", json!({"id": locked, "text": "A"}))
        .is_err());
    // bez osadzania plik nie zawiera fontu
    t.run("font.embed", json!({"on": false}));
    assert!(t.w.active().doc.fonts.is_empty());
}

#[test]
fn req_02_014_text_in_frame_command() {
    let mut t = T::new();
    let id = t.add(json!({"text": "AB CD EF", "frame": [27, 25]}));
    // x, y to lewy górny róg ramki
    t.bbox(id, [10.5, 3.0, 36.5, 20.0]);
    let r = t.run("text.set", json!({"id": id, "frame": [20, 25]}));
    assert_eq!(r["overflow"], true);
    t.run("text.set", json!({"id": id, "frame": null}));
    assert_eq!(t.spec(id).flow, Flow::Point);
    assert!(t
        .err("text.set", json!({"id": id, "frame": [0, 5]}))
        .contains("ramk"));
}

#[test]
fn req_05_015_part_of_text_gets_its_own_style() {
    let mut t = T::new();
    let id = t.add(json!({"text": "ABC"}));
    t.run(
        "text.set",
        json!({"id": id, "range": [1, 2], "style": "Bold", "size": 14}),
    );
    let s = t.spec(id);
    let runs: Vec<(&str, &str, f64)> = s
        .runs
        .iter()
        .map(|r| (r.text.as_str(), r.font.style.as_str(), r.size))
        .collect();
    assert_eq!(
        runs,
        [
            ("A", "Regular", 7.0),
            ("B", "Bold", 14.0),
            ("C", "Regular", 7.0)
        ]
    );
    // zmiana treści zachowuje style liter, które zostały
    t.run("text.set", json!({"id": id, "text": "AxBC"}));
    let s = t.spec(id);
    assert_eq!(s.runs.len(), 3);
    assert_eq!(
        (s.runs[0].text.as_str(), s.runs[1].text.as_str()),
        ("Ax", "B")
    );
    // jednakowe sąsiednie fragmenty się łączą
    t.run("text.set", json!({"id": id, "style": "Regular", "size": 7}));
    assert_eq!(t.spec(id).runs.len(), 1);
    assert!(t
        .err("text.set", json!({"id": id, "range": [3, 9], "size": 5}))
        .contains("range"));
}

#[test]
fn req_05_016_options_are_stored() {
    let mut t = T::new();
    let id = t.add(json!({"align": "center", "letter_spacing": 1, "line_spacing": 1.5,
        "vertical": false, "weld": true, "kerning": false, "ligatures": false, "features": ["ss01"]}));
    let s = t.spec(id);
    assert_eq!(s.align, Align::Center);
    assert_eq!((s.letter_spacing, s.line_spacing, s.weld), (1.0, 1.5, true));
    assert!(!s.runs[0].kerning && !s.runs[0].ligatures);
    assert_eq!(s.runs[0].features, ["ss01"]);
    // środek tekstu w x = 10
    let b = t.w.active().doc.bbox_of(id).unwrap().unwrap();
    assert!((b.center().x - 9.5).abs() < 0.51, "{b:?}");
}

#[test]
fn req_05_021_break_into_lines_keeps_positions() {
    let mut t = T::new();
    let id = t.add(json!({"text": "AB\nCD\n\nE"}));
    let before = t.w.active().doc.bbox_of(id).unwrap().unwrap();
    let ids: Vec<u64> = t.run("text.lines", json!({"id": id}))["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    // pusty wiersz nie tworzy obiektu
    assert_eq!(ids.len(), 3);
    assert!(t.w.active().doc.find(id).is_none());
    assert_eq!(t.spec(ids[1]).plain(), "CD");
    t.bbox(ids[1], [10.5, 10.0, 21.5, 17.0]);
    let after = ids
        .iter()
        .map(|i| t.w.active().doc.bbox_of(*i).unwrap().unwrap())
        .reduce(|a, b| a.union(b))
        .unwrap();
    assert!((after.y0 - before.y0).abs() < 1e-6 && (after.x1 - before.x1).abs() < 1e-6);
}

#[test]
fn text_converts_to_path_only_on_request() {
    let mut t = T::new();
    let id = t.add(json!({}));
    t.run("path.convert", json!({"ids": [id]}));
    assert!(matches!(
        t.w.active().doc.find(id).unwrap().kind,
        Kind::Path { .. }
    ));
    t.bbox(id, [10.5, 20.0, 21.5, 27.0]);
}

// ---------- ścieżka i wypaczanie ----------

fn line(t: &mut T, d: &str) -> u64 {
    t.run("shape.path", json!({"d": d}))["id"].as_u64().unwrap()
}

#[test]
fn req_04_079_text_on_path_follows_edits_of_the_path() {
    let mut t = T::new();
    let path = line(&mut t, "M50 50 L150 50");
    let id = t.add(json!({}));
    t.run(
        "text.on_path",
        json!({"id": id, "path_id": path, "offset": 5}),
    );
    t.bbox(id, [55.5, 50.0, 66.5, 57.0]);
    // przesunięcie ścieżki przesuwa tekst w tym samym kroku cofania
    t.run(
        "object.transform",
        json!({"ids": [path], "translate": [0, 30]}),
    );
    t.bbox(id, [55.5, 80.0, 66.5, 87.0]);
    t.run("edit.undo", json!({}));
    t.bbox(id, [55.5, 50.0, 66.5, 57.0]);
    // tekst nie daje się odsunąć od ścieżki
    t.run(
        "object.transform",
        json!({"ids": [id], "translate": [0, 30]}),
    );
    t.bbox(id, [55.5, 50.0, 66.5, 57.0]);
    // usunięcie ścieżki zostawia tekst na miejscu
    t.run("object.delete", json!({"ids": [path]}));
    t.bbox(id, [55.5, 50.0, 66.5, 57.0]);
    assert_eq!(t.spec(id).flow, Flow::Point);
}

#[test]
fn req_02_013_detach_and_bad_targets() {
    let mut t = T::new();
    let path = line(&mut t, "M50 50 L150 50");
    let id = t.add(json!({"path_id": path}));
    assert!(matches!(t.spec(id).flow, Flow::Path { object, .. } if object == path));
    t.run("text.on_path", json!({"id": id, "path_id": null}));
    assert_eq!(t.spec(id).flow, Flow::Point);
    assert!(t
        .err("text.on_path", json!({"id": id, "path_id": id}))
        .contains("ścieżk"));
    assert!(t
        .err("text.on_path", json!({"id": id, "path_id": 999}))
        .contains("999"));
}

#[test]
fn req_04_049_warp_to_shape_and_back() {
    let mut t = T::new();
    let id = t.add(json!({"text": "ABCD"}));
    let tri = line(&mut t, "M100 100 L180 100 L140 140 Z");
    t.run("text.warp", json!({"id": id, "shape_id": tri}));
    let b = t.w.active().doc.bbox_of(id).unwrap().unwrap();
    assert!(
        b.x0 > 99.9 && b.x1 < 180.1 && b.y0 > 99.9 && b.y1 < 140.1,
        "{b:?}"
    );
    // kształt zostaje w projekcie, a tekst dalej można edytować
    assert!(t.w.active().doc.find(tri).is_some());
    t.run("text.set", json!({"id": id, "text": "AB"}));
    assert!(t.spec(id).warp.is_some());
    t.run("text.warp", json!({"id": id, "shape_id": null}));
    assert!(t.spec(id).warp.is_none());
    // gotowe kształty
    for preset in ["arc", "bulge", "wave", "flag", "cone"] {
        t.run(
            "text.warp",
            json!({"id": id, "preset": preset, "amount": 40}),
        );
        assert!(t.spec(id).warp.is_some(), "{preset}");
    }
}

#[test]
fn text_layout_preview_does_not_change_the_document() {
    let mut t = T::new();
    let id = t.add(json!({}));
    let rev = t.w.active().revision;
    let r = t.run("text.layout", json!({"id": id, "text": "ABC"}));
    assert_eq!(r["carets"].as_array().unwrap().len(), 4);
    assert!(r["d"].as_str().unwrap().starts_with('M'));
    assert_eq!(t.w.active().revision, rev);
    assert_eq!(t.spec(id).plain(), "AB");
}

// ---------- menedżer fontów ----------

#[test]
fn req_05_007_search_fonts() {
    let mut t = T::new();
    assert_eq!(t.faces(json!({"query": "burnt"})), ["BurnTest", "BurnTest"]);
    assert_eq!(t.faces(json!({"query": "bold burn"})), ["BurnTest"]);
    assert!(t.faces(json!({"query": "nie ma takiego"})).is_empty());
    assert!(t
        .faces(json!({"kind": "stroke"}))
        .iter()
        .all(|f| f.starts_with("Hershey")));
}

#[test]
fn req_05_008_favorites_and_009_hidden_persist() {
    let mut t = T::new();
    t.run("font.mark", json!({"family": "BurnTest", "favorite": true}));
    t.run("font.mark", json!({"family": "BurnLocked", "hidden": true}));
    let mut fav = t.faces(json!({"favorites": true}));
    fav.dedup();
    assert_eq!(fav, ["BurnTest"]);
    assert!(t.faces(json!({"query": "locked"})).is_empty());
    assert_eq!(
        t.faces(json!({"query": "locked", "hidden": true})),
        ["BurnLocked"]
    );
    // nowe uruchomienie programu z tymi samymi preferencjami
    let mut w = Workbench::new(Session::default());
    w.prefs = Some(PrefStore::new(t.dir.path().join("prefs")));
    let r = w
        .execute(&t.r, "font.list", json!({"favorites": true}))
        .unwrap();
    assert_eq!(r["fonts"].as_array().unwrap().len(), 2);
}

#[test]
fn req_05_009_hiding_a_font_does_not_break_texts() {
    let mut t = T::new();
    let id = t.add(json!({}));
    t.run("font.mark", json!({"family": "BurnTest", "hidden": true}));
    t.run("text.set", json!({"id": id, "text": "A"}));
}

#[test]
fn req_05_010_categories() {
    let mut t = T::new();
    t.run(
        "font.mark",
        json!({"family": "BurnTest", "categories": ["Szyldy", "Drewno"]}),
    );
    t.run(
        "font.mark",
        json!({"family": "Hershey Script", "categories": ["Szyldy"]}),
    );
    let r = t.run("font.list", json!({"category": "Szyldy"}));
    let mut f: Vec<_> = r["fonts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["family"].clone())
        .collect();
    f.dedup();
    assert_eq!(f, [json!("BurnTest"), json!("Hershey Script")]);
    assert_eq!(r["categories"], json!(["Drewno", "Szyldy"]));
    t.run("font.mark", json!({"family": "BurnTest", "categories": []}));
    assert_eq!(
        t.run("font.list", json!({}))["categories"],
        json!(["Szyldy"])
    );
}

#[test]
fn req_05_011_recent_fonts() {
    let mut t = T::new();
    t.add(json!({}));
    let id = t.add(json!({"font": "Hershey Sans"}));
    assert_eq!(
        t.run("font.list", json!({}))["recent"],
        json!(["Hershey Sans", "BurnTest"])
    );
    t.run("text.set", json!({"id": id, "font": "BurnTest"}));
    assert_eq!(
        t.run("font.list", json!({}))["recent"],
        json!(["BurnTest", "Hershey Sans"])
    );
}

#[test]
fn req_05_002_font_folder_add_and_remove() {
    let mut t = T::new();
    let p = t.path("fonty");
    let r = t.run("font.folders", json!({}));
    assert_eq!(r["folders"], json!([p]));
    t.run("font.folders", json!({"remove": p}));
    assert!(t.faces(json!({"query": "BurnTest"})).is_empty());
    // plik fontu na dysku zostaje
    assert!(std::path::Path::new(&p)
        .join("BurnTest-Regular.ttf")
        .exists());
    assert!(!t
        .err("font.folders", json!({"add": "Z:/nie/ma"}))
        .is_empty());
}

// ---------- pisownia ----------

#[test]
fn req_05_025_spelling_with_user_dictionaries() {
    let mut t = T::new();
    let id = t.add(json!({"text": "laser żułw", "font": "Hershey Sans"}));
    // bez słownika program mówi, czego brakuje
    assert!(t.err("text.spell", json!({"id": id})).contains("słownik"));
    let d = t.dir.path().join("slowniki");
    std::fs::create_dir(&d).unwrap();
    std::fs::write(d.join("pl_PL.aff"), "SET UTF-8\nTRY óuż\n").unwrap();
    std::fs::write(d.join("pl_PL.dic"), "2\nlaser\nżółw\n").unwrap();
    let r = t.run("text.dictionaries", json!({"folder": d.to_string_lossy()}));
    assert_eq!(r["available"], json!(["pl_PL"]));
    t.run("text.dictionaries", json!({"languages": ["pl_PL"]}));
    let r = t.run("text.spell", json!({"id": id}));
    assert_eq!(r["errors"][0]["word"], "żułw");
    assert_eq!(
        (&r["errors"][0]["start"], &r["errors"][0]["end"]),
        (&json!(6), &json!(10))
    );
    // własne słowo użytkownika
    t.run("text.dictionaries", json!({"add_word": "żułw"}));
    assert_eq!(t.run("text.spell", json!({"id": id}))["errors"], json!([]));
}

// ---------- test materiału ----------

#[test]
fn req_07_098_material_test_uses_own_sample() {
    let mut t = T::new();
    let text = t.add(json!({"text": "AO"}));
    let grid = json!({"kind": "grid", "width": 60, "height": 60,
        "x": {"param": "speed", "from": 10, "to": 30, "steps": 3},
        "y": {"param": "power_max", "from": 20, "to": 60, "steps": 2}, "sample_ids": [text]});
    let r = t.run("test.create", grid.clone());
    let cells = r["cells"].as_array().unwrap().clone();
    assert_eq!(cells.len(), 6);
    let doc = &t.w.active().doc;
    for c in &cells {
        let id = c["id"].as_u64().unwrap();
        // trzy kontury próbki w każdym polu, z ustawieniami pola
        let n: usize = doc
            .paths_of(id)
            .unwrap()
            .iter()
            .map(|(_, _, p)| bc_geom::subpath_count(p))
            .sum();
        assert_eq!(n, 3);
        assert!(doc.find(id).unwrap().cut.is_some());
    }
    // proporcje próbki zostają: 11 × 7 mm
    let b = doc
        .bbox_of(cells[0]["id"].as_u64().unwrap())
        .unwrap()
        .unwrap();
    assert!((b.width() / b.height() - 11.0 / 7.0).abs() < 1e-3, "{b:?}");
    // próbka zostaje w projekcie
    assert!(doc.find(text).is_some());
    let mut kerf = grid;
    kerf["kind"] = json!("kerf");
    kerf["x"] = Value::Null;
    kerf["y"] = Value::Null;
    assert!(t.err("test.create", kerf).contains("grid"));
}

/// Obraz jako próbka: każde pole to ten sam obraz z własną mocą i prędkością.
#[test]
fn req_07_098_material_test_uses_an_image() {
    let mut t = T::new();
    // szary obraz BMP 40 × 20 px, 24 bity
    let mut bmp = b"BM".to_vec();
    for v in [
        54 + 2400u32,
        0,
        54,
        40,
        40,
        20,
        1 | (24 << 16),
        0,
        2400,
        0,
        0,
        0,
        0,
    ] {
        bmp.extend(v.to_le_bytes());
    }
    bmp.extend([90u8; 2400]);
    let file = t.path("probka.bmp");
    std::fs::write(&file, &bmp).unwrap();
    let img = t.run(
        "image.place",
        json!({"path": file, "x": 100, "y": 100, "width": 40}),
    )["id"]
        .as_u64()
        .unwrap();
    let grid = json!({"kind": "grid", "width": 60, "height": 60, "settings": {"mode": "fill"},
        "x": {"param": "speed", "from": 10, "to": 30, "steps": 3},
        "y": {"param": "power_max", "from": 20, "to": 60, "steps": 2}, "sample_ids": [img]});
    let r = t.run("test.create", grid.clone());
    let doc = &t.w.active().doc;
    let layer = r["layer"].as_u64().unwrap() as u8;
    assert_eq!(doc.layer(layer).unwrap().mode, bc_doc::LayerMode::Image);
    for c in r["cells"].as_array().unwrap() {
        let o = doc.find(c["id"].as_u64().unwrap()).unwrap();
        assert_eq!(o.kind.type_name(), "image");
        assert!(o.cut.is_some());
        let b = doc.bbox_of(o.id).unwrap().unwrap();
        assert!((b.width() / b.height() - 2.0).abs() < 1e-6, "{b:?}");
        assert!(b.x1 < 75.0 && b.y1 < 75.0, "{b:?}");
    }
    let mut two = grid;
    let text = t.add(json!({"text": "A"}));
    two["sample_ids"] = json!([img, text]);
    assert!(t.err("test.create", two).contains("obraz"));
}
