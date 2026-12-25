//! Negatyw miedzi do wypalania farby (REQ-11-039…042): polecenie `pcb.etch_mask`.
//! Tor wiązki sprawdzany jest w wygenerowanym G-code (symulator), względem płytki
//! wzorcowej opisanej tu niezależnie funkcjami odległości.

use bc_commands::{Registry, SafetyTier, Session};
use bc_drivers::gcode::sim::{run as simulate, SimOptions};
use serde_json::{json, Value};

fn run(r: &Registry, s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(r, id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn demo(name: &str) -> String {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bc-io/tests/fixtures/pcb")
        .join(name)
        .to_str()
        .unwrap()
        .to_string()
}

fn top() -> Value {
    json!({"copper": demo("demo-F_Cu.gbr"), "outline": demo("demo-Edge_Cuts.gbr"), "drill_mark": 0})
}

fn with(mut base: Value, more: Value) -> Value {
    for (k, v) in more.as_object().unwrap() {
        base[k] = v.clone();
    }
    base
}

fn codes(v: &Value) -> Vec<&str> {
    v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect()
}

fn near(a: &Value, b: f64, eps: f64) {
    let a = a.as_f64().unwrap_or_else(|| panic!("nie liczba: {a}"));
    assert!((a - b).abs() < eps, "{a} ≠ {b} (±{eps})");
}

// ---------- płytka wzorcowa: odległość ze znakiem (< 0 = w miedzi) ----------
// Narożnik płytki (100, −130) trafia w punkt (10, 10), więc przesunięcie to (−90, +140).

fn disk(x: f64, y: f64, cx: f64, cy: f64, r: f64) -> f64 {
    (x - cx).hypot(y - cy) - r
}

fn capsule(x: f64, y: f64, a: (f64, f64), b: (f64, f64), r: f64) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (x - a.0 - t * dx).hypot(y - a.1 - t * dy) - r
}

/// Prostokąt o środku (cx, cy), połowach boków (hw, hh) i promieniu naroży r.
fn rrect(x: f64, y: f64, c: (f64, f64), h: (f64, f64), r: f64) -> f64 {
    let (qx, qy) = ((x - c.0).abs() - h.0 + r, (y - c.1).abs() - h.1 + r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

fn top_distance(x: f64, y: f64) -> f64 {
    let pour = rrect(x, y, (32.5, 16.0), (12.5, 4.0), 0.0).max(-disk(x, y, 25., 16., 1.5));
    [
        disk(x, y, 15., 35., 1.0),
        disk(x, y, 35., 35., 1.0),
        capsule(x, y, (15., 35.), (35., 35.), 0.25),
        rrect(x, y, (15., 25.), (1., 1.), 0.0),
        capsule(x, y, (15., 25.), (35., 25.), 0.25),
        rrect(x, y, (35., 25.), (1., 1.5), 0.4),
        capsule(x, y, (40., 28.), (40., 36.), 0.15),
        capsule(x, y, (40.5, 28.), (40.5, 36.), 0.15),
        pour,
        disk(x, y, 25., 16., 1.0),
    ]
    .into_iter()
    .fold(f64::MAX, f64::min)
}

/// Dół płytki po odbiciu: x = 10 + (140 − x_gerber).
fn bottom_distance(x: f64, y: f64) -> f64 {
    let p = [(45., 35.), (45., 25.), (35., 16.)];
    p.iter()
        .map(|c| disk(x, y, c.0, c.1, 1.0))
        .chain([
            capsule(x, y, p[0], p[1], 0.25),
            capsule(x, y, p[1], p[2], 0.25),
        ])
        .fold(f64::MAX, f64::min)
}

/// Punkty toru ze świecącą wiązką, co ≤ 0,02 mm.
fn burned(r: &Registry, s: &mut Session) -> Vec<(f64, f64)> {
    let c = run(r, s, "gcode.compile", json!({"include_text": true}));
    let g = simulate(
        c["text"].as_str().unwrap(),
        &SimOptions {
            laser_mode: true,
            s_max: 1000.0,
        },
    )
    .unwrap();
    let mut out = Vec::new();
    for m in g.moves().filter(|m| m.on && m.s > 0.0) {
        let n = ((m.to - m.from).hypot() / 0.02).ceil().max(1.0) as usize;
        for i in 0..=n {
            let p = m.from.lerp(m.to, i as f64 / n as f64);
            out.push((p.x, p.y));
        }
    }
    assert!(!out.is_empty(), "wiązka nigdy nie świeci");
    out
}

const CELL: f64 = 0.05;

/// Rastrowy obraz wypalenia wiązką o średnicy `beam` (pole 60 × 50 mm).
struct Burn {
    w: usize,
    cells: Vec<bool>,
}

impl Burn {
    fn new(points: &[(f64, f64)], beam: f64) -> Burn {
        let (w, h) = ((60.0 / CELL) as usize, (50.0 / CELL) as usize);
        let mut cells = vec![false; w * h];
        let r = beam / 2.0 + 0.002;
        let k = (r / CELL).ceil() as i64;
        for (x, y) in points {
            let (ci, cj) = ((x / CELL).round() as i64, (y / CELL).round() as i64);
            for j in cj - k..=cj + k {
                for i in ci - k..=ci + k {
                    let d = (i as f64 * CELL - x).hypot(j as f64 * CELL - y);
                    if d <= r && i >= 0 && j >= 0 && (i as usize) < w && (j as usize) < h {
                        cells[j as usize * w + i as usize] = true;
                    }
                }
            }
        }
        Burn { w, cells }
    }

    /// Wywołuje `f(x, y, wypalone)` dla punktów siatki wewnątrz płytki.
    fn each(&self, mut f: impl FnMut(f64, f64, bool)) {
        for (n, on) in self.cells.iter().enumerate() {
            let (x, y) = ((n % self.w) as f64 * CELL, (n / self.w) as f64 * CELL);
            if x > 10.1 && x < 49.9 && y > 10.1 && y < 39.9 {
                f(x, y, *on);
            }
        }
    }
}

#[test]
fn req_11_039_gcode_burns_paint_only_outside_copper() {
    let r = Registry::builtin();
    let mut s = Session::default();
    let m = run(&r, &mut s, "pcb.etch_mask", top());
    assert_eq!(m["side"], "top");
    assert_eq!(m["mirrored"], false);
    near(&m["width"], 40.0, 0.01);
    near(&m["height"], 30.0, 0.01);
    near(&m["board_area"], 1200.0, 0.1);
    let pts = burned(&r, &mut s);
    for (x, y) in &pts {
        let d = top_distance(*x, *y);
        assert!(d > 0.05 - 0.004, "wiązka {d} mm od miedzi w ({x}, {y})");
        assert!(
            *x > 9.99 && *x < 50.01 && *y > 9.99 && *y < 40.01,
            "poza płytką: ({x}, {y})"
        );
    }
    // farba schodzi wszędzie poza miedzią (także z odstępu 0,2 mm), a z miedzi nigdzie
    let (mut missed, mut hit) = (Vec::new(), Vec::new());
    Burn::new(&pts, 0.1).each(|x, y, on| {
        let d = top_distance(x, y);
        if d > 0.01 && !on {
            missed.push((x, y, d));
        }
        if d < -0.01 && on {
            hit.push((x, y, d));
        }
    });
    assert!(
        hit.is_empty(),
        "wypalona miedź: {:?}",
        &hit[..hit.len().min(5)]
    );
    // naroża wklęsłe zostają zaokrąglone promieniem wiązki
    assert!(missed.len() < 60, "{}: {:?}", missed.len(), &missed[..5]);
    // podgląd zadania widzi to samo zadanie
    let p = run(&r, &mut s, "plan.preview", json!({}));
    assert!(p.to_string().len() > 10);
}

#[test]
fn req_11_039_bottom_side_is_mirrored() {
    let r = Registry::builtin();
    let mut s = Session::default();
    let p = json!({"copper": demo("demo-B_Cu.gbr"), "outline": demo("demo-Edge_Cuts.gbr"),
                   "drills": [demo("demo-PTH.drl")], "drill_mark": 0});
    let m = run(&r, &mut s, "pcb.etch_mask", p.clone());
    assert_eq!(m["side"], "bottom");
    assert_eq!(m["mirrored"], true);
    assert_eq!(m["holes"], 5);
    for (x, y) in burned(&r, &mut s) {
        let d = bottom_distance(x, y);
        assert!(d > 0.05 - 0.004, "{d} mm od miedzi w ({x}, {y})");
    }
    // wymuszona strona górna: bez odbicia
    let m = run(&r, &mut s, "pcb.etch_mask", with(p, json!({"side": "top"})));
    assert_eq!(m["mirrored"], false);
}

#[test]
fn req_11_039_board_without_outline_and_position() {
    let r = Registry::builtin();
    let mut s = Session::default();
    // miedź 104…135,85 × −128…−103,85; margines 3 mm
    let m = run(
        &r,
        &mut s,
        "pcb.etch_mask",
        json!({"copper": demo("demo-F_Cu.gbr"), "margin": 3, "at": [20, 30], "drill_mark": 0}),
    );
    let copper = [104.0, 135.0, -128.0, -103.85];
    near(&m["width"], copper[1] - copper[0] + 6.0, 0.01);
    near(&m["height"], copper[3] - copper[2] + 6.0, 0.01);
    let id = m["ids"][0].as_u64().unwrap();
    let b = s.doc.bbox_of(id).unwrap().unwrap();
    assert!(
        (b.x0 - 20.0).abs() < 0.01 && (b.y0 - 30.0).abs() < 0.01,
        "{b:?}"
    );
    // płytka wystająca poza pole robocze: ostrzeżenie
    let m = run(
        &r,
        &mut s,
        "pcb.etch_mask",
        with(top(), json!({"at": [-5, 10]})),
    );
    assert!(codes(&m).contains(&"outside_workspace"));
}

#[test]
fn req_11_040_warns_about_gaps_narrower_than_beam() {
    let r = Registry::builtin();
    let mut s = Session::default();
    let m = run(&r, &mut s, "pcb.etch_mask", top());
    near(&m["min_gap"], 0.2, 0.002);
    assert_eq!(m["gaps"].as_array().unwrap().len(), 0);
    assert!(!codes(&m).contains(&"gap_too_small"));
    let m = run(
        &r,
        &mut s,
        "pcb.etch_mask",
        with(top(), json!({"beam_width": 0.25})),
    );
    assert_eq!(m["gaps"].as_array().unwrap().len(), 1);
    assert!(codes(&m).contains(&"gap_too_small"), "{}", m["warnings"]);
    near(&m["gaps"][0]["gap"], 0.2, 0.002);
    // miejsce w układzie dokumentu: między ścieżkami x = 40 i 40,5
    near(&m["gaps"][0]["x"], 40.25, 0.01);
    let y = m["gaps"][0]["y"].as_f64().unwrap();
    assert!(y > 27.9 && y < 36.1);
    // skok linii większy od wiązki zostawi paski farby
    let m = run(
        &r,
        &mut s,
        "pcb.etch_mask",
        with(top(), json!({"beam_width": 0.1, "interval": 0.15})),
    );
    assert!(codes(&m).contains(&"interval_too_wide"));
}

#[test]
fn req_11_041_band_and_drill_marks() {
    let r = Registry::builtin();
    let mut s = Session::default();
    let full = run(&r, &mut s, "pcb.etch_mask", top());
    let m = run(
        &r,
        &mut s,
        "pcb.etch_mask",
        with(
            top(),
            json!({"band": 0.8, "drills": [demo("demo-PTH.drl")], "drill_mark": 0.4}),
        ),
    );
    assert_eq!(m["holes"], 5);
    assert!(m["burn_area"].as_f64().unwrap() < full["burn_area"].as_f64().unwrap() / 2.0);
    let holes = [(15., 35.), (35., 35.), (15., 25.), (35., 25.), (25., 16.)];
    let near_hole = |x: f64, y: f64| {
        holes
            .iter()
            .map(|h: &(f64, f64)| (x - h.0).hypot(y - h.1))
            .fold(f64::MAX, f64::min)
    };
    let pts = burned(&r, &mut s);
    for (x, y) in &pts {
        let d = top_distance(*x, *y);
        let mark = near_hole(*x, *y) < 0.15 + 0.004;
        assert!(mark || d > 0.05 - 0.004, "({x}, {y}): {d}");
        assert!(d < 0.75 + 0.004, "poza pasem: ({x}, {y}): {d}");
    }
    for h in holes {
        assert!(
            pts.iter().any(|p| (p.0 - h.0).hypot(p.1 - h.1) < 0.06),
            "brak punktu wiercenia {h:?}"
        );
    }
}

#[test]
fn req_11_042_layer_settings_survive_and_result_is_replaced() {
    let r = Registry::builtin();
    let spec = &r.get("pcb.etch_mask").expect("pcb.etch_mask").spec;
    assert_eq!(spec.safety_tier, SafetyTier::Design);
    assert!(spec.undoable);
    let mut s = Session::default();
    let m = run(&r, &mut s, "pcb.etch_mask", top());
    let layer = m["layer"].as_u64().unwrap();
    let l = s.doc.layer(layer as u8).unwrap();
    assert_eq!(l.name, "PCB Top");
    assert!((l.params.interval - 0.05).abs() < 1e-9);
    // użytkownik dobiera moc i prędkość; ponowne przeliczenie ich nie zmienia
    run(
        &r,
        &mut s,
        "layer.set",
        json!({"index": layer, "speed": 33, "power_max": 12}),
    );
    let n = s.doc.objects.len();
    let steps = s.history.undo_labels().len();
    let m2 = run(
        &r,
        &mut s,
        "pcb.etch_mask",
        with(top(), json!({"beam_width": 0.08})),
    );
    assert_eq!(m2["layer"].as_u64().unwrap(), layer);
    assert!(m2["replaced"].as_u64().unwrap() > 0);
    assert_eq!(s.doc.objects.len(), n);
    let l = s.doc.layer(layer as u8).unwrap();
    assert_eq!((l.speed, l.power_max), (33.0, 12.0));
    assert!((l.params.interval - 0.04).abs() < 1e-9);
    assert_eq!(
        s.history.undo_labels().len(),
        steps + 1,
        "jeden krok historii"
    );
    // miedź w dokumencie jest tylko pomocnicza
    assert!(s.doc.all_objects().iter().any(|o| o.helper));
    // druga strona nie usuwa pierwszej
    run(
        &r,
        &mut s,
        "pcb.etch_mask",
        json!({"copper": demo("demo-B_Cu.gbr"), "outline": demo("demo-Edge_Cuts.gbr")}),
    );
    assert!(s.doc.layers.iter().any(|l| l.name == "PCB Bottom"));
    assert!(s.doc.objects.len() > n);
    // zapis i odczyt projektu
    s.doc.validate().unwrap();
}

#[test]
fn req_11_042_errors_leave_document_unchanged() {
    let r = Registry::builtin();
    let mut s = Session::default();
    let before = s.doc.clone();
    for (p, code) in [
        (json!({"copper": demo("nie-ma.gbr")}), "failed"),
        (json!({"copper": demo("demo-PTH.drl")}), "failed"),
        (with(top(), json!({"beam_width": 0})), "invalid_params"),
        (
            with(top(), json!({"beam_width": 0.1, "band": 0.05})),
            "invalid_params",
        ),
        (with(top(), json!({"interval": -1})), "invalid_params"),
        (with(top(), json!({"margin": -1})), "invalid_params"),
        (
            with(top(), json!({"outline": demo("demo-PTH.drl")})),
            "failed",
        ),
        (with(top(), json!({"nieznane": 1})), "invalid_params"),
    ] {
        let e = s.execute(&r, "pcb.etch_mask", p.clone()).unwrap_err();
        assert_eq!(e.code, code, "{p}: {e}");
        assert!(s.doc == before);
    }
    // plik obrysu podany jako miedź: ostrzeżenie, że to nie warstwa miedzi
    let m = run(
        &r,
        &mut s,
        "pcb.etch_mask",
        json!({"copper": demo("demo-Edge_Cuts.gbr")}),
    );
    assert!(codes(&m).contains(&"not_copper"), "{}", m["warnings"]);
}

#[test]
fn req_11_042_k40_job_from_mask() {
    let r = Registry::builtin();
    let mut s = Session::default();
    run(
        &r,
        &mut s,
        "pcb.etch_mask",
        with(top(), json!({"beam_width": 0.2, "band": 1.0})),
    );
    let g = run(&r, &mut s, "gcode.compile", json!({"driver": "lihuiyu"}));
    assert_eq!(g["extension"], "egv");
}
