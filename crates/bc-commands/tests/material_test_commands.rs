//! M4.1 — generator testów materiałowych (REQ-07-094…103, ADR 0016 §5–6), kreator
//! kerfu i font jednokreskowy Hershey (REQ-05-003).

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use bc_commands::prefs::PrefStore;
use bc_commands::{CmdError, Registry, SafetyTier, Workbench};
use serde_json::{json, Value};

fn run(r: &Registry, w: &mut Workbench, id: &str, p: Value) -> Value {
    w.execute(r, id, p.clone())
        .unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn err(r: &Registry, w: &mut Workbench, id: &str, p: Value) -> CmdError {
    w.execute(r, id, p).unwrap_err()
}

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("bc-m41t-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn bbox(w: &Workbench, id: &Value) -> [f64; 4] {
    let b = w
        .active()
        .doc
        .bbox_of(id.as_u64().unwrap())
        .unwrap()
        .unwrap();
    [b.x0, b.y0, b.x1, b.y1]
}

fn cells(v: &Value) -> &Vec<Value> {
    v["cells"].as_array().unwrap()
}

fn codes(v: &Value) -> BTreeSet<String> {
    v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap().to_string())
        .collect()
}

fn overlap(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] - 1e-6 && b[0] < a[2] - 1e-6 && a[1] < b[3] - 1e-6 && b[1] < a[3] - 1e-6
}

fn grid() -> Value {
    json!({"kind": "grid",
        "x": {"param": "power_max", "from": 10, "to": 50, "steps": 5},
        "y": {"param": "speed", "from": 50, "to": 200, "steps": 4},
        "width": 80, "height": 60, "at": [20, 30]})
}

#[test]
fn req_07_094_power_speed_grid() {
    let r = Registry::builtin();
    let mut w = Workbench::default();
    let v = run(&r, &mut w, "test.create", grid());
    assert_eq!(cells(&v).len(), 20);
    // płytka mieści się dokładnie w zadanym prostokącie
    let b = bbox(&w, &v["id"]);
    assert!(
        b[0] >= 20.0 - 1e-6 && b[1] >= 30.0 - 1e-6 && b[2] <= 100.0 + 1e-6 && b[3] <= 90.0 + 1e-6,
        "{b:?}"
    );
    // moc rośnie w prawo, prędkość w górę
    for c in cells(&v) {
        let cb = bbox(&w, &c["id"]);
        for d in cells(&v) {
            let db = bbox(&w, &d["id"]);
            if c["x"].as_f64() < d["x"].as_f64() && c["y"] == d["y"] {
                assert!(cb[2] < db[0]);
            }
            if c["y"].as_f64() < d["y"].as_f64() && c["x"] == d["x"] {
                assert!(cb[3] < db[1]);
            }
        }
    }
    // plan: każde pole ma własną moc i prędkość
    let p = run(&r, &mut w, "plan.job", json!({"selection_only": true}));
    assert!(p["warnings"].as_array().unwrap().is_empty(), "{p}");
    let job = bc_plan::plan(&w.active().doc, &Default::default()).unwrap();
    let sample = v["layer"].as_u64().unwrap() as u8;
    let got: BTreeSet<(u64, u64)> = job
        .ops
        .iter()
        .filter(|o| o.layer == sample)
        .map(|o| (o.settings.power_max as u64, o.settings.speed as u64))
        .collect();
    let want: BTreeSet<(u64, u64)> = [10, 20, 30, 40, 50]
        .into_iter()
        .flat_map(|p| [50, 100, 150, 200].map(|s| (p, s)))
        .collect();
    assert_eq!(got, want);
    // jeden krok cofania
    run(&r, &mut w, "edit.undo", json!({}));
    assert!(w.active().doc.objects.is_empty());
}

