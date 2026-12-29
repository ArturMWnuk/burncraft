//! Polecenia M5.1: kamery, kalibracja, wyrównanie i nakładka (ADR 0022).

use base64::Engine;
use bc_camera::frame::Frame;
use serde_json::{json, Value};

use crate::prefs::PrefStore;
use crate::{Registry, SafetyTier, Session, Workbench};

#[path = "../../bc-camera/tests/common/mod.rs"]
pub(crate) mod common;
use common::{marks, Eye, Mark, Pose};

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
        let dir = std::env::temp_dir().join(format!("bc-m51-{name}-{}", std::process::id()));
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

    fn path(&self, name: &str) -> String {
        self.dir.join(name).display().to_string()
    }

    /// Zapisuje klatkę kamery plikowej `name` i w razie potrzeby dodaje tę kamerę.
    fn show(&mut self, name: &str, f: &Frame) {
        let p = self.path(&format!("{name}.png"));
        std::fs::write(&p, f.png().unwrap()).unwrap();
        let known = self.run("camera.list", json!({}));
        if !known["cameras"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == name)
        {
            self.run(
                "camera.save",
                json!({"name": name, "source": {"kind": "file", "path": p}}),
            );
        }
    }
}

fn picture(b64: &Value) -> Frame {
    let b = base64::engine::general_purpose::STANDARD
        .decode(b64.as_str().unwrap())
        .unwrap();
    Frame::decode(&b).unwrap()
}

fn solid(v: u8) -> Frame {
    Frame {
        w: 320,
        h: 240,
        rgb: vec![v; 320 * 240 * 3],
    }
}

/// Kamera nad stołem 400 × 400 mm, y stołu do góry.
fn above(z: f64) -> (Eye, Pose) {
    let eye = Eye {
        size: [1600, 1200],
        f: 1100.0,
        c: [812.0, 590.0],
        fisheye: false,
        k: [-0.12, 0.02],
    };
    let pose = Pose {
        rx: 180.0 - 8.0,
        ry: 5.0,
        rz: 4.0,
        t: [0.0, 0.0, z],
    };
    (eye, pose)
}

/// Zdjęcie arkusza opisanego przez `targets` (rogi znaczników w mm stołu).
fn sheet_photo(eye: &Eye, pose: &Pose, targets: &Value) -> Frame {
    let list = targets["markers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let c: Vec<[f64; 2]> = serde_json::from_value(m["corners"].clone()).unwrap();
            Mark {
                family: "36h11",
                id: m["id"].as_u64().unwrap() as usize,
                at: [c[0][0], -c[0][1]],
                side: c[1][0] - c[0][0],
            }
        })
        .collect();
    let m = marks(list, false);
    eye.shoot(pose, move |p| m([p[0] + 200.0, -(p[1] + 200.0)]))
}

#[test]
fn req_03_045_cameras_are_saved_changed_and_removed() {
    let mut t = T::new("list");
    t.show("góra", &solid(80));
    let e = t.err(
        "camera.save",
        json!({"name": "góra", "source": {"kind": "http", "url": "http://10.0.0.9/a.jpg"}}),
    );
    assert!(e.contains("już istnieje"), "{e}");
    let e = t.err(
        "camera.save",
        json!({"name": "x", "source": {"kind": "mjpeg", "url": "http://a:b@10.0.0.9/"}}),
    );
    assert!(e.contains("auth_env") && !e.contains("a:b"), "{e}");
    assert!(t
        .err("camera.save", json!({"name": "x"}))
        .contains("source"));
    assert!(t
        .err(
            "camera.save",
            json!({"name": "x", "old": "góra", "device": "nie ma"})
        )
        .contains("profilu"));
    t.run(
        "camera.save",
        json!({"name": "bok", "old": "góra", "in_overlay": false}),
    );
    let l = t.run("camera.list", json!({}));
    assert_eq!(l["cameras"][0]["name"], "bok");
    assert_eq!(l["cameras"][0]["in_overlay"], false);
    assert_eq!(l["cameras"][0]["active"], true);
    // ustawienia są na dysku i widzi je następne uruchomienie
    let text = std::fs::read_to_string(t.dir.join("prefs").join("cameras.json")).unwrap();
    assert!(text.contains("\"bok\""));
    t.run("camera.remove", json!({"name": "bok"}));
    assert!(t
        .err("camera.capture", json!({}))
        .contains("nie ma żadnej kamery"));
    // źródła, hasła i położenie kamery zmienia tylko użytkownik: MCP zawsze odrzuca Config
    for id in [
        "camera.save",
        "camera.remove",
        "camera.align",
        "camera.align_auto",
        "camera.calibrate_solve",
    ] {
        assert_eq!(
            t.r.get(id).unwrap().spec.safety_tier,
            SafetyTier::Config,
            "{id}"
        );
    }
}

