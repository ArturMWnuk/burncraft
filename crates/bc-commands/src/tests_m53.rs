//! Obrotnica i tryby specjalne w poleceniach (M5.3, ADR 0024) na emulatorach GRBL i K40.

use std::f64::consts::PI;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::prefs::PrefStore;
use crate::{Registry, SafetyTier, Session, Workbench};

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
        let dir = std::env::temp_dir().join(format!("bc-m53-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut w = Workbench::new(Session::default());
        w.prefs = Some(PrefStore::new(dir.join("prefs")));
        w.active()
            .machines
            .lock()
            .unwrap()
            .set_store(dir.join("devices"))
            .unwrap();
        T {
            r: Registry::builtin(),
            w,
            dir,
        }
    }

    /// Prostokąt 60 × 40 mm w (100, 80) i emulator GRBL.
    fn with(name: &str, transport: Value) -> T {
        let mut t = T::new(name);
        t.run(
            "shape.rect",
            json!({"x": 100, "y": 80, "w": 60, "h": 40, "layer": 0}),
        );
        t.connect("Emu", transport);
        t
    }

    fn connect(&mut self, name: &str, transport: Value) {
        self.run(
            "machine.profile_save",
            json!({"profile": {"name": name, "transport": transport,
                   "pointer_offset": [4, -2], "pointer_on": "M8", "pointer_off": "M9"}}),
        );
        self.run("machine.connect", json!({"name": name}));
    }

    fn run(&mut self, id: &str, p: Value) -> Value {
        self.w
            .execute(&self.r, id, p.clone())
            .unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    fn err(&mut self, id: &str, p: Value) -> String {
        self.w.execute(&self.r, id, p).unwrap_err().to_string()
    }

    /// Stan po zakończeniu ruchu: sterownik pyta maszynę co 200 ms, więc odczyt musi się
    /// powtórzyć po dwóch takich okresach.
    fn rest(&mut self) -> Value {
        let end = Instant::now() + Duration::from_secs(20);
        let mut last = Value::Null;
        loop {
            std::thread::sleep(Duration::from_millis(450));
            let s = self.run("machine.status", json!({}));
            if s["state"]["state"] == "idle" && s["job"]["status"] != "running" && s == last {
                return s;
            }
            assert!(Instant::now() < end, "{s}");
            last = s;
        }
    }

    fn head(&mut self) -> [f64; 2] {
        let s = self.rest();
        serde_json::from_value(s["head"].clone()).unwrap_or_else(|_| panic!("{s}"))
    }
}

fn plain() -> Value {
    json!({"kind": "emulator", "variant": "grbl11"})
}

fn four() -> Value {
    json!({"kind": "emulator", "variant": "grblhal", "axis_a": true})
}

fn close(a: [f64; 2], b: [f64; 2], tol: f64) {
    assert!(
        (a[0] - b[0]).abs() < tol && (a[1] - b[1]).abs() < tol,
        "{a:?} zamiast {b:?}"
    );
}

const CUP: &str = r#"{"enabled": true, "kind": "chuck", "mm_per_rev": 100, "object_diameter": 80}"#;

fn cup() -> Value {
    serde_json::from_str(CUP).unwrap()
}

#[test]
fn req_11_004_005_settings_change_partially_and_undo() {
    let mut t = T::new("settings");
    let r = t.run("rotary.settings", json!({"settings": cup()}));
    assert!((r["circumference"].as_f64().unwrap() - PI * 80.0).abs() < 1e-9);
    assert!((r["axis_per_degree"].as_f64().unwrap() - 100.0 / 360.0).abs() < 1e-9);
    let r = t.run(
        "rotary.settings",
        json!({"settings": {"taper": {"x": [0, 100], "diameter": [80, 60]}}}),
    );
    assert_eq!(r["settings"]["object_diameter"], 80.0);
    assert_eq!(r["settings"]["taper"]["diameter"][1], 60.0);
    let r = t.run("rotary.settings", json!({"settings": {"taper": null}}));
    assert_eq!(r["settings"].get("taper"), None);
    // podajnik i obrotnica wykluczają się
    t.run("feeder.settings", json!({"settings": {"enabled": true}}));
    assert_eq!(
        t.run("rotary.settings", json!({}))["settings"]["enabled"],
        false
    );
    t.run("edit.undo", json!({}));
    assert_eq!(
        t.run("rotary.settings", json!({}))["settings"]["enabled"],
        true
    );
    for bad in [
        json!({"object_diameter": 0}),
        json!({"mm_per_rev": "x"}),
        json!({"nieznane": 1}),
        json!({"taper": {"x": [5, 5], "diameter": [80, 60]}}),
    ] {
        t.err("rotary.settings", json!({"settings": bad}));
    }
}

#[test]
fn req_11_006_presets_survive_restart() {
    let mut t = T::new("presets");
    t.run("rotary.settings", json!({"settings": cup()}));
    t.run("rotary.preset_save", json!({"name": "Kubek 330 ml"}));
    t.run(
        "rotary.settings",
        json!({"settings": {"object_diameter": 65, "enabled": false}}),
    );
    t.run("rotary.preset_save", json!({"name": "Butelka"}));
    // nowe uruchomienie programu czyta plik
    let dir = t.dir.join("devices");
    assert!(dir.join("rotary.json").exists());
    t.w.active()
        .machines
        .lock()
        .unwrap()
        .set_store(dir)
        .unwrap();
    let l = t.run("rotary.presets", json!({}));
    assert_eq!(l["presets"].as_array().unwrap().len(), 2);
    let r = t.run("rotary.preset_apply", json!({"name": "Kubek 330 ml"}));
    assert_eq!(r["settings"]["object_diameter"], 80.0);
    assert_eq!(r["settings"]["enabled"], true);
    let r = t.run("rotary.preset_apply", json!({"name": "Butelka"}));
    assert_eq!(r["settings"]["enabled"], true, "użycie włącza obrotnicę");
    assert_eq!(
        t.run("rotary.preset_delete", json!({"name": "Butelka"}))["removed"],
        true
    );
    assert!(t
        .err("rotary.preset_apply", json!({"name": "Butelka"}))
        .contains("nieznana"));
    t.err("rotary.preset_save", json!({"name": "  "}));
}

#[test]
fn req_03_036_jog_by_angle_and_distance() {
    // oś A: obrót o 90° to ćwierć obrotu
    let mut t = T::with("jog-a", four());
    assert!(t
        .err("rotary.jog", json!({"degrees": 90}))
        .contains("włącz"));
    t.run(
        "rotary.settings",
        json!({"settings": {"enabled": true, "kind": "chuck", "axis": "a", "mm_per_rev": 360, "object_diameter": 80}}),
    );
    t.run("rotary.jog", json!({"degrees": 90}));
    let s = t.rest();
    assert!(
        (s["state"]["a"].as_f64().unwrap() - 90.0).abs() < 1e-3,
        "{s}"
    );
    assert_eq!(s["state"]["wpos"][1], 0.0);
    // położenie na projekcie: ćwierć obwodu
    close(t.head(), [0.0, PI * 20.0], 1e-2);
    t.run("rotary.jog", json!({"distance": -PI * 20.0}));
    close(t.head(), [0.0, 0.0], 1e-2);
    // zero użytkownika i powrót obejmują oś A
    t.run("rotary.jog", json!({"degrees": 30}));
    t.rest();
    t.run("device.set_origin", json!({}));
    assert_eq!(t.rest()["state"]["a"], 0.0);
    t.run("rotary.jog", json!({"degrees": 45}));
    t.rest();
    t.run("device.go_origin", json!({}));
    assert_eq!(t.rest()["state"]["a"], 0.0);
    // przejazd do punktu projektu obraca przedmiot
    t.run("device.set_position", json!({"x": 100, "y": 80}));
    close(t.head(), [100.0, 80.0], 1e-2);
    // wałki na osi Y
    let mut t = T::with("jog-y", plain());
    t.run(
        "rotary.settings",
        json!({"settings": {"enabled": true, "kind": "roller", "mm_per_rev": 100, "roller_diameter": 20, "object_diameter": 80}}),
    );
    t.run("rotary.jog", json!({"degrees": 180}));
    let s = t.rest();
    // pół obrotu przedmiotu = 2 obroty wałka
    assert!(
        (s["state"]["wpos"][1].as_f64().unwrap() - 200.0).abs() < 1e-3,
        "{s}"
    );
    close(t.head(), [0.0, PI * 40.0], 1e-2);
    for bad in [
        json!({}),
        json!({"degrees": 1, "distance": 1}),
        json!({"degrees": 1, "speed": 0}),
    ] {
        t.err("rotary.jog", bad);
    }
    let c = &t.r.get("rotary.jog").unwrap().spec;
    assert!(c.requires_device && c.safety_tier == SafetyTier::Motion);
}

#[test]
fn req_11_003_job_on_axis_a_needs_axis_a() {
    let mut t = T::with("job", four());
    t.run("rotary.settings", json!({"settings": cup()}));
    t.run("rotary.settings", json!({"settings": {"axis": "a"}}));
    t.run("job.start", json!({}));
    let s = t.rest();
    assert_eq!(s["job"]["status"], "done", "{s}");
    t.connect("Bez A", plain());
    assert!(t.err("job.start", json!({})).contains("osi A"));
}

#[test]
fn req_11_018_feeder_head_and_moves() {
    let mut t = T::with("feeder", four());
    t.run(
        "feeder.settings",
        json!({"settings": {"enabled": true, "axis": "a", "section": 150, "axis_per_mm": 2}}),
    );
    t.run("device.set_position", json!({"x": 40, "y": 400}));
    let s = t.rest();
    // dwie pełne sekcje materiału, reszta głowicą
    assert_eq!(s["state"]["a"], 600.0, "{s}");
    assert_eq!(s["state"]["wpos"][1], 100.0);
    close(t.head(), [40.0, 400.0], 1e-3);
    t.run("rotary.jog", json!({"distance": 10}));
    assert_eq!(t.rest()["state"]["a"], 620.0);
    assert!(t
        .err("rotary.jog", json!({"degrees": 10}))
        .contains("obrotnicy"));
}

#[test]
fn req_11_019_center_from_points() {
    let mut t = T::with("center", plain());
    let r = t.run("device.center", json!({"points": [[10, 40], [70, 40]]}));
    assert_eq!(r["center"], json!([40.0, 40.0]));
    assert_eq!(r["diameter"], 60.0);
    // punkty na okręgu o środku (120, 90) i średnicy 73, z łuku 200°
    let pts: Vec<[f64; 2]> = (0..5)
        .map(|i| {
            let a = f64::from(i) * 50f64.to_radians();
            [120.0 + 36.5 * a.cos(), 90.0 + 36.5 * a.sin()]
        })
        .collect();
    let r = t.run("device.center", json!({"points": pts, "action": "origin"}));
    assert!((r["diameter"].as_f64().unwrap() - 73.0).abs() < 1e-6, "{r}");
    assert!(r["error"].as_f64().unwrap() < 1e-6);
    let s = t.rest();
    assert!((s["state"]["mpos"][0].as_f64().unwrap() - 120.0).abs() < 1e-3);
    assert!((s["state"]["mpos"][1].as_f64().unwrap() - 90.0).abs() < 1e-3);
    assert_eq!(s["state"]["wpos"][0], 0.0);
    // z trzech punktów na prostej nie ma okręgu
    assert!(t
        .err(
            "device.center",
            json!({"points": [[0, 0], [10, 0], [20, 0.01]]})
        )
        .contains("prostej"));
    t.err("device.center", json!({"points": [[0, 0]]}));
}

/// Emulator z powierzchnią Z = −5 + 0,02·x − 0,01·y.
fn tilted() -> Value {
    json!({"kind": "emulator", "variant": "grbl11", "probe": [-5, 0.02, -0.01]})
}

#[test]
fn req_11_031_probed_surface_corrects_the_job() {
    let mut t = T::with("mesh", tilted());
    t.run("device.move_to", json!({"x": 100, "y": 80}));
    t.rest();
    let r = t.run("height.probe", json!({"cols": 4, "rows": 3}));
    assert_eq!(r["probing"], json!([0, 12]));
    for i in 1..=12 {
        let r = t.run("height.probe_step", json!({}));
        assert_eq!(r["map"].is_null(), i < 12, "{r}");
    }
    let r = t.run("height.status", json!({}));
    assert_eq!(r["map"]["area"], json!([100.0, 80.0, 160.0, 120.0]));
    let z: Vec<f64> = serde_json::from_value(r["map"]["z"].clone()).unwrap();
    // kolejność niezależna od kierunku przejazdów
    for (i, z) in z.iter().enumerate() {
        let (x, y) = (100.0 + 20.0 * (i % 4) as f64, 80.0 + 20.0 * (i / 4) as f64);
        assert!((z - (-5.0 + 0.02 * x - 0.01 * y)).abs() < 1e-3, "{i}: {z}");
    }
    assert!((r["range"][1].as_f64().unwrap() - 1.2).abs() < 2e-3, "{r}");
    // głowica wróciła na miejsce ostrości
    let s = t.rest();
    assert_eq!(s["state"]["wpos"], json!([100.0, 80.0, 0.0]));
    // program zadania podąża za powierzchnią
    let g = t.run("gcode.compile", json!({"include_text": true}));
    let text = g["text"].as_str().unwrap();
    assert!(text.lines().any(|l| l.contains('Z')), "{text}");
    t.run("job.start", json!({}));
    assert_eq!(t.rest()["job"]["status"], "done");
    // zmiana zera, bazowanie albo rozłączenie unieważnia pomiar
    t.run("device.set_origin", json!({}));
    assert!(t.run("height.status", json!({}))["map"].is_null());
}

#[test]
fn req_11_031_probe_errors_stop_the_measurement() {
    // brak powierzchni: sonda nie trafia, pomiar się kończy
    let mut t = T::with("mesh-err", plain());
    t.err("height.probe_step", json!({}));
    t.run(
        "height.probe",
        json!({"area": [0, 0, 50, 50], "cols": 2, "rows": 2}),
    );
    t.err("height.probe_step", json!({}));
    assert!(t.run("height.status", json!({}))["probing"].is_null());
    for bad in [
        json!({"cols": 1}),
        json!({"cols": 100, "rows": 100}),
        json!({"depth": 0}),
        json!({"area": [10, 0, 0, 10]}),
    ] {
        t.err("height.probe", bad);
    }
    t.run("rotary.settings", json!({"settings": cup()}));
    t.run("device.unlock", json!({}));
    assert!(t.err("height.probe", json!({})).contains("obrotnic"));
    // ręcznie wpisana mapa
    t.run("rotary.settings", json!({"settings": {"enabled": false}}));
    let m = json!({"area": [0, 0, 10, 10], "cols": 2, "rows": 2, "z": [0, 0, 1, 1], "reference": [0, 0], "focus": 0});
    assert_eq!(t.run("height.set", m)["range"], json!([0.0, 1.0]));
    t.run("height.clear", json!({}));
    assert!(t.run("height.status", json!({}))["map"].is_null());
}

#[test]
fn req_10_011_alternating_frames_run_like_a_job() {
    let mut t = T::with("frame", plain());
    t.run(
        "shape.ellipse",
        json!({"cx": 130, "cy": 140, "rx": 10, "ry": 10, "layer": 0}),
    );
    let r = t.run("device.frame", json!({"kind": "both", "repeat": 3}));
    assert!(r["job"].is_u64(), "{r}");
    let s = t.rest();
    assert_eq!(s["job"]["status"], "done", "{s}");
    assert_eq!(s["job"]["repeat"], 3);
    // z czerwonym punktem: włączenie, przesunięcie i wyłączenie
    t.run(
        "device.frame",
        json!({"kind": "rect", "repeat": 2, "pointer": true}),
    );
    assert_eq!(t.rest()["job"]["status"], "done");
    let paths = [
        vec![[100.0, 80.0], [160.0, 80.0], [160.0, 150.0], [100.0, 150.0]],
        vec![[100.0, 80.0], [160.0, 80.0], [130.0, 150.0]],
    ];
    let f =
        crate::rotary::frame_program(t.w.active(), "Emu", &paths, 'Y', 50.0, Some(("M8", "M9")))
            .unwrap();
    let text = String::from_utf8_lossy(&f.bytes).into_owned();
    let on = text.find("M8").unwrap();
    let off = text.rfind("M9").unwrap();
    assert!(
        on < text.find("X100").unwrap() && off > text.rfind("X100").unwrap(),
        "{text}"
    );
    assert!(text.contains("X130"), "drugi obrys: {text}");
    // wiązka ani razu nie dostaje mocy
    assert!(
        text.split('S').skip(1).all(|w| w
            .trim_start_matches('0')
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_digit())),
        "{text}"
    );
    // długą ramkę przerywa zwykły stop
    t.connect(
        "Wolny",
        json!({"kind": "emulator", "variant": "grbl11", "speed": 1.0}),
    );
    t.run("device.frame", json!({"kind": "both", "repeat": 1000}));
    assert_eq!(t.run("job.status", json!({}))["status"], "running");
    t.run("job.stop", json!({}));
    let end = Instant::now() + Duration::from_secs(5);
    while t.run("job.status", json!({}))["status"] == "running" {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    t.err("device.frame", json!({"repeat": 0}));
}

#[test]
fn req_10_011_frames_on_rotary_and_k40() {
    let mut t = T::with("frame-a", four());
    t.run("rotary.settings", json!({"settings": cup()}));
    t.run("rotary.settings", json!({"settings": {"axis": "a"}}));
    for p in [
        json!({"kind": "rect"}),
        json!({"kind": "both", "repeat": 2}),
    ] {
        t.run("device.frame", p.clone());
        let s = t.rest();
        // ramka kończy się w pierwszym rogu, na osi A
        let a = s["state"]["a"].as_f64().unwrap();
        assert!((a - 80.0 * 100.0 / (PI * 80.0)).abs() < 2e-3, "{p}: {s}");
        assert_eq!(s["state"]["wpos"][1], 0.0);
    }
    let mut t = T::new("frame-k40");
    t.run(
        "shape.rect",
        json!({"x": 100, "y": 80, "w": 60, "h": 40, "layer": 0}),
    );
    t.run(
        "machine.profile_save",
        json!({"profile": {"name": "K40", "driver": "lihuiyu", "workspace": [310, 210],
               "transport": {"kind": "emulator", "variant": "lihuiyu"}}}),
    );
    t.run("machine.connect", json!({"name": "K40"}));
    t.run("device.frame", json!({"kind": "both", "repeat": 2}));
    assert_eq!(t.rest()["job"]["status"], "done");
}

#[test]
fn req_11_024_source_names_in_settings() {
    let mut t = T::new("sources");
    let r = t.run(
        "gcode.settings",
        json!({"settings": {"laser2": {"enabled": true, "offset": [12, 4], "name1": "Dioda", "name2": "IR"}}}),
    );
    assert_eq!(r["laser2"]["name2"], "IR");
}

#[test]
fn req_02_105_model_through_file_import() {
    let mut t = T::new("stl");
    let p = t.dir.join("model.obj");
    std::fs::write(&p, "v 0 0 0\nv 30 0 0\nv 30 20 2\nv 0 20 2\nf 1 2 3 4\n").unwrap();
    let r = t.run("file.import", json!({"path": p.display().to_string()}));
    let id = r["ids"][0].as_u64().unwrap();
    let o = serde_json::to_value(t.w.active().doc.find(id).unwrap()).unwrap();
    assert!(o.to_string().contains("depth16"), "{o}");
    t.run("depth.preview", json!({"id": id}));
}