#[test]
fn req_07_094_uses_free_layers_and_keeps_drawing_settings() {
    let r = Registry::builtin();
    let mut w = Workbench::default();
    run(
        &r,
        &mut w,
        "shape.rect",
        json!({"x": 0, "y": 0, "w": 5, "h": 5, "layer": 0}),
    );
    let before = w.active().doc.layer(0).unwrap().clone();
    let mut p = grid();
    p["settings"] = json!({"interval": 0.2, "speed": 80});
    p["label_settings"] = json!({"speed": 60, "power_max": 15});
    let v = run(&r, &mut w, "test.create", p);
    let (a, b) = (
        v["layer"].as_u64().unwrap() as u8,
        v["label_layer"].as_u64().unwrap() as u8,
    );
    assert!(a != 0 && b != 0 && a != b);
    let d = &w.active().doc;
    assert_eq!(*d.layer(0).unwrap(), before);
    assert_eq!(d.layer(a).unwrap().params.interval, 0.2);
    assert_eq!(d.layer(b).unwrap().power_max, 15.0);
    assert_eq!(d.layer(b).unwrap().mode, bc_doc::LayerMode::Line);
    assert_eq!(d.layer(a).unwrap().mode, bc_doc::LayerMode::Fill);
    let mut p = grid();
    p["layer"] = json!(2);
    p["label_layer"] = json!(2);
    assert_eq!(err(&r, &mut w, "test.create", p).code, "invalid_params");
}

#[test]
fn req_07_095_any_two_parameters() {
    let r = Registry::builtin();
    for (x, y) in [
        (("interval", 0.05, 0.2, 4), ("passes", 1.0, 3.0, 3)),
        (
            ("pwm_hz", 20000.0, 60000.0, 3),
            ("pulse_ns", 50.0, 200.0, 4),
        ),
        (("speed", 10.0, 40.0, 4), ("z_offset", -1.0, 1.0, 3)),
    ] {
        let ax =
            |a: (&str, f64, f64, u32)| json!({"param": a.0, "from": a.1, "to": a.2, "steps": a.3});
        let mut w = Workbench::default();
        let v = run(
            &r,
            &mut w,
            "test.create",
            json!({"kind": "grid", "x": ax(x), "y": ax(y), "width": 60, "height": 50}),
        );
        assert_eq!(cells(&v).len() as u32, x.3 * y.3);
        for c in cells(&v) {
            let cut = &c["cut"];
            assert_eq!(cut[x.0].as_f64(), c["x"].as_f64(), "{cut}");
            assert_eq!(cut[y.0].as_f64(), c["y"].as_f64(), "{cut}");
        }
        let job = bc_plan::plan(&w.active().doc, &Default::default()).unwrap();
        assert!(job.ops.len() as u32 > x.3 * y.3);
    }
    let mut w = Workbench::default();
    let bad = |x: Value, y: Value| {
        let mut p = grid();
        p["x"] = x;
        p["y"] = y;
        p
    };
    let ok = json!({"param": "speed", "from": 10, "to": 20, "steps": 2});
    for p in [
        // ten sam parametr dwa razy, poza zakresem, ułamkowe przejścia, za dużo kroków
        bad(ok.clone(), ok.clone()),
        bad(
            json!({"param": "power_max", "from": 10, "to": 120, "steps": 3}),
            ok.clone(),
        ),
        bad(
            json!({"param": "passes", "from": 1, "to": 2, "steps": 4}),
            ok.clone(),
        ),
        bad(
            json!({"param": "power_max", "from": 1, "to": 90, "steps": 90}),
            ok,
        ),
    ] {
        assert_eq!(err(&r, &mut w, "test.create", p).code, "invalid_params");
    }
    assert!(w.active().doc.objects.is_empty());
}

#[test]
fn req_07_095_warns_when_device_ignores_parameter() {
    let r = Registry::builtin();
    let mut w = Workbench::default();
    let axis = |p: &str, a: f64, b: f64| json!({"param": p, "from": a, "to": b, "steps": 3});
    let v = run(
        &r,
        &mut w,
        "test.create",
        json!({"kind": "grid", "x": axis("pwm_hz", 1000.0, 3000.0), "y": axis("speed", 10.0, 30.0)}),
    );
    assert!(codes(&v).contains("param_unsupported"), "{v}");
    let v = run(
        &r,
        &mut w,
        "test.create",
        json!({"kind": "focus", "x": axis("z_offset", -2.0, 2.0)}),
    );
    assert!(codes(&v).contains("z_disabled"), "{v}");
    // K40 z pokrętłem mocy: siatka mocy nie ma sensu
    w.active()
        .machines
        .lock()
        .unwrap()
        .set_store(tmp("k40"))
        .unwrap();
    run(
        &r,
        &mut w,
        "machine.connect",
        json!({"name": "Symulator K40 (Lihuiyu)"}),
    );
    let v = run(&r, &mut w, "test.create", grid());
    assert!(codes(&v).contains("param_unsupported"), "{v}");
}