#[test]
fn req_12_022_capture_raw_and_rectified() {
    let mut t = T::new("capture");
    t.show("k", &solid(120));
    let c = t.run("camera.capture", json!({}));
    assert_eq!(
        (&c["kind"], &c["width"], &c["height"]),
        (&json!("raw"), &json!(320), &json!(240))
    );
    assert_eq!(picture(&c["png"]).rgb[0], 120);
    let c = t.run("camera.capture", json!({"camera": "k", "max_size": 64}));
    assert_eq!((&c["width"], &c["height"]), (&json!(64), &json!(48)));
    assert!(t
        .err("camera.capture", json!({"rectified": true}))
        .contains("wyrównania"));
    assert!(t
        .err("camera.capture", json!({"max_size": 5}))
        .contains("max_size"));
    let p = t.path("zdjęcie.png");
    let r = t.run("camera.capture_save", json!({"path": p}));
    assert_eq!(r["width"], 320);
    assert_eq!(
        Frame::decode(&std::fs::read(&p).unwrap()).unwrap(),
        solid(120)
    );
    let bad = t.path("a.exe");
    assert!(t
        .err("camera.capture_save", json!({"path": bad}))
        .contains(".png"));
    // dwie kamery: trzeba wskazać jedną
    t.show("druga", &solid(10));
    assert!(t.err("camera.capture", json!({})).contains("k, druga"));
    let c = t.run("camera.capture", json!({"camera": "druga"}));
    assert_eq!(picture(&c["png"]).rgb[0], 10);
}

#[test]
fn req_12_016_auto_alignment_and_overlay_end_to_end() {
    let mut t = T::new("auto");
    let sheet = t.run("camera.pattern_bed", json!({}));
    let targets = &sheet["targets"];
    assert_eq!(targets["marks"].as_array().unwrap().len(), 9);
    // narysowane znaczniki leżą tam, gdzie zapamiętane
    for (i, m) in targets["markers"].as_array().unwrap().iter().enumerate() {
        let id = sheet["ids"][9 + i].as_u64().unwrap();
        let b = crate::edit::bbox_of(&t.w.active().doc, id).unwrap();
        let c: Vec<[f64; 2]> = serde_json::from_value(m["corners"].clone()).unwrap();
        for (a, b) in [
            (b.x0, c[3][0]),
            (b.y0, c[3][1]),
            (b.x1, c[1][0]),
            (b.y1, c[1][1]),
        ] {
            assert!((a - b).abs() < 1e-6, "{i}: {a} {b}");
        }
    }
    let (eye, pose) = above(420.0);
    t.show("k", &sheet_photo(&eye, &pose, targets));
    for from in [json!({}), json!({"from": "document"})] {
        let a = t.run("camera.align_auto", from);
        assert_eq!(a["markers"], json!([0, 1, 2, 3, 4]));
        assert_eq!(a["warnings"][0], "no_lens");
        let e = a["alignment"]["max"].as_f64().unwrap();
        // obiektyw bez kalibracji zniekształca obraz o kilka mm i program to mówi
        assert!(e > 0.2 && e < 8.0, "{e}");
        assert_eq!(a["alignment"]["method"], "markers");
    }
    // prawdziwy obiektyw w ustawieniach: błąd spada
    let lens = json!({"model": "standard", "size": [1600, 1200], "f": [1100.0, 1100.0],
        "c": [812.0, 590.0], "k": [-0.12, 0.02, 0.0, 0.0]});
    bc_camera::rig::lock(&t.w.active().cameras)
        .camera_mut("k")
        .unwrap()
        .lens = Some(serde_json::from_value(lens).unwrap());
    let a = t.run("camera.align_auto", json!({}));
    assert_eq!(a["warnings"], json!([]));
    assert!(a["alignment"]["max"].as_f64().unwrap() < 0.4, "{a}");
    // nakładka: brzeg każdego znacznika jest tam, gdzie w projekcie
    let o = t.run("camera.overlay_update", json!({}));
    assert_eq!(
        (&o["present"], &o["cameras"]),
        (&json!(true), &json!(["k"]))
    );
    assert_eq!(o["bbox"], json!([0.0, 0.0, 400.0, 400.0]));
    let p = t.path("tło.png");
    let s = t.run("camera.overlay_save", json!({"path": p}));
    assert_eq!((&s["width"], &s["height"]), (&json!(2048), &json!(2048)));
    let f = Frame::decode(&std::fs::read(&p).unwrap()).unwrap();
    let at = |f: &Frame, x: f64, y: f64| f.sample(x * 5.12, (400.0 - y) * 5.12).unwrap()[0];
    for m in targets["markers"].as_array().unwrap() {
        let c: Vec<[f64; 2]> = serde_json::from_value(m["corners"].clone()).unwrap();
        // ramka znacznika ma 3 mm: 1 mm do środka ciemno, 1 mm na zewnątrz jasno
        assert!(at(&f, c[3][0] + 1.0, c[3][1] + 12.0) < 80.0, "{m}");
        assert!(at(&f, c[3][0] - 1.0, c[3][1] + 12.0) > 160.0, "{m}");
        assert!(at(&f, c[1][0] - 12.0, c[1][1] - 1.0) < 80.0, "{m}");
        assert!(at(&f, c[1][0] - 12.0, c[1][1] + 1.0) > 160.0, "{m}");
    }
    // REQ-12-021: rozmycie łagodzi brzeg, a zero przywraca ostry obraz
    let c: Vec<[f64; 2]> =
        serde_json::from_value(targets["markers"][0]["corners"].clone()).unwrap();
    let edge = |t: &mut T| {
        let p = t.path("b.png");
        t.run("camera.overlay_save", json!({"path": p}));
        let f = Frame::decode(&std::fs::read(&p).unwrap()).unwrap();
        at(&f, c[3][0] - 1.0, c[3][1] + 12.0)
    };
    let sharp = edge(&mut t);
    t.run("camera.overlay_set", json!({"blur": 3.0}));
    assert!(edge(&mut t) < sharp - 20.0);
    let o = t.run(
        "camera.overlay_set",
        json!({"blur": 0, "opacity": 0.4, "visible": false}),
    );
    assert_eq!((&o["opacity"], &o["visible"]), (&json!(0.4), &json!(false)));
    assert_eq!(edge(&mut t), sharp);
    assert!(t
        .err("camera.overlay_set", json!({"opacity": 2}))
        .contains("opacity"));
    // REQ-15-075: zdjęcie w mm
    let r = t.run(
        "camera.capture",
        json!({"rectified": true, "max_size": 800}),
    );
    assert_eq!(
        (&r["kind"], &r["width"], &r["px_per_mm"]),
        (&json!("bed"), &json!(800), &json!(2.0))
    );
    t.run("camera.overlay_clear", json!({}));
    assert!(t
        .err("camera.overlay_save", json!({"path": p}))
        .contains("overlay_update"));
    // obraz stołu i kamery nie są częścią projektu
    let doc = serde_json::to_string(&t.w.active().doc).unwrap();
    assert!(!doc.contains("camera"));
}

