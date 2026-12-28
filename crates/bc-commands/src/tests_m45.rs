//! Kody i dane zmienne jako polecenia (M4.5, ADR 0020).

use std::time::{Duration, Instant};

use bc_doc::{Kind, LayerMode};
use serde_json::{json, Value};

use crate::prefs::PrefStore;
use crate::{Registry, Session, Workbench};

const REGULAR: &[u8] = include_bytes!("../../bc-text/tests/fonts/BurnTest-Regular.ttf");

/// Folder tymczasowy usuwany po teście.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("bc-m45-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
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
    fn new() -> T {
        let dir = TempDir::new();
        let fonts = dir.0.join("fonty");
        std::fs::create_dir(&fonts).unwrap();
        std::fs::write(fonts.join("BurnTest-Regular.ttf"), REGULAR).unwrap();
        let mut t = T {
            r: Registry::builtin(),
            w: Workbench::new(Session::default()),
            dir,
        };
        t.w.prefs = Some(PrefStore::new(t.dir.0.join("prefs")));
        t.w.active_mut().clock = Some("2026-03-05T08:09:10".parse().unwrap());
        let p = t.path("fonty");
        t.run("font.folders", json!({"add": p}));
        t
    }

    fn path(&self, n: &str) -> String {
        self.dir.0.join(n).to_string_lossy().into_owned()
    }

    fn file(&self, n: &str, body: &str) -> String {
        let p = self.dir.0.join(n);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
        self.path(n)
    }

    fn run(&mut self, id: &str, p: Value) -> Value {
        self.w
            .execute(&self.r, id, p.clone())
            .unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    fn err(&mut self, id: &str, p: Value) -> String {
        self.w.execute(&self.r, id, p).unwrap_err().to_string()
    }

    fn text(&mut self, extra: Value) -> u64 {
        let mut p =
            json!({"text": "A", "x": 10, "y": 20, "font": "BurnTest", "size": 7, "variable": true});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        self.run("text.add", p)["id"].as_u64().unwrap()
    }

    fn code(&mut self, p: Value) -> u64 {
        self.run("code.add", p)["id"].as_u64().unwrap()
    }

    fn serial(&mut self, extra: Value) {
        let mut f = json!({"kind": "serial"});
        for (k, v) in extra.as_object().unwrap() {
            f[k] = v.clone();
        }
        self.run("data.field_set", json!({"name": "nr", "field": f}));
    }

    /// Treść obiektu dla bieżącego rekordu.
    fn value(&mut self, id: u64) -> Value {
        self.state(id)["value"].clone()
    }

    fn state(&mut self, id: u64) -> Value {
        let d = self.run("data.info", json!({}));
        let all = d["objects"].as_array().unwrap();
        all.iter().find(|o| o["id"] == id).unwrap().clone()
    }

    fn d(&self, id: u64) -> String {
        match &self.w.active().doc.find(id).unwrap().kind {
            Kind::Text { d, .. } | Kind::Code { d, .. } => d.clone(),
            k => panic!("{k:?}"),
        }
    }

    /// Kontury, które dałby zwykły kod o tej treści.
    fn plain(&mut self, symbology: &str, data: &str) -> String {
        let r = self.run(
            "code.preview",
            json!({"symbology": symbology, "data": data}),
        );
        assert_eq!(r["problem"], Value::Null);
        r["d"].as_str().unwrap().to_string()
    }

    fn width(&self, id: u64) -> f64 {
        let b = self.w.active().doc.bbox_of(id).unwrap();
        b.map_or(0.0, |b| b.width())
    }
}

// ---------- kody ----------