#[test]
fn req_07_096_labels_name_values_and_do_not_touch_samples() {
    let r = Registry::builtin();
    let mut w = Workbench::default();
    let mut p = grid();
    p["title"] = json!("Sklejka brzozowa 3 mm, łąka");
    let v = run(&r, &mut w, "test.create", p.clone());
    let labels = v["labels"].as_array().unwrap();
    let text: Vec<&str> = labels.iter().map(|l| l["text"].as_str().unwrap()).collect();
    for t in [
        "10",
        "20",
        "30",
        "40",
        "50",
        "100",
        "150",
        "200",
        "Moc [%]",
        "Prędkość [mm/s]",
        "Sklejka brzozowa 3 mm, łąka",
    ] {
        assert!(text.contains(&t), "brak {t}: {text:?}");
    }
    for l in labels {
        let lb = bbox(&w, &l["id"]);
        for c in cells(&v) {
            assert!(!overlap(&lb, &bbox(&w, &c["id"])), "{l} zachodzi na {c}");
        }
        for m in labels {
            assert!(
                l["id"] == m["id"] || !overlap(&lb, &bbox(&w, &m["id"])),
                "{l} zachodzi na {m}"
            );
        }
    }
    // tytuł osi pionowej nie dotyka liczb
    let left = |t: &str| {
        let l = labels.iter().find(|l| l["text"] == t).unwrap();
        bbox(&w, &l["id"])
    };
    assert!(left("Prędkość [mm/s]")[2] + 1.0 < left("200")[0]);
    p["lang"] = json!("en");
    let v = run(&r, &mut w, "test.create", p.clone());
    assert!(v["labels"].to_string().contains("Power [%]"));
    p["labels"] = json!(false);
    let v = run(&r, &mut w, "test.create", p);
    assert_eq!(v["labels"], json!([]));
}

#[test]
fn req_07_097_size_up_to_400_mm() {
    let r = Registry::builtin();
    let mut w = Workbench::default();
    let mut p = grid();
    p["at"] = json!([0, 0]);
    p["width"] = json!(400);
    p["height"] = json!(400);
    let v = run(&r, &mut w, "test.create", p.clone());
    let b = bbox(&w, &v["id"]);
    assert!(b[2] - b[0] > 390.0 && b[2] <= 400.0 + 1e-6, "{b:?}");
    assert!(b[3] - b[1] > 390.0 && b[3] <= 400.0 + 1e-6, "{b:?}");
    assert!(!codes(&v).contains("outside_workspace"));
    p["at"] = json!([10, 0]);
    let v = run(&r, &mut w, "test.create", p.clone());
    assert!(codes(&v).contains("outside_workspace"));
    for (k, s) in [("width", 401), ("height", 500), ("width", 5)] {
        let mut q = p.clone();
        q[k] = json!(s);
        assert_eq!(err(&r, &mut w, "test.create", q).code, "invalid_params");
    }
}