#[test]
fn req_12_015_alignment_from_clicks() {
    let mut t = T::new("clicks");
    t.show("k", &solid(120));
    let click = |x: f64, y: f64| json!({"px": [x * 0.7 + 20.0, 230.0 - y * 0.7], "mm": [x, y]});
    let pts = [
        click(15.0, 15.0),
        click(385.0, 15.0),
        click(385.0, 285.0),
        click(15.0, 285.0),
        click(200.0, 150.0),
    ];
    let a = t.run("camera.align", json!({"size": [320, 240], "points": pts}));
    assert!(a["alignment"]["max"].as_f64().unwrap() < 0.01, "{a}");
    assert_eq!(a["warnings"], json!(["no_lens"]));
    let a = t.run(
        "camera.align",
        json!({"size": [320, 240], "points": pts[..4]}),
    );
    assert_eq!(a["alignment"]["max"], Value::Null);
    assert_eq!(a["warnings"], json!(["no_lens", "few_points"]));
    let wrong = [&pts[..4], &[json!({"px": [160, 100], "mm": [230, 150]})]].concat();
    let a = t.run("camera.align", json!({"size": [320, 240], "points": wrong}));
    assert!(a["warnings"]
        .as_array()
        .unwrap()
        .contains(&json!("large_error")));
    assert!(t
        .err(
            "camera.align",
            json!({"size": [320, 240], "points": pts[..3]})
        )
        .contains("4 punktów"));
    assert!(t
        .err("camera.overlay_update", json!({"height": 10}))
        .contains("kalibracji obiektywu"));
    t.run("camera.align_clear", json!({}));
    assert!(t
        .err("camera.overlay_update", json!({}))
        .contains("wyrównana"));
    // zdjęcie bez znaczników
    t.run("camera.pattern_bed", json!({}));
    assert!(t
        .err("camera.align_auto", json!({}))
        .contains("rozpoznano 0 z 5"));
}