#[test]
fn req_02_016_04_010_code_object() {
    let mut t = T::new();
    let r = t.run(
        "code.add",
        json!({"symbology": "qr", "data": "BURN", "x": 10, "y": 20}),
    );
    let id = r["id"].as_u64().unwrap();
    // 21 modułów i cicha strefa 4 z każdej strony, moduł 0,5 mm
    assert_eq!(r["modules"], json!([21, 21]));
    assert_eq!(r["size"], json!([14.5, 14.5]));
    let doc = &t.w.active().doc;
    let layer = doc.find(id).unwrap().layer;
    assert_eq!(doc.layer(layer).unwrap().mode, LayerMode::Fill);
    let b = doc.bbox_of(id).unwrap().unwrap();
    assert!((b.x0 - 12.0).abs() < 1e-3 && (b.y0 - 22.0).abs() < 1e-3);
    // zmiana treści i rodzaju zostawia obiekt i jego miejsce
    t.run("code.set", json!({"id": id, "data": "INNE", "module": 1}));
    assert_eq!(
        t.run("code.info", json!({"id": id}))["size"],
        json!([29.0, 29.0])
    );
    let r = t.run(
        "code.set",
        json!({"id": id, "symbology": "ean13", "data": "590123412345"}),
    );
    assert_eq!(r["text"], "5901234123457");
    t.run("edit.undo", json!({}));
    let i = t.run("code.info", json!({"id": id}));
    assert_eq!(i["spec"]["symbology"], "qr");
    assert_eq!(i["spec"]["data"], "INNE");
    // zła treść: odmowa bez zmiany projektu
    assert!(!t
        .err("code.set", json!({"id": id, "symbology": "ean13"}))
        .is_empty());
    assert_eq!(t.run("code.info", json!({"id": id}))["spec"], i["spec"]);
    assert!(t.err("code.info", json!({"id": 999})).contains("not_found"));
}

#[test]
fn req_04_010_every_listed_example_works() {
    let mut t = T::new();
    let l = t.run("code.list", json!({}));
    let codes = l["codes"].as_array().unwrap().clone();
    assert_eq!(codes.len(), 18);
    for c in codes {
        let p = t.run(
            "code.preview",
            json!({"symbology": c["symbology"], "data": c["example"]}),
        );
        assert_eq!(p["problem"], Value::Null, "{c}");
        assert!(p["d"].as_str().unwrap().starts_with('M'), "{c}");
    }
    let p = t.run("code.preview", json!({"symbology": "ean8", "data": "abc"}));
    assert!(p["problem"].is_string() && p["d"] == "");
}

#[test]
fn req_05_055_056_057_058_code_settings() {
    let mut t = T::new();
    let id = t.code(json!({"symbology": "data_matrix", "data": "A1", "module": 1}));
    let i = t.run("code.info", json!({"id": id}));
    // 10 modułów i strefa 1
    assert_eq!(i["size"], json!([12.0, 12.0]));
    t.run("code.set", json!({"id": id, "quiet": 5}));
    assert_eq!(
        t.run("code.info", json!({"id": id}))["size"],
        json!([20.0, 20.0])
    );
    // inwersja obejmuje cichą strefę
    t.run("code.set", json!({"id": id, "invert": true}));
    assert!((t.width(id) - 20.0).abs() < 1e-3);
    t.run(
        "code.set",
        json!({"id": id, "invert": false, "quiet": null, "compensation": 0.1}),
    );
    assert!((t.width(id) - 9.8).abs() < 1e-3);
    assert!(!t
        .err("code.set", json!({"id": id, "compensation": 0.5}))
        .is_empty());
}

