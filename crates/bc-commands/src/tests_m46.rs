//! Polecenia M4.6: mapa głębi, usuwanie tła, PDF, biblioteka grafik, wspólna biblioteka
//! materiałów (ADR 0021).

use base64::Engine;
use bc_doc::{ImageMode, Kind};
use serde_json::{json, Value};

use crate::prefs::PrefStore;
use crate::{Registry, Session, Workbench};

struct T {
    r: Registry,
    w: Workbench,
    dir: std::path::PathBuf,
}

impl Drop for T {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl T {
    fn new(name: &str) -> T {
        let dir = std::env::temp_dir().join(format!("bc-m46-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut w = Workbench::new(Session::default());
        w.prefs = Some(PrefStore::new(dir.join("prefs")));
        T {
            r: Registry::builtin(),
            w,
            dir,
        }
    }

    fn run(&mut self, id: &str, p: Value) -> Value {
        self.w
            .execute(&self.r, id, p.clone())
            .unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    fn err(&mut self, id: &str, p: Value) -> String {
        self.w.execute(&self.r, id, p).unwrap_err().to_string()
    }

    fn file(&self, name: &str, data: &[u8]) -> String {
        let f = self.dir.join(name);
        std::fs::write(&f, data).unwrap();
        f.display().to_string()
    }

    fn count(&self) -> usize {
        self.w.active().doc.objects.len()
    }
}

fn image(b64: &Value) -> bc_image::Samples8 {
    let b = base64::engine::general_purpose::STANDARD
        .decode(b64.as_str().unwrap())
        .unwrap();
    bc_image::samples(&b).unwrap()
}

/// Rampa 16-bitowa 64 × 32: czarna z lewej.
fn ramp16() -> Vec<u8> {
    let px: Vec<u16> = (0..64 * 32).map(|i| (i % 64 * 1040) as u16).collect();
    bc_image::png_gray16(&px, 64, 32).unwrap()
}

#[test]
fn req_02_022_depth_map_object() {
    let mut t = T::new("depth");
    let f = t.file("relief.png", &ramp16());
    let r = t.run(
        "depth.add",
        json!({"path": f, "x": 10, "y": 20, "width": 40, "relief": 2.5}),
    );
    assert_eq!((&r["mode"], &r["bits"]), (&json!("depth16"), &json!(16)));
    assert_eq!(r["size"], json!([40.0, 20.0]));
    let id = r["id"].as_u64().unwrap();
    // ciemne z lewej = głęboko: zbocze schodzi w lewo i jest oświetlone inaczej niż płaskie
    let p = t.run(
        "depth.preview",
        json!({"id": id, "max_size": 128, "exaggerate": 5}),
    );
    let d: Vec<f64> = serde_json::from_value(p["depth"].clone()).unwrap();
    assert!((d[0] - 2.5).abs() < 0.05 && d[1] < 0.05, "{d:?}");
    let i = image(&p["png"]);
    assert_eq!((i.w, i.h), (128, 64));
    let flat = 40.0 + 215.0 * std::f64::consts::FRAC_1_SQRT_2;
    assert!((f64::from(i.px[128 * 32 + 64]) - flat).abs() > 5.0);
    // jeden krok historii
    t.run("edit.undo", json!({}));
    assert_eq!(t.count(), 0);
    // 8 bitów: tryb depth i uwaga o stopniach; odwrócenie
    let g: Vec<u8> = (0..100).map(|i| i as u8).collect();
    let f = t.file("g.png", &bc_image::png_raw(&g, 10, 10, 1).unwrap());
    let r = t.run("depth.add", json!({"path": f, "invert": true}));
    assert_eq!(r["mode"], "depth");
    assert_eq!(r["warnings"].as_array().unwrap().len(), 1);
    let e = t.err("depth.add", json!({"path": f, "mode": "jarvis"}));
    assert!(e.contains("depth16"), "{e}");
}

#[test]
fn req_06_013_slice_settings_by_command() {
    let mut t = T::new("slice");
    let f = t.file("relief.png", &ramp16());
    let r = t.run(
        "depth.add",
        json!({"path": f, "mode": "slice", "slices": 4, "width": 20}),
    );
    let id = r["id"].as_u64().unwrap();
    t.run("image.set", json!({"ids": [id], "settings": {"depth": {"slices": 6, "rotate": 90, "relief": 3, "follow_focus": true}}}));
    let Kind::Image { settings, .. } = &t.w.active().doc.find(id).unwrap().kind else {
        panic!()
    };
    assert_eq!(settings.mode, ImageMode::Slice);
    assert_eq!((settings.depth.slices, settings.depth.rotate), (6, 90.0));
    let e = t.err(
        "image.set",
        json!({"ids": [id], "settings": {"depth": {"slices": 0}}}),
    );
    assert!(e.contains("1"), "{e}");
}

/// Kolorowe koło na szarym tle z łagodnym gradientem.
fn scene() -> Vec<u8> {
    let (w, h) = (320i32, 240i32);
    let mut px = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let r = f64::from((x - 160).pow(2) + (y - 120).pow(2)).sqrt();
            if r < 70.0 {
                px.extend([200, 60, 30]);
            } else {
                let v = (190 + y / 8) as u8;
                px.extend([v, v, v]);
            }
        }
    }
    bc_image::png_raw(&px, w as u32, h as u32, 3).unwrap()
}

#[test]
fn req_06_031_background_removed_offline() {
    let mut t = T::new("bg");
    let f = t.file("scena.png", &scene());
    let id = t.run(
        "image.place",
        json!({"path": f, "x": 5, "y": 6, "width": 64}),
    )["id"]
        .as_u64()
        .unwrap();
    let before = t.run("image.info", json!({"id": id}));
    let r = t.run("image.remove_background", json!({"threshold": 128}));
    let kept = r["kept"].as_f64().unwrap();
    let want = std::f64::consts::PI * 70.0 * 70.0 / (320.0 * 240.0);
    assert!((kept - want).abs() < 0.03, "{kept} {want}");
    let after = t.run("image.info", json!({"id": id}));
    assert_eq!(after["size"], before["size"]);
    assert_eq!(after["pixels"], before["pixels"]);
    // tło nie jest wypalane, przedmiot tak
    let burned = |t: &mut T| {
        let p = t.run(
            "image.preview",
            json!({"id": id, "zoom": 0, "settings": {"mode": "grayscale"}}),
        );
        p["burned"].as_f64().unwrap()
    };
    let clean = burned(&mut t);
    t.run("edit.undo", json!({}));
    assert!(burned(&mut t) > clean + 0.1);
    // sam szum bez przedmiotu i zły model: czytelny błąd, obraz bez zmian
    let bad = t.file("model.onnx", b"to nie jest model");
    assert!(!t
        .err("image.background_model", json!({"path": bad}))
        .is_empty());
    assert_eq!(
        t.run("image.background_model", json!({}))["path"],
        Value::Null
    );
}

#[test]
fn req_06_031_own_model_from_settings() {
    let mut t = T::new("bgown");
    let own = t.file(
        "wlasny.onnx",
        include_bytes!("../../bc-segment/data/u2netp.onnx"),
    );
    let r = t.run("image.background_model", json!({"path": own}));
    assert_eq!(r["path"], json!(own));
    let f = t.file("scena.png", &scene());
    t.run("image.place", json!({"path": f}));
    let r = t.run("image.remove_background", json!({}));
    assert_eq!(r["model"], json!(own));
    // ustawienie wraca do modelu z programu
    t.run("image.background_model", json!({"path": null}));
    assert_eq!(
        t.run("image.background_model", json!({}))["path"],
        Value::Null
    );
}

#[test]
fn req_02_078_pdf_export_and_import_by_command() {
    let mut t = T::new("pdf");
    t.run("shape.rect", json!({"x": 10, "y": 20, "w": 30, "h": 15}));
    let f = t.dir.join("rysunek.pdf").display().to_string();
    let r = t.run("file.export", json!({"path": f}));
    assert_eq!(r["format"], "pdf");
    t.run("document.new", json!({}));
    let r = t.run("file.import", json!({"path": f, "group": false}));
    let id = r["ids"][0].as_u64().unwrap();
    let b = t.w.active().doc.bbox_of(id).unwrap().unwrap();
    assert!(
        (b.x0 - 10.0).abs() < 1e-3 && (b.y1 - 35.0).abs() < 1e-3,
        "{b:?}"
    );
    assert_eq!(t.run("file.pdf_pages", json!({"path": f}))["pages"], 1);
    let e = t.err("file.import", json!({"path": f, "page": 2}));
    assert!(e.contains("strony 2"), "{e}");
}

#[test]
fn req_03_044_graphics_library_round_trip() {
    let mut t = T::new("lib");
    let a = t.run(
        "shape.rect",
        json!({"x": 0, "y": 0, "w": 20, "h": 10, "layer": 0}),
    )["id"]
        .clone();
    let b = t.run(
        "shape.ellipse",
        json!({"cx": 40, "cy": 5, "rx": 5, "ry": 5, "layer": 1}),
    )["id"]
        .clone();
    t.run("layer.set", json!({"index": 1, "speed": 77}));
    let s = t.run(
        "library.save",
        json!({"name": "Żółw", "category": "Zwierzęta/Wodne", "ids": [a, b]}),
    );
    assert!(s["path"].as_str().unwrap().ends_with("ółw.bcraft"));
    let e = t.err(
        "library.save",
        json!({"name": "Żółw", "category": "Zwierzęta/Wodne", "ids": [a]}),
    );
    assert!(e.contains("już"), "{e}");
    let svg = t.file("kot.svg", br#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="5mm" viewBox="0 0 10 5"><path d="M0 0H10V5Z"/></svg>"#);
    let r = t.run(
        "library.add",
        json!({"paths": [svg, svg], "category": "Zwierzęta"}),
    );
    assert!(r["paths"][1].as_str().unwrap().ends_with("kot (2).svg"));
    let l = t.run("library.list", json!({}));
    assert_eq!(
        (&l["total"], l["categories"].as_array().unwrap().len()),
        (&json!(3), 2)
    );
    let n = |v: &Value| v["items"].as_array().unwrap().len();
    // wyszukiwanie bez polskich znaków, kategoria z podkategoriami
    assert_eq!(n(&t.run("library.list", json!({"query": "zolw"}))), 1);
    assert_eq!(
        n(&t.run("library.list", json!({"category": "Zwierzęta"}))),
        3
    );
    assert_eq!(
        n(&t.run("library.list", json!({"category": "Zwierzęta/Wodne"}))),
        1
    );
    let i = t.run("library.thumb", json!({"path": s["path"], "max_size": 64}));
    assert_eq!(i["size"], json!([45.0, 10.0]));
    // grafika wypełnia miniaturę, a nie leży w rogu obszaru roboczego
    let m = image(&i["png"]);
    let (w, c) = (m.w as usize, usize::from(m.channels));
    let dark =
        |x: usize| (0..m.h as usize).any(|y| m.px[(y * w + x) * c..][..c].iter().any(|v| *v < 200));
    assert_eq!((m.w, m.h < 24), (64, true));
    assert!((0..5).any(dark) && (59..64).any(dark));

    // wstawienie do nowego dokumentu: środek, szerokość, ustawienia warstwy
    t.run("document.new", json!({}));
    let r = t.run(
        "library.insert",
        json!({"path": s["path"], "x": 100, "y": 50, "width": 90}),
    );
    let id = r["ids"][0].as_u64().unwrap();
    assert_eq!(t.count(), 1);
    let d = &t.w.active().doc;
    let b = d.bbox_of(id).unwrap().unwrap();
    assert!((b.width() - 90.0).abs() < 1e-6 && (b.center().x - 100.0).abs() < 1e-6);
    assert_eq!(d.find(id).unwrap().name.as_deref(), Some("Żółw"));
    t.run("edit.undo", json!({}));
    assert_eq!(t.count(), 0);
    let r = t.run(
        "library.insert",
        json!({"path": r["ids"].is_array().then(|| svg.clone()).unwrap()}),
    );
    assert_eq!(r["ids"].as_array().unwrap().len(), 1);

    // zmiana nazwy i usunięcie do folderu graphics-deleted
    let m = t.run(
        "library.move",
        json!({"path": s["path"], "name": "Rekin", "category": ""}),
    );
    let gone = t.run("library.remove", json!({"path": m["path"]}));
    assert!(gone["path"].as_str().unwrap().contains("graphics-deleted"));
    assert!(std::path::Path::new(gone["path"].as_str().unwrap()).exists());
    assert_eq!(t.run("library.list", json!({}))["total"], 2);
}

#[test]
fn req_03_044_user_folders_and_unsafe_names() {
    let mut t = T::new("libdir");
    let user = t.dir.join("moje");
    std::fs::create_dir_all(user.join("logo")).unwrap();
    std::fs::write(
        user.join("logo/a.svg"),
        b"<svg xmlns='http://www.w3.org/2000/svg'/>",
    )
    .unwrap();
    std::fs::write(user.join("notatki.txt"), b"x").unwrap();
    let dir = user.display().to_string();
    t.run("library.folders", json!({"add": dir}));
    let l = t.run("library.list", json!({}));
    assert_eq!(l["total"], 1);
    assert_eq!(l["items"][0]["category"], "logo");
    // plików użytkownika polecenia nie usuwają ani nie przenoszą
    let f = l["items"][0]["path"].clone();
    for (id, p) in [
        ("library.remove", json!({"path": f})),
        ("library.move", json!({"path": f, "name": "b"})),
    ] {
        assert!(t.err(id, p).contains("własnego folderu"));
    }
    t.run("library.folders", json!({"remove": dir}));
    assert_eq!(t.run("library.list", json!({}))["total"], 0);
    assert!(user.join("logo/a.svg").exists());

    let id = t.run("shape.rect", json!({"x": 0, "y": 0, "w": 1, "h": 1}))["id"].clone();
    for (name, cat) in [
        ("../x", ""),
        ("x", "../../y"),
        ("a:b", ""),
        ("CON", ""),
        ("com1", ""),
        ("", ""),
        ("x.", ""),
        ("x", "a//b"),
    ] {
        t.err(
            "library.save",
            json!({"name": name, "category": cat, "ids": [id]}),
        );
    }
    assert!(!t.dir.join("prefs/graphics").exists());
}

#[test]
fn req_07_093_shared_materials_by_command() {
    let mut t = T::new("share");
    let share = t.dir.join("wspolne");
    std::fs::create_dir_all(&share).unwrap();
    assert!(t.err("material.sync", json!({})).contains("nie ustawiono"));
    let r = t.run(
        "material.remote_set",
        json!({"remote": {"kind": "folder", "location": share.display().to_string()}}),
    );
    assert_eq!(r["remote"]["kind"], "folder");
    t.run("material.save", json!({"entry": {"material": "Akryl", "operation": "Cięcie", "settings": {"mode": "line", "speed": 9}}}));
    let r = t.run("material.sync", json!({"dry_run": true}));
    assert_eq!(r["sent"]["added"], 1);
    assert!(std::fs::read_dir(&share).unwrap().next().is_none());
    t.run("material.sync", json!({}));
    // drugi komputer
    let other = PrefStore::new(t.dir.join("prefs2"));
    let mine = t.w.prefs.replace(other);
    t.run(
        "material.remote_set",
        json!({"remote": {"kind": "folder", "location": share.display().to_string()}}),
    );
    assert_eq!(t.run("material.sync", json!({}))["received"]["added"], 1);
    assert_eq!(t.run("material.list", json!({}))["total"], 1);
    t.w.prefs = mine;
    assert!(t.run("material.remote", json!({}))["last_sync_ms"].is_u64());
    t.run("material.remote_set", json!({"remote": null}));
    assert_eq!(t.run("material.list", json!({}))["total"], 1);
}

#[test]
fn req_07_093_long_commands_wait_for_the_job() {
    let mut t = T::new("busy");
    t.run("shape.rect", json!({"x": 0, "y": 0, "w": 100, "h": 100}));
    let store = t.dir.join("maszyny");
    t.w.active()
        .machines
        .lock()
        .unwrap()
        .set_store(store)
        .unwrap();
    // czas rzeczywisty: zadanie trwa, aż test je zatrzyma
    t.run("machine.profile_save", json!({"profile": {"name": "Wolny", "transport": {"kind": "emulator", "variant": "grbl11", "speed": 1.0}}}));
    t.run("machine.connect", json!({"name": "Wolny"}));
    t.run("job.start", json!({}));
    for id in ["material.sync", "image.remove_background"] {
        let e = t.err(id, json!({}));
        assert!(e.contains("trwa zadanie"), "{id}: {e}");
    }
    t.run("job.stop", json!({}));
}