#[test]
fn req_12_014_lens_calibration_by_command() {
    let mut t = T::new("lens");
    let eye = Eye::standard();
    let board = json!({"kind": "chessboard", "cols": 9, "rows": 6, "step": 20});
    // zdjęcia tego, co rysuje polecenie, a nie wzorca z testów
    let drawn = t.run("camera.pattern", board.clone());
    assert_eq!(drawn["size"], json!([180.0, 120.0]));
    let id = drawn["ids"][0].as_u64().unwrap();
    let path = crate::edit::world_path(&t.w.active().doc, id).unwrap();
    let on: Vec<bool> = (0..54)
        .map(|i| {
            use bc_geom::Shape;
            let (x, y) = (
                f64::from(i % 9) * 20.0 + 10.0,
                f64::from(i / 9) * 20.0 + 10.0,
            );
            path.winding(bc_geom::Point::new(x, y)) != 0
        })
        .collect();
    assert_eq!(on.iter().filter(|v| **v).count(), 27);
    let ink = move |p: [f64; 2]| {
        let (x, y) = ((p[0] + 90.0) / 20.0, (60.0 - p[1]) / 20.0);
        let inside = (0.0..9.0).contains(&x) && (0.0..6.0).contains(&y);
        let dark = inside && on[y as usize * 9 + x as usize];
        [if dark { 40.0 } else { 200.0 }; 3]
    };
    for (i, pose) in common::poses(250.0, 60.0)[..5].iter().enumerate() {
        t.show("k", &eye.shoot(pose, &ink));
        let v = t.run("camera.calibrate_add", board.clone());
        assert_eq!(v["views"], i + 1);
        assert_eq!(v["points"].as_array().unwrap().len(), 40);
        if i == 1 {
            assert!(t
                .err("camera.calibrate_solve", json!({}))
                .contains("co najmniej 3"));
        }
    }
    t.show("k", &solid(100));
    assert!(t
        .err("camera.calibrate_add", json!({"kind": "dots"}))
        .contains("znaleziono 0"));
    let r = t.run("camera.calibrate_solve", json!({}));
    assert_eq!(r["model"], "standard");
    assert!(r["quality"]["rms"].as_f64().unwrap() < 0.3, "{r}");
    assert!(
        ["good", "fair"].contains(&r["quality"]["grade"].as_str().unwrap()),
        "{r}"
    );
    let l = t.run("camera.list", json!({}));
    let f = l["cameras"][0]["lens"]["f"][0].as_f64().unwrap();
    assert!((f / eye.f - 1.0).abs() < 0.02, "{f}");
    assert_eq!(l["cameras"][0]["views"], 0);
    // sama kalibracja wystarcza do obrazu bez zniekształceń
    t.show("k", &eye.shoot(&common::poses(250.0, 0.0)[0], &ink));
    let c = t.run("camera.capture", json!({"rectified": true}));
    assert_eq!(c["kind"], "undistorted");
    t.run("camera.calibrate_clear", json!({"lens": true}));
    assert!(t
        .err("camera.capture", json!({"rectified": true}))
        .contains("kalibracji"));
}

#[test]
fn req_12_013_patterns_are_drawn_in_the_document() {
    let mut t = T::new("patterns");
    let n = |t: &T| t.w.active().doc.objects.len();
    let d = t.run(
        "camera.pattern",
        json!({"kind": "dots", "cols": 4, "rows": 3, "step": 10, "x": 5, "y": 7}),
    );
    let b = crate::edit::bbox_of(&t.w.active().doc, d["ids"][0].as_u64().unwrap()).unwrap();
    // pierwszy środek pół odstępu od rogu, promień ćwierć odstępu
    for (a, w) in [(b.x0, 7.5), (b.y0, 9.5), (b.x1, 42.5), (b.y1, 34.5)] {
        assert!((a - w).abs() < 0.01, "{b:?}");
    }
    let d = t.run(
        "camera.pattern",
        json!({"kind": "apriltag", "cols": 3, "rows": 2, "step": 40}),
    );
    assert_eq!(d["ids"].as_array().unwrap().len(), 6);
    // numer 0 w lewym górnym rogu
    let b = crate::edit::bbox_of(&t.w.active().doc, d["ids"][0].as_u64().unwrap()).unwrap();
    assert!(
        (b.x0 - 4.0).abs() < 1e-6 && (b.y1 - 76.0).abs() < 1e-6,
        "{b:?}"
    );
    assert_eq!(n(&t), 7);
    t.run("edit.undo", json!({}));
    assert_eq!(n(&t), 1);
    assert!(t
        .err("camera.pattern", json!({"kind": "dots", "cols": 1}))
        .contains("cols"));
    assert!(t
        .err("camera.pattern_bed", json!({"marker": 100}))
        .contains("arkusz potrzebuje"));
    assert_eq!(n(&t), 1);
}