#[test]
fn req_05_055_056_warnings() {
    let mut t = T::new();
    let id = t.code(json!({"symbology": "qr", "data": "A", "x": 10, "y": 10}));
    let codes = |t: &mut T| -> Vec<String> {
        t.run("code.info", json!({"id": id}))["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["code"].as_str().unwrap().to_string())
            .collect()
    };
    assert!(codes(&mut t).is_empty());
    // ramka dookoła nie przeszkadza, linia w cichej strefie tak
    t.run(
        "shape.rect",
        json!({"x": 5, "y": 5, "w": 40, "h": 40, "layer": 0}),
    );
    assert!(codes(&mut t).is_empty());
    t.run(
        "shape.rect",
        json!({"x": 11, "y": 0, "w": 60, "h": 60, "layer": 0}),
    );
    assert_eq!(codes(&mut t), ["quiet_zone"]);
    t.run("edit.undo", json!({}));
    t.run("code.set", json!({"id": id, "module": 0.05}));
    assert_eq!(codes(&mut t), ["small_module"]);
    let l = t.code(json!({"symbology": "qr", "data": "A", "x": 60, "y": 60, "layer": 0}));
    let r = t.run("code.info", json!({"id": l}));
    assert_eq!(r["warnings"][0]["code"], "layer_mode");
}

// ---------- pola ----------

#[test]
fn req_02_015_05_026_031_serial_in_text() {
    let mut t = T::new();
    t.serial(json!({"start": 7, "digits": 3}));
    let id = t.text(json!({"text": "A{nr}"}));
    assert_eq!(t.value(id), "A007");
    // zwykły tekst nie zmienia nawiasów
    let plain = t.text(json!({"text": "{nr}", "variable": false}));
    assert_eq!(t.run("text.info", json!({"id": plain}))["variable"], false);
    // podgląd rekordu
    let r = t.run("data.record", json!({"step": 1}));
    assert_eq!(r["record"], 2);
    assert_eq!(t.value(id), "A008");
    t.run("data.record", json!({"record": 94}));
    assert_eq!(t.value(id), "A100");
    t.run("edit.undo", json!({}));
    assert_eq!(t.value(id), "A008");
    for bad in [
        json!({"record": 0}),
        json!({"step": -5}),
        json!({}),
        json!({"record": 1, "step": 1}),
    ] {
        t.err("data.record", bad);
    }
    // szablon zostaje w edycji tekstu
    let i = t.run("text.info", json!({"id": id}));
    assert_eq!(i["spec"]["runs"][0]["text"], "A{nr}");
    assert_eq!(i["variable"], true);
}

#[test]
fn req_02_015_problems_are_reported() {
    let mut t = T::new();
    let id = t.text(json!({"text": "A{brak}"}));
    assert!(t.state(id)["problem"].as_str().unwrap().contains("brak"));
    // widać szablon, a zadanie się nie zacznie
    assert!(t.width(id) > 1.0);
    let out = t.path("z.gcode");
    let e = t.err("gcode.export", json!({"path": out}));
    assert!(e.contains("brak"), "{e}");
    assert!(!std::path::Path::new(&out).exists());
    t.run(
        "data.field_set",
        json!({"name": "brak", "field": {"kind": "serial"}}),
    );
    assert_eq!(t.state(id)["problem"], Value::Null);
    t.run("gcode.export", json!({"path": out}));
    // usunięcie pola: problem wraca, obiekt zostaje
    t.run("data.field_remove", json!({"name": "brak"}));
    assert!(t.state(id)["problem"].is_string());
    for (n, f) in [
        ("a.b", json!({"kind": "serial"})),
        ("a", json!({"kind": "serial", "step": 0})),
        ("a", json!({"kind": "date", "format": "%Q"})),
    ] {
        t.err("data.field_set", json!({"name": n, "field": f}));
    }
}

#[test]
fn req_05_027_date_is_taken_at_job_start() {
    let mut t = T::new();
    t.run(
        "data.field_set",
        json!({"name": "d", "field": {"kind": "date", "format": "%d.%m.%Y %H:%M", "days": 1}}),
    );
    let id = t.code(json!({"symbology": "qr", "data": "{d}", "variable": true}));
    assert_eq!(t.value(id), "06.03.2026 08:09");
    let old = t.d(id);
    t.w.active_mut().clock = Some("2026-12-31T23:00:00".parse().unwrap());
    let out = t.path("d.gcode");
    t.run("gcode.export", json!({"path": out}));
    let want = t.plain("qr", "01.01.2027 23:00");
    assert_ne!(old, t.d(id));
    assert_eq!(t.d(id), want);
}

#[test]
fn req_05_036_variables_in_codes() {
    let mut t = T::new();
    t.serial(json!({"start": 590123412345i64}));
    let id = t.code(json!({"symbology": "ean13", "data": "{nr}", "variable": true}));
    let want = t.plain("ean13", "590123412345");
    assert_eq!(t.d(id), want);
    assert_eq!(
        t.run("code.info", json!({"id": id}))["text"],
        "5901234123457"
    );
    // treść nie do zakodowania: ramka zamiast kodu i odmowa zadania
    t.serial(json!({"start": 5}));
    assert!(t.state(id)["problem"].is_string());
    assert!(t.run("code.info", json!({"id": id}))["problem"].is_string());
    let out = t.path("k.gcode");
    t.err("gcode.export", json!({"path": out}));
    // wyłączenie pól: nawiasy są zwykłą treścią, której EAN nie ma
    t.err("code.set", json!({"id": id, "variable": false}));
}

// ---------- tabele ----------

#[test]
fn req_05_028_034_csv_sources() {
    let mut t = T::new();
    let people = t.file("ludzie.csv", "Imię;Kod\nALA;1\nBAB;2\nABA;3\n");
    let goods = t.file("towary.csv", "Kod,Cena\nX1,10\nX2,20\n");
    let r = t.run("data.source_add", json!({"path": people}));
    assert_eq!(
        (&r["name"], &r["rows"], &r["columns"]),
        (&json!("ludzie"), &json!(3), &json!(["Imię", "Kod"]))
    );
    t.run("data.source_add", json!({"path": goods, "name": "sklep"}));
    let id = t.text(json!({"text": "{Imię} {sklep.Kod}"}));
    t.run("data.record", json!({"record": 2}));
    assert_eq!(t.value(id), "BAB X2");
    // rekordów jest tyle, ile ma najkrótsze użyte źródło
    assert_eq!(t.run("data.info", json!({}))["total"], 2);
    t.run("data.record", json!({"record": 3}));
    assert_eq!(t.state(id)["ended"], true);
    assert_eq!(t.width(id), 0.0);
    let out = t.path("e.gcode");
    assert!(t
        .err("gcode.export", json!({"path": out}))
        .contains("skończyły"));
    // niejednoznaczna kolumna
    let amb = t.text(json!({"text": "{Kod}"}));
    assert!(t.state(amb)["problem"]
        .as_str()
        .unwrap()
        .contains("sklep.Kod"));
    // ponowne wczytanie po zmianie pliku
    t.file("towary.csv", "Kod,Cena\nX1,10\nX2,20\nX9,90\n");
    t.run("data.source_reload", json!({"name": "sklep"}));
    assert_eq!(t.value(id), "ABA X9");
    let rows = t.run("data.rows", json!({"name": "sklep", "from": 2, "count": 1}));
    assert_eq!(rows["rows"], json!([["X2", "20"]]));
    assert_eq!(rows["total"], 3);
    // dane są w projekcie: plik już niepotrzebny
    let project = t.path("p.bcraft");
    t.run("file.save", json!({"path": project}));
    std::fs::remove_file(&people).unwrap();
    std::fs::remove_file(&goods).unwrap();
    t.run("file.open", json!({"path": project}));
    assert_eq!(t.value(id), "ABA X9");
    t.err("data.source_reload", json!({}));
    t.run("data.source_remove", json!({"name": "ludzie"}));
    assert!(t.state(id)["problem"].is_string());
}

#[test]
fn req_05_033_skip_empty_lines() {
    let mut t = T::new();
    let p = t.file("a.csv", "X;Y;Z\nA;;B\nA;A;B\n");
    t.run("data.source_add", json!({"path": p}));
    let id = t.text(json!({"text": "{X}\n{Y}\n{Z}"}));
    let height = |t: &T| t.w.active().doc.bbox_of(id).unwrap().unwrap().height();
    let three = height(&t);
    t.run("data.bind", json!({"ids": [id], "skip_empty_lines": true}));
    let two = height(&t);
    assert!(two < three - 3.0, "{two} {three}");
    t.run("data.record", json!({"record": 2}));
    assert!((height(&t) - three).abs() < 1e-3);
}

#[test]
fn req_05_035_variable_images() {
    let mut t = T::new();
    let p = t.file(
        "dane/lista.csv",
        "Logo\nloga/a.svg\nloga/b.svg\n\"\"\nloga/brak.svg\nloga/c.txt\n\\\\serwer\\x.svg\n;\n",
    );
    let svg = |w: u32, h: u32| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" \
             viewBox=\"0 0 {w} {h}\"><rect width=\"{w}\" height=\"{h}\" stroke=\"#000\" \
             fill=\"none\"/></svg>"
        )
    };
    t.file("dane/loga/a.svg", &svg(20, 10));
    t.file("dane/loga/b.svg", &svg(5, 50));
    t.file("dane/loga/c.txt", "x");
    t.run("data.source_add", json!({"path": p}));
    let r = t.run(
        "data.image",
        json!({"template": "{Logo}", "x": 100, "y": 50, "w": 40, "h": 40}),
    );
    let id = r["id"].as_u64().unwrap();
    assert_eq!(r["problem"], Value::Null);
    let bbox = |t: &T| {
        let b = t.w.active().doc.bbox_of(id).unwrap().unwrap();
        [b.x0, b.y0, b.x1, b.y1].map(|v| (v * 100.0).round() / 100.0)
    };
    // wpisany w ramkę z zachowaniem proporcji, na środku
    assert_eq!(bbox(&t), [100.0, 60.0, 140.0, 80.0]);
    t.run("data.record", json!({"record": 2}));
    assert_eq!(bbox(&t), [118.0, 50.0, 122.0, 90.0]);
    // brak pliku, zły rodzaj i ścieżka sieciowa: ramka i powód
    for (rec, part) in [(3, "brak.svg"), (4, "c.txt"), (5, "sieciowe")] {
        t.run("data.record", json!({"record": rec}));
        let s = t.state(id);
        assert!(s["problem"].as_str().unwrap().contains(part), "{s}");
        assert_eq!(bbox(&t), [100.0, 50.0, 140.0, 90.0]);
    }
    // grupa bez danych zostaje zwykłą grupą
    t.run("data.record", json!({"record": 1}));
    t.run("data.bind", json!({"ids": [id], "variable": false}));
    t.run("data.record", json!({"record": 2}));
    assert_eq!(bbox(&t), [100.0, 60.0, 140.0, 80.0]);
}