#[test]
fn req_07_099_plate_sent_to_laser_burns_every_field() {
    let r = Registry::builtin();
    let mut w = Workbench::default();
    w.active()
        .machines
        .lock()
        .unwrap()
        .set_store(tmp("send"))
        .unwrap();
    run(
        &r,
        &mut w,
        "machine.profile_save",
        json!({"profile": {"name": "Szybki", "transport": {"kind": "emulator", "variant": "grbl11"}}}),
    );
    run(&r, &mut w, "machine.connect", json!({"name": "Szybki"}));
    // obiekt spoza płytki nie może trafić do lasera
    run(
        &r,
        &mut w,
        "shape.rect",
        json!({"x": 200, "y": 200, "w": 5, "h": 5, "layer": 0}),
    );
    let mut p = grid();
    p["settings"] = json!({"interval": 1.0, "air_assist": false});
    p["label_settings"] = json!({"speed": 100, "power_max": 7});
    let v = run(&r, &mut w, "test.create", p);
    assert_eq!(json!(w.active().selection), json!([v["id"]]));
    let g = run(
        &r,
        &mut w,
        "gcode.compile",
        json!({"include_text": true, "selection_only": true}),
    );
    let text = g["text"].as_str().unwrap();
    // S 0–1000: moce pól 10–50 % i etykiety 7 %
    let s: BTreeSet<u32> = text
        .lines()
        .filter(|l| !l.starts_with(';') && !l.starts_with('('))
        .flat_map(|l| {
            l.split('S')
                .skip(1)
                .filter_map(|t| {
                    t.split(|c: char| !c.is_ascii_digit())
                        .next()
                        .and_then(|n| n.parse().ok())
                })
                .collect::<Vec<u32>>()
        })
        .filter(|v| *v > 0)
        .collect();
    assert_eq!(s, [70, 100, 200, 300, 400, 500].into_iter().collect());
    run(&r, &mut w, "job.start", json!({"selection_only": true}));
    let end = Instant::now() + Duration::from_secs(60);
    let j = loop {
        let j = run(&r, &mut w, "job.status", json!({}));
        if j["status"] != "running" || Instant::now() > end {
            break j;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(j["status"], "done", "{j}");
    // licznik przejść nie liczy pól jako przejść
    assert_eq!(j["passes"], 1, "{j}");
    assert_eq!(
        r.get("test.create").unwrap().spec.safety_tier,
        SafetyTier::Design
    );
}

#[test]
fn req_07_100_focus_test_z_steps_and_tilted_line() {
    let r = Registry::builtin();
    let mut w = Workbench::default();
    run(
        &r,
        &mut w,
        "gcode.settings",
        json!({"settings": {"use_z": true}}),
    );
    let x = json!({"param": "z_offset", "from": -5, "to": 5, "steps": 11});
    let v = run(
        &r,
        &mut w,
        "test.create",
        json!({"kind": "focus", "x": x, "width": 80, "height": 30}),
    );
    assert_eq!(cells(&v).len(), 11);
    assert!(!codes(&v).contains("z_disabled"));
    let job = bc_plan::plan(&w.active().doc, &Default::default()).unwrap();
    let layer = v["layer"].as_u64().unwrap() as u8;
    let z: Vec<f64> = job
        .ops
        .iter()
        .filter(|o| o.layer == layer)
        .map(|o| o.z)
        .collect();
    assert_eq!(z.len(), 11);
    assert!(z.contains(&-5.0) && z.contains(&0.0) && z.contains(&5.0));
    // pochylony materiał: jedna linia i podziałka wysokości, bez ruchów Z
    let mut w = Workbench::default();
    let v = run(
        &r,
        &mut w,
        "test.create",
        json!({"kind": "focus", "tilt": true, "width": 120, "height": 30,
            "x": {"param": "z_offset", "from": 0, "to": 20, "steps": 5}}),
    );
    assert_eq!(cells(&v).len(), 1);
    assert!(!codes(&v).contains("z_disabled"));
    let text = v["labels"].to_string();
    for t in ["\"0\"", "\"5\"", "\"10\"", "\"15\"", "\"20\""] {
        assert!(text.contains(t), "{t}: {text}");
    }
    let job = bc_plan::plan(&w.active().doc, &Default::default()).unwrap();
    assert!(job.ops.iter().all(|o| o.z == 0.0));
}

#[test]
fn req_07_101_interval_test() {
    let r = Registry::builtin();
    let mut w = Workbench::default();
    let v = run(
        &r,
        &mut w,
        "test.create",
        json!({"kind": "interval", "x": {"param": "interval", "from": 0.1, "to": 0.5, "steps": 5}, "width": 80, "height": 30}),
    );
    let got: Vec<f64> = cells(&v)
        .iter()
        .map(|c| c["cut"]["interval"].as_f64().unwrap())
        .collect();
    assert_eq!(got, [0.1, 0.2, 0.3, 0.4, 0.5]);
    assert_eq!(
        w.active()
            .doc
            .layer(v["layer"].as_u64().unwrap() as u8)
            .unwrap()
            .mode,
        bc_doc::LayerMode::Fill
    );
    assert_eq!(
        err(
            &r,
            &mut w,
            "test.create",
            json!({"kind": "interval", "x": {"param": "speed", "from": 1, "to": 5, "steps": 5}})
        )
        .code,
        "invalid_params"
    );
}

#[test]
fn req_07_102_scan_offset_test_shifts_return_lines() {
    let r = Registry::builtin();
    let mut w = Workbench::default();
    let v = run(
        &r,
        &mut w,
        "test.create",
        json!({"kind": "scan_offset", "x": {"param": "scan_offset", "from": -0.2, "to": 0.2, "steps": 5},
            "width": 100, "height": 30, "settings": {"speed": 200, "interval": 0.5}}),
    );
    assert_eq!(cells(&v).len(), 5);
    let doc = &w.active().doc;
    let job = bc_plan::plan(doc, &Default::default()).unwrap();
    let layer = v["layer"].as_u64().unwrap() as u8;
    // lewa krawędź pierwszego paska: linie w prawo i powrotne różnią się o scan offset
    let mut diffs = Vec::new();
    for (i, op) in job.ops.iter().enumerate().filter(|(_, o)| o.layer == layer) {
        let mut right = f64::MAX;
        let mut left = f64::MAX;
        for s in job.segments().iter().filter(|s| s.op == i && s.power > 0.0) {
            if s.to.x > s.from.x {
                right = right.min(s.from.x);
            } else {
                left = left.min(s.to.x);
            }
        }
        assert_eq!(op.settings.speed, 200.0);
        diffs.push(((left - right) * 1000.0).round() / 1000.0);
    }
    assert_eq!(diffs, [-0.2, -0.1, 0.0, 0.1, 0.2]);
    assert!(doc.layer(layer).unwrap().params.bidirectional);
}

#[test]
fn req_07_103_kerf_strips_and_wizard() {
    let r = Registry::builtin();
    let mut w = Workbench::default();
    let v = run(
        &r,
        &mut w,
        "test.create",
        json!({"kind": "kerf", "strips": 10, "width": 100, "height": 40, "labels": false, "at": [10, 10]}),
    );
    assert_eq!(v["kerf"], json!({"nominal": 100.0, "cuts": 10}));
    // 9 cięć pionowych i obrys; najpierw paski, obrys na końcu
    let job = bc_plan::plan(&w.active().doc, &Default::default()).unwrap();
    let len: f64 = job
        .segments()
        .iter()
        .filter(|s| s.power > 0.0)
        .map(|s| s.from.distance(s.to))
        .sum();
    assert!((len - (9.0 * 40.0 + 280.0)).abs() < 1e-6, "{len}");
    let on: Vec<_> = job
        .segments()
        .into_iter()
        .filter(|s| s.power > 0.0)
        .collect();
    let edge = |s: &bc_plan::Seg| {
        [
            (s.from.x, s.to.x, 10.0),
            (s.from.x, s.to.x, 110.0),
            (s.from.y, s.to.y, 10.0),
            (s.from.y, s.to.y, 50.0),
        ]
        .iter()
        .any(|(a, b, v)| (a - v).abs() < 1e-6 && (b - v).abs() < 1e-6)
    };
    let first = on.iter().position(edge).unwrap();
    assert!(on[first..].iter().all(edge), "obrys przed paskami: {on:?}");
    let calc = |w: &mut Workbench, p| run(&r, w, "test.kerf_calc", p);
    let k = calc(
        &mut w,
        json!({"method": "strips", "nominal": 100, "measured": 98.2, "cuts": 10}),
    );
    assert!((k["kerf"].as_f64().unwrap() - 0.18).abs() < 1e-9);
    assert!((k["offset"].as_f64().unwrap() - 0.09).abs() < 1e-9);
    let k = calc(
        &mut w,
        json!({"method": "part", "nominal": 20, "measured": 19.8}),
    );
    assert!((k["kerf"].as_f64().unwrap() - 0.2).abs() < 1e-9);
    let k = calc(
        &mut w,
        json!({"method": "hole", "nominal": 20, "measured": 20.1, "layer": 4}),
    );
    assert!((k["kerf"].as_f64().unwrap() - 0.1).abs() < 1e-9);
    assert!((w.active().doc.layer(4).unwrap().params.kerf - 0.05).abs() < 1e-9);
    // tylko oś X
    calc(
        &mut w,
        json!({"method": "part", "nominal": 20, "measured": 19.8, "layer": 5, "axis": "x"}),
    );
    let p = &w.active().doc.layer(5).unwrap().params;
    assert_eq!((p.kerf, p.kerf_y), (0.0, None));
    assert!((p.kerf_x.unwrap() - 0.1).abs() < 1e-9);
    run(&r, &mut w, "edit.undo", json!({}));
    assert_eq!(w.active().doc.layer(5).unwrap().params.kerf_x, None);
    for bad in [
        json!({"method": "part", "nominal": 20, "measured": 20.5}),
        json!({"method": "strips", "nominal": 100, "measured": 99}),
        json!({"method": "part", "nominal": 0, "measured": 0}),
    ] {
        assert_eq!(
            err(&r, &mut w, "test.kerf_calc", bad).code,
            "invalid_params"
        );
    }
}

#[test]
fn req_07_103_corrected_cut_gives_nominal_part() {
    // sprawdzenie wzoru: z kerfem z kreatora część zmierzona po cięciu ma wymiar nominalny
    let r = Registry::builtin();
    let mut w = Workbench::default();
    let real = 0.24;
    run(
        &r,
        &mut w,
        "shape.rect",
        json!({"x": 50, "y": 50, "w": 20, "h": 20, "layer": 0}),
    );
    run(
        &r,
        &mut w,
        "test.kerf_calc",
        json!({"method": "part", "nominal": 20, "measured": 20.0 - real, "layer": 0}),
    );
    let job = bc_plan::plan(&w.active().doc, &Default::default()).unwrap();
    let xs: Vec<f64> = job
        .segments()
        .iter()
        .filter(|s| s.power > 0.0)
        .map(|s| s.to.x)
        .collect();
    let (a, b) = xs
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
    // część = tor środka wiązki minus pół szczeliny z każdej strony
    assert!((b - a - real - 20.0).abs() < 1e-6, "{}", b - a);
}

#[test]
fn req_07_083_chosen_field_saved_in_library_after_reopen() {
    let r = Registry::builtin();
    let dir = tmp("field");
    let mut w = Workbench {
        prefs: Some(PrefStore::new(&dir)),
        ..Default::default()
    };
    run(&r, &mut w, "test.create", grid());
    let f = dir.join("plytka.bcraft");
    std::fs::create_dir_all(&dir).unwrap();
    run(&r, &mut w, "file.save", json!({ "path": f }));
    run(&r, &mut w, "document.new", json!({}));
    run(&r, &mut w, "file.open", json!({ "path": f }));
    let v = run(&r, &mut w, "test.list", json!({}));
    let t = &v["tests"][0];
    assert_eq!(t["kind"], "grid");
    assert_eq!(
        (&t["x_param"], &t["y_param"]),
        (&json!("power_max"), &json!("speed"))
    );
    let c = t["cells"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["x"] == 30.0 && c["y"] == 150.0)
        .unwrap();
    let e = run(
        &r,
        &mut w,
        "material.from_layer",
        json!({"layer": t["layer"], "object": c["id"], "material": "Sklejka", "thickness": 3, "operation": "Grawer"}),
    )["entry"]
        .clone();
    assert_eq!(e["settings"]["power_max"], 30.0);
    assert_eq!(e["settings"]["speed"], 150.0);
    assert_eq!(e["settings"]["mode"], "fill");
}

#[test]
fn req_05_003_hershey_single_line_text() {
    let r = Registry::builtin();
    let mut w = Workbench::default();
    let mut lens = BTreeSet::new();
    for font in ["sans", "serif", "script", "gothic"] {
        let v = run(
            &r,
            &mut w,
            "text.hershey",
            json!({"text": "Hg Żółć 5°", "font": font, "height": 10, "at": [20, 40], "layer": 2}),
        );
        assert_eq!(v["missing"], json!([]), "{font}");
        let o = w
            .active()
            .doc
            .find(v["id"].as_u64().unwrap())
            .unwrap()
            .clone();
        let p = o.local_path().unwrap();
        // same kreski: żadnego domknięcia, więc litera nie jest cięta dwa razy
        assert!(!p
            .elements()
            .iter()
            .any(|e| matches!(e, bc_geom::PathEl::ClosePath)));
        lens.insert(p.elements().len());
        assert_eq!(o.layer, 2);
    }
    assert_eq!(lens.len(), 4, "cztery różne kroje");
    // wysokość = wysokość wielkiej litery, linia bazowa i lewy brzeg w `at`
    let v = run(
        &r,
        &mut w,
        "text.hershey",
        json!({"text": "H", "height": 10, "at": [20, 40]}),
    );
    let b = bbox(&w, &v["id"]);
    assert!((b[0] - 20.0).abs() < 1e-6 && (b[1] - 40.0).abs() < 1e-6 && (b[3] - 50.0).abs() < 1e-6);
    // drugi wiersz niżej; znak spoza fontu zgłoszony
    let v = run(
        &r,
        &mut w,
        "text.hershey",
        json!({"text": "H\nH漢", "height": 10, "at": [20, 40]}),
    );
    assert!(bbox(&w, &v["id"])[1] < 30.0);
    assert_eq!(v["missing"], json!(["漢"]));
    assert_eq!(
        err(&r, &mut w, "text.hershey", json!({"text": "  "})).code,
        "invalid_params"
    );
}