#[test]
fn req_12_011_overlay_joins_two_cameras() {
    let mut t = T::new("two");
    t.show("lewa", &solid(60));
    t.show("prawa", &solid(180));
    // każda kamera widzi 220 mm szerokości, wspólny pas ma 40 mm
    for (name, x0) in [("lewa", 0.0), ("prawa", 180.0)] {
        let p = |x: f64, y: f64| json!({"px": [x / 220.0 * 320.0, 240.0 - y / 300.0 * 240.0], "mm": [x0 + x, y]});
        let pts = [p(0.0, 0.0), p(220.0, 0.0), p(220.0, 300.0), p(0.0, 300.0)];
        t.run(
            "camera.align",
            json!({"camera": name, "size": [320, 240], "points": pts}),
        );
    }
    let o = t.run("camera.overlay_update", json!({}));
    assert_eq!(o["cameras"], json!(["lewa", "prawa"]));
    let p = t.path("razem.png");
    t.run("camera.overlay_save", json!({"path": p}));
    let f = Frame::decode(&std::fs::read(&p).unwrap()).unwrap();
    let at = |x: f64| f.sample(x * 5.12, 768.0).unwrap()[0];
    assert!((at(50.0) - 60.0).abs() < 2.0 && (at(350.0) - 180.0).abs() < 2.0);
    assert!((at(200.0) - 120.0).abs() < 8.0, "{}", at(200.0));
    // przejście jest płynne
    let steps: Vec<f32> = (0..=20).map(|i| at(180.0 + 2.0 * f64::from(i))).collect();
    assert!(
        steps
            .windows(2)
            .all(|w| (0.0..25.0).contains(&(w[1] - w[0]))),
        "{steps:?}"
    );
    t.run(
        "camera.save",
        json!({"name": "prawa", "old": "prawa", "in_overlay": false}),
    );
    assert_eq!(
        t.run("camera.overlay_update", json!({}))["cameras"],
        json!(["lewa"])
    );
}

#[test]
fn req_12_018_controls_and_presets() {
    let mut t = T::new("controls");
    t.show("plik", &solid(1));
    assert!(t
        .err(
            "camera.control_set",
            json!({"name": "exposure", "value": 1})
        )
        .contains("panelu"));
    let src = t.path("fake.png");
    std::fs::write(&src, solid(100).png().unwrap()).unwrap();
    std::env::set_var("BURNCRAFT_FAKE_CAMERA", &src);
    let d = t.run("camera.devices", json!({}));
    let id = d["devices"][0]["id"].clone();
    t.run(
        "camera.save",
        json!({"name": "usb", "source": {"kind": "usb", "device": id}}),
    );
    let c = t.run("camera.controls", json!({"camera": "usb"}));
    assert_eq!(c["controls"][0]["name"], "exposure");
    assert_eq!(c["sizes"][0], json!([1920, 1080]));
    let level = |t: &mut T| {
        let c = t.run("camera.capture", json!({"camera": "usb"}));
        picture(&c["png"]).rgb[1]
    };
    let set = |v: Value| {
        let mut p = json!({"camera": "usb", "name": "exposure"});
        p.as_object_mut()
            .unwrap()
            .extend(v.as_object().unwrap().clone());
        p
    };
    let c = t.run("camera.control_set", set(json!({"value": -1})));
    assert_eq!(
        (&c["controls"][0]["value"], &c["controls"][0]["auto"]),
        (&json!(-1), &json!(false))
    );
    assert_eq!(level(&mut t), 50);
    // REQ-12-019: preset pamięta stan wszystkich regulacji
    let dark = json!({"camera": "usb", "preset": "ciemno"});
    t.run("camera.preset_save", dark.clone());
    t.run("camera.control_set", set(json!({"auto": true})));
    assert_eq!(level(&mut t), 100);
    t.run("camera.preset_apply", dark.clone());
    assert_eq!(level(&mut t), 50);
    assert!(t
        .err("camera.control_set", set(json!({"value": 50})))
        .contains("-8–2"));
    assert_eq!(level(&mut t), 50);
    let r = t.run("camera.preset_remove", dark.clone());
    assert_eq!(r["presets"], json!([]));
    assert!(t.err("camera.preset_apply", dark).contains("presetu"));
}