// ---------- scalanie ----------

#[test]
fn req_05_030_merge() {
    let mut t = T::new();
    let p = t.file("k.csv", "Kod\nA1\nA2\nA3\nA4\nA5\n");
    t.run("data.source_add", json!({"path": p}));
    let a =
        t.code(json!({"symbology": "code128", "data": "{Kod}", "variable": true, "x": 5, "y": 5}));
    let b = t.text(json!({"text": "{Kod}", "x": 5, "y": 0}));
    let r = t.run(
        "data.merge",
        json!({"ids": [a, b], "columns": 2, "dx": 50, "dy": 30}),
    );
    let ids: Vec<u64> = serde_json::from_value(r["ids"].clone()).unwrap();
    // pięć rekordów po dwa obiekty
    assert_eq!(ids.len(), 10);
    let vals: Vec<Value> = ids.iter().map(|i| t.value(*i)).collect();
    let want: Vec<Value> = (1..=5)
        .flat_map(|i| [json!(format!("A{i}")), json!(format!("A{i}"))])
        .collect();
    assert_eq!(vals, want);
    // trzeci egzemplarz zaczyna drugi rząd
    let at = |id: u64| t.w.active().doc.find(id).unwrap().transform;
    let (a0, a2, a3) = (at(ids[0]), at(ids[4]), at(ids[6]));
    assert_eq!((a2[4] - a0[4], a2[5] - a0[5]), (0.0, 30.0));
    assert_eq!((a3[4] - a0[4], a3[5] - a0[5]), (50.0, 30.0));
    // arkusz zajmuje pięć rekordów
    let i = t.run("data.info", json!({}));
    assert_eq!(i["records_per_job"], 5);
    t.run("edit.undo", json!({}));
    assert_eq!(
        t.run("data.info", json!({}))["objects"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // numeracja bez końca wypełnia obszar roboczy, ale nie poza nim
    t.serial(json!({}));
    let n = t.text(json!({"text": "{nr}", "x": 0, "y": 0}));
    let r = t.run("data.merge", json!({"ids": [n]}));
    assert!(r["ids"].as_array().unwrap().len() > 100);
    let ws = t.w.active().doc.workspace.clone();
    let all = t.w.active().doc.bbox().unwrap().unwrap();
    assert!(all.x1 <= ws.width + 1e-6 && all.y1 <= ws.height + 1e-6);
    // sąsiednie egzemplarze nie nachodzą na siebie także przy dłuższych numerach
    let ids: Vec<u64> = serde_json::from_value(r["ids"].clone()).unwrap();
    let boxes: Vec<_> = ids
        .iter()
        .map(|i| t.w.active().doc.bbox_of(*i).unwrap().unwrap())
        .collect();
    assert!(boxes.windows(2).all(|w| !w[0].overlaps(w[1])));
    // wzór bez danych
    let r = t.run("shape.rect", json!({"x": 0, "y": 0, "w": 5, "h": 5}));
    t.err("data.merge", json!({"ids": [r["id"]]}));
}

#[test]
fn copies_keep_their_record() {
    let mut t = T::new();
    t.serial(json!({}));
    let id = t.text(json!({"text": "{nr}"}));
    t.run("data.bind", json!({"ids": [id], "offset": 3}));
    t.run("edit.copy", json!({"ids": [id]}));
    let r = t.run("edit.paste", json!({}));
    let copy = r["ids"][0].as_u64().unwrap();
    assert_eq!(t.value(copy), "4");
}

// ---------- przyrost po zadaniu ----------

/// Projekt z numerem w kodzie, połączony z emulatorem GRBL bez opóźnień.
fn on_device() -> (T, u64) {
    let mut t = T::new();
    let store = t.dir.0.join("maszyny");
    t.w.active()
        .machines
        .lock()
        .unwrap()
        .set_store(store)
        .unwrap();
    t.run(
        "machine.profile_save",
        json!({"profile": {"name": "Szybki", "transport": {"kind": "emulator", "variant": "grbl11"}}}),
    );
    t.run("machine.connect", json!({"name": "Szybki"}));
    t.serial(json!({"start": 41, "digits": 4}));
    let id = t.code(json!({"symbology": "data_matrix", "data": "{nr}", "variable": true, "module": 1, "x": 10, "y": 10}));
    let l = t.w.active().doc.find(id).unwrap().layer;
    t.run(
        "layer.set",
        json!({"index": l, "speed": 200, "power_max": 50}),
    );
    t.run(
        "layer.params",
        json!({"index": l, "params": {"interval": 0.5}}),
    );
    (t, id)
}

fn finish(t: &mut T) -> String {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let j = t.run("job.status", json!({}));
        let s = j["status"].as_str().unwrap().to_string();
        if !matches!(s.as_str(), "running" | "paused") || Instant::now() > end {
            return s;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn req_05_032_number_advances_after_a_finished_job() {
    let (mut t, id) = on_device();
    assert_eq!(t.value(id), "0041");
    t.run("job.start", json!({}));
    assert_eq!(finish(&mut t), "done");
    // kolejne polecenie widzi już następny numer, także w konturach
    assert_eq!(t.value(id), "0042");
    t.run("code.set", json!({"id": id, "module": 0.5}));
    let want = t.plain("data_matrix", "0042");
    assert_eq!(t.d(id), want);
    t.run("job.start", json!({}));
    assert_eq!(finish(&mut t), "done");
    assert_eq!(t.value(id), "0043");
    let want = t.plain("data_matrix", "0043");
    assert_eq!(t.d(id), want);
    // przyrost jest krokiem historii
    t.run("edit.undo", json!({}));
    assert_eq!(t.value(id), "0042");
}

#[test]
fn req_05_032_sheet_and_own_step() {
    let (mut t, id) = on_device();
    t.run("data.merge", json!({"ids": [id], "count": 3}));
    t.run("job.start", json!({}));
    assert_eq!(finish(&mut t), "done");
    assert_eq!(t.value(id), "0044");
    t.run("data.settings", json!({"advance": 10}));
    t.run("job.start", json!({}));
    assert_eq!(finish(&mut t), "done");
    assert_eq!(t.value(id), "0054");
    t.run("data.settings", json!({"auto_advance": false}));
    t.run("job.start", json!({}));
    assert_eq!(finish(&mut t), "done");
    assert_eq!(t.value(id), "0054");
}

#[test]
fn req_05_032_stopped_job_keeps_the_number() {
    let (mut t, id) = on_device();
    // długie zadanie, żeby zdążyć je zatrzymać
    t.run("code.set", json!({"id": id, "module": 8}));
    let l = t.w.active().doc.find(id).unwrap().layer;
    t.run("layer.set", json!({"index": l, "speed": 5}));
    t.run(
        "layer.params",
        json!({"index": l, "params": {"interval": 0.05}}),
    );
    t.run("job.start", json!({}));
    t.run("job.stop", json!({}));
    assert_eq!(finish(&mut t), "stopped");
    assert_eq!(t.value(id), "0041");
    // ten sam numer nie może zostać wypalony dwa razy
    for p in [json!({"repeat": 2}), json!({"queue": true})] {
        assert!(t.err("job.start", p).contains("data.settings"));
    }
}

#[test]
fn req_05_032_other_tab_and_plain_job() {
    let (mut t, id) = on_device();
    t.run("job.start", json!({}));
    t.run("doc.new", json!({}));
    assert_eq!(finish(&mut t), "done");
    t.run("doc.switch", json!({"index": 0}));
    assert_eq!(t.value(id), "0042");
    // zadanie samych zwykłych obiektów nie zmienia rekordu
    let r = t.run(
        "shape.rect",
        json!({"x": 50, "y": 50, "w": 5, "h": 5, "layer": 0}),
    );
    t.run("selection.set", json!({"ids": [r["id"]]}));
    t.run("job.start", json!({"selection_only": true}));
    assert_eq!(finish(&mut t), "done");
    assert_eq!(t.value(id), "0042");
}
