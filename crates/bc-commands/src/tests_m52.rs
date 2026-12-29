//! Print & Cut i materiał na stole (M5.2, ADR 0023): korekta zadania porównana z zadanym
//! obrotem, skalą i skosem oraz obrazy stołu ze znanym położeniem arkusza.

use std::time::{Duration, Instant};

use bc_camera::frame::Frame;
use bc_geom::{Affine, Point};
use serde_json::{json, Value};

use crate::prefs::PrefStore;
use crate::{Registry, SafetyTier, Session, Workbench};

use crate::tests_m51::common::{marks, Eye, Mark, Pose, P2};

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
        let dir = std::env::temp_dir().join(format!("bc-m52-{name}-{}", std::process::id()));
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

    /// Projekt: prostokąt 60 × 40 mm w (100, 80).
    fn with_art(name: &str) -> T {
        let mut t = T::new(name);
        t.run(
            "shape.rect",
            json!({"x": 100, "y": 80, "w": 60, "h": 40, "layer": 0}),
        );
        t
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

    fn connect(&mut self) {
        self.run(
            "machine.profile_save",
            json!({"profile": {"name": "Szybki", "transport": {"kind": "emulator", "variant": "grbl11"},
                   "pointer_offset": [4, -2], "pointer_on": "M8", "pointer_off": "M9"}}),
        );
        self.run("machine.connect", json!({"name": "Szybki"}));
    }

    fn wait_at(&mut self, at: P2) {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let s = self.run("machine.status", json!({}));
            let h: Option<P2> = serde_json::from_value(s["head"].clone()).unwrap();
            let there = h.is_some_and(|h| (h[0] - at[0]).hypot(h[1] - at[1]) < 0.01);
            if s["state"]["state"] == "idle" && there {
                return;
            }
            assert!(Instant::now() < end, "głowica nie dojechała do {at:?}: {s}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn stand(&mut self, at: P2) {
        self.run("device.move_to", json!({"x": at[0], "y": at[1]}));
        self.wait_at(at);
    }

    /// Kamera plikowa z tą klatką.
    fn show(&mut self, f: &Frame) {
        let p = self.path("k.png");
        std::fs::write(&p, f.png().unwrap()).unwrap();
        if self.run("camera.list", json!({}))["cameras"] == json!([]) {
            self.run(
                "camera.save",
                json!({"name": "k", "source": {"kind": "file", "path": p}}),
            );
        }
    }

    /// Wyrównanie z dokładnie policzonych punktów.
    fn align(&mut self, eye: &Eye, pose: &Pose, center: P2, spread: f64) {
        let points: Vec<Value> = [
            [-1.0, -1.0],
            [1.0, -1.0],
            [1.0, 1.0],
            [-1.0, 1.0],
            [0.2, 0.3],
        ]
        .iter()
        .map(|k| {
            let p = [k[0] * spread, k[1] * spread * 0.7];
            json!({"px": eye.plane(pose, p), "mm": [p[0] + center[0], p[1] + center[1]]})
        })
        .collect();
        self.run("camera.align", json!({"size": eye.size, "points": points}));
    }

    fn marks(&mut self) -> Vec<(u64, P2)> {
        self.run("pnc.status", json!({}))["marks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                let at = serde_json::from_value(m["design"].clone()).unwrap();
                (m["mark"].as_u64().unwrap(), at)
            })
            .collect()
    }

    fn matrix(&mut self) -> Affine {
        let s = self.run("pnc.status", json!({}));
        Affine::new(serde_json::from_value(s["active"]["matrix"].clone()).unwrap())
    }

    fn job_box(&mut self) -> [f64; 4] {
        serde_json::from_value(self.run("plan.job", json!({}))["bbox"].clone()).unwrap()
    }
}

/// Wydruk obrócony, przesunięty, rozciągnięty i skośny.
fn print_out() -> Affine {
    Affine::translate((31.0, -14.0))
        * Affine::rotate(7f64.to_radians())
        * Affine::new([1.0, 0.0, 0.02, 1.0, 0.0, 0.0])
        * Affine::scale_non_uniform(1.012, 0.991)
}

fn hit(m: Affine, p: P2) -> P2 {
    let q = m * Point::new(p[0], p[1]);
    [q.x, q.y]
}

const ART: [P2; 4] = [[100.0, 80.0], [160.0, 80.0], [160.0, 120.0], [100.0, 120.0]];

fn same(a: Affine, b: Affine, tol: f64) {
    for p in ART {
        let (x, y) = (hit(a, p), hit(b, p));
        let e = (x[0] - y[0]).hypot(x[1] - y[1]);
        assert!(e < tol, "{p:?}: {e} mm\n{a:?}\n{b:?}");
    }
}

fn box_of(m: Affine) -> [f64; 4] {
    let c = ART.map(|p| hit(m, p));
    let f = |i: usize, g: fn(f64, f64) -> f64| c.iter().map(|p| p[i]).reduce(g).unwrap();
    [
        f(0, f64::min),
        f(1, f64::min),
        f(0, f64::max),
        f(1, f64::max),
    ]
}

fn near(a: [f64; 4], b: [f64; 4], tol: f64) {
    assert!(
        a.iter().zip(&b).all(|(x, y)| (x - y).abs() < tol),
        "{a:?} {b:?}"
    );
}

#[test]
fn req_11_013_correction_reaches_plan_preview_and_export() {
    let mut t = T::with_art("affine");
    let before = t.job_box();
    near(before, [100.0, 80.0, 160.0, 120.0], 1e-6);
    t.run("pnc.marks_add", json!({"kind": "cross", "count": 4}));
    // znaczniki nie są wypalane
    near(t.job_box(), before, 1e-9);
    let m = print_out();
    let marks = t.marks();
    assert_eq!(marks.len(), 4);
    for (i, (id, at)) in marks.iter().take(3).enumerate() {
        let e = t.err("pnc.apply", json!({"mode": "affine"}));
        assert!(e.contains(&format!("zmierzono {i} ")), "{e}");
        t.run(
            "pnc.measure",
            json!({"mark": id, "from": "point", "at": hit(m, *at)}),
        );
    }
    // trzy znaczniki dają skos i skalę, ale nie błąd
    let s = t.run("pnc.apply", json!({}));
    same(t.matrix(), m, 1e-6);
    assert_eq!(s["active"]["max"], Value::Null);
    assert!(s["active"]["warnings"].to_string().contains("few_points"));
    let (id, at) = marks[3];
    let e: P2 = serde_json::from_value(s["marks"][3]["expected"].clone()).unwrap();
    assert!((e[0] - hit(m, at)[0]).abs() < 1e-6);
    t.run(
        "pnc.measure",
        json!({"mark": id, "from": "point", "at": hit(m, at)}),
    );
    let s = t.run("pnc.apply", json!({}));
    assert!(s["active"]["max"].as_f64().unwrap() < 1e-6);
    assert!((s["active"]["rotation"].as_f64().unwrap() - 7.0).abs() < 1e-6);
    let (c, to) = ([130.0, 100.0], hit(m, [130.0, 100.0]));
    let moved: P2 = serde_json::from_value(s["active"]["moved"].clone()).unwrap();
    assert!((moved[0] - (to[0] - c[0])).abs() < 1e-6 && (moved[1] - (to[1] - c[1])).abs() < 1e-6);
    // plan, podgląd i plik maszyny mają to samo miejsce, a projekt się nie zmienił
    let want = box_of(m);
    let job = t.run("plan.job", json!({}));
    near(
        serde_json::from_value(job["bbox"].clone()).unwrap(),
        want,
        1e-6,
    );
    assert!(job["warnings"].to_string().contains("position_correction"));
    let out = t.path("a.gcode");
    t.run("gcode.export", json!({"path": out}));
    let text = std::fs::read_to_string(&out).unwrap();
    // tryb ruchu obowiązuje do następnego G
    let mut burning = false;
    let cuts: Vec<&str> = text
        .lines()
        .filter(|l| {
            if l.starts_with('G') {
                burning = l.starts_with("G1");
            }
            burning
        })
        .collect();
    let axis = |c: char| -> Vec<f64> {
        cuts.iter()
            .flat_map(|l| l.split_whitespace())
            .filter_map(|w| w.strip_prefix(c))
            .map(|v| v.parse().unwrap())
            .collect()
    };
    let (x, y) = (axis('X'), axis('Y'));
    let f = |v: &[f64], g: fn(f64, f64) -> f64| v.iter().copied().reduce(g).unwrap();
    near(
        [
            f(&x, f64::min),
            f(&y, f64::min),
            f(&x, f64::max),
            f(&y, f64::max),
        ],
        want,
        0.002,
    );
    let o = &t.w.active().doc.objects[0];
    let b = bc_geom::bbox(&(o.affine() * o.local_path().unwrap())).unwrap();
    near([b.x0, b.y0, b.x1, b.y1], before, 1e-9);
    t.run("pnc.clear", json!({}));
    near(t.job_box(), before, 1e-9);
    assert!(!t.run("plan.job", json!({}))["warnings"]
        .to_string()
        .contains("position_correction"));
}

#[test]
fn req_11_013_images_follow_the_correction() {
    let mut t = T::new("image");
    let png = bc_image::encode(&[0u8; 400], 20, 20, 25.4, bc_image::OutFormat::Png).unwrap();
    let p = t.path("a.png");
    std::fs::write(&p, png).unwrap();
    t.run(
        "image.place",
        json!({"path": p, "x": 100, "y": 80, "width": 60, "height": 40}),
    );
    let corners = |t: &mut T| -> [P2; 4] {
        let v = t.run("plan.preview", json!({}));
        serde_json::from_value(v["images"][0]["corners"].clone()).unwrap()
    };
    let before = t.job_box();
    corners(&mut t);
    let m = Affine::translate((12.0, 5.0)) * Affine::rotate(20f64.to_radians());
    t.w.active_mut().pnc.active = Some(crate::pnc::Registration {
        matrix: m,
        origin: crate::pnc::Origin::Marks,
        points: 2,
        error: None,
    });
    let after = t.job_box();
    let want = box_of(m);
    // linie skanowania mają skończony odstęp
    assert!(
        (after[1] - want[1]).abs() < 0.5 && (after[3] - want[3]).abs() < 0.5,
        "{after:?} {want:?} {before:?}"
    );
    let c = corners(&mut t);
    let mid = [(c[0][0] + c[2][0]) / 2.0, (c[0][1] + c[2][1]) / 2.0];
    let w = hit(m, [130.0, 100.0]);
    assert!((mid[0] - w[0]).hypot(mid[1] - w[1]) < 0.5, "{mid:?} {w:?}");
}

#[test]
fn req_11_012_two_marks_measured_by_head() {
    let mut t = T::with_art("head");
    t.connect();
    t.run(
        "pnc.marks_add",
        json!({"kind": "cross", "count": 2, "size": 8, "margin": 4}),
    );
    let marks = t.marks();
    let d = [marks[1].1[0] - marks[0].1[0], marks[1].1[1] - marks[0].1[1]];
    assert!(d[0] > 60.0 && d[1] > 40.0, "{marks:?}");
    let m = Affine::translate((40.0, 36.0)) * Affine::rotate(-9f64.to_radians());
    t.stand(hit(m, marks[0].1));
    let s = t.run("pnc.measure", json!({"mark": marks[0].0, "from": "head"}));
    assert_eq!(s["marks"][0]["via"], "head");
    // po pierwszym pomiarze program zna przesunięcie i podjeżdża blisko drugiego
    let g = t.run("pnc.go", json!({"mark": marks[1].0}));
    let to: P2 = serde_json::from_value(json!([g["x"], g["y"]])).unwrap();
    t.wait_at(to);
    let want = hit(m, marks[1].1);
    assert!((to[0] - want[0]).hypot(to[1] - want[1]) < 20.0);
    t.stand(want);
    t.run("pnc.measure", json!({"mark": marks[1].0, "from": "head"}));
    let s = t.run("pnc.apply", json!({}));
    same(t.matrix(), m, 0.01);
    assert!((s["active"]["rotation"].as_f64().unwrap() + 9.0).abs() < 0.01);
    assert!(s["active"]["max"].as_f64().unwrap() < 0.01);
    // laser jedzie tam, gdzie zaznaczenie zostanie wypalone
    let art = t.w.active().doc.objects[0].id;
    t.w.active_mut().selection = vec![art];
    let g = t.run("device.move_to_selection", json!({}));
    let c = hit(m, [130.0, 100.0]);
    assert!((g["x"].as_f64().unwrap() - c[0]).abs() < 0.01, "{g} {c:?}");
    t.wait_at(serde_json::from_value(json!([g["x"], g["y"]])).unwrap());
    // ramka idzie po skorygowanym konturze
    let n = t.run("device.frame", json!({"kind": "contour"}))["points"].as_u64();
    assert!(n.unwrap() >= 4);
    // inny start: zadanie nie rusza w złym miejscu, tylko mówi dlaczego
    t.w.active_mut().doc.start.from = bc_doc::StartFrom::Current;
    let e = t.err("plan.job", json!({}));
    assert!(e.contains("współrzędnych bezwzględnych"), "{e}");
    let s = t.run("pnc.status", json!({}));
    assert!(s["active"]["warnings"].to_string().contains("start"));
    // nowy projekt nie dziedziczy korekty
    t.run("document.new", json!({}));
    assert_eq!(t.run("pnc.status", json!({}))["active"], Value::Null);
}

#[test]
fn req_11_015_red_pointer_offset_is_used() {
    let mut t = T::with_art("pointer");
    t.connect();
    t.run("pnc.marks_add", json!({"kind": "dot", "count": 2}));
    let marks = t.marks();
    t.run("pnc.pointer", json!({"on": true}));
    for (id, at) in &marks {
        // punkt świeci 4 mm w prawo i 2 mm w dół od wiązki
        t.stand([at[0] + 10.0 - 4.0, at[1] + 5.0 + 2.0]);
        t.run("pnc.measure", json!({"mark": id, "from": "pointer"}));
    }
    t.run("pnc.pointer", json!({"on": false}));
    t.run("pnc.apply", json!({}));
    same(t.matrix(), Affine::translate((10.0, 5.0)), 1e-3);
    // podjazd punktem: głowica staje obok, a punkt trafia w znacznik
    let g = t.run("pnc.go", json!({"mark": marks[0].0, "pointer": true}));
    let to: P2 = serde_json::from_value(json!([g["x"], g["y"]])).unwrap();
    assert!((to[0] - (marks[0].1[0] + 6.0)).abs() < 1e-3, "{g}");
    assert!((to[1] - (marks[0].1[1] + 7.0)).abs() < 1e-3, "{g}");
    t.wait_at(to);
    // zmiana ustawień punktu działa bez ponownego łączenia
    t.run(
        "machine.profile_save",
        json!({"profile": {"name": "Szybki", "transport": {"kind": "emulator", "variant": "grbl11"},
               "pointer_offset": [0, 7]}}),
    );
    let g = t.run("pnc.go", json!({"mark": marks[0].0, "pointer": true}));
    assert!(
        (g["y"].as_f64().unwrap() - (marks[0].1[1] - 2.0)).abs() < 1e-3,
        "{g}"
    );
    assert!(t.err("pnc.pointer", json!({"on": true})).contains("profil"));
    for id in ["pnc.go", "pnc.pointer"] {
        let c = &t.r.get(id).unwrap().spec;
        assert!(c.requires_device && c.safety_tier == SafetyTier::Motion);
    }
}

#[test]
fn req_11_012_bad_measurements_are_refused() {
    let mut t = T::with_art("bad");
    assert!(t.err("pnc.detect", json!({})).contains("nie ma znaczników"));
    t.run("pnc.marks_add", json!({"kind": "cross", "count": 3}));
    let m = t.marks();
    assert!(t
        .err("pnc.measure", json!({"mark": m[0].0, "from": "head"}))
        .contains("urządzenia"));
    assert!(t
        .err("pnc.measure", json!({"mark": m[0].0, "from": "point"}))
        .contains("at"));
    assert!(t
        .err(
            "pnc.measure",
            json!({"mark": 1, "from": "point", "at": [1, 2]})
        )
        .contains("nie jest znacznikiem"));
    let put = |t: &mut T, i: usize, at: P2| {
        t.run(
            "pnc.measure",
            json!({"mark": m[i].0, "from": "point", "at": at}),
        );
    };
    // zamienione dwa znaczniki: lustrzane odbicie
    put(&mut t, 0, m[0].1);
    put(&mut t, 1, m[2].1);
    put(&mut t, 2, m[1].1);
    assert!(t.err("pnc.apply", json!({})).contains("kolejności"));
    // skala dwukrotna to pomyłka, a nie rozciągnięty papier
    for (i, k) in m.iter().enumerate() {
        put(&mut t, i, [k.1[0] * 2.0, k.1[1] * 2.0]);
    }
    assert!(t.err("pnc.apply", json!({})).contains("nieprawdopodobny"));
    assert_eq!(t.run("pnc.status", json!({}))["active"], Value::Null);
    t.run("pnc.forget", json!({"mark": m[0].0}));
    let s = t.run("pnc.forget", json!({}));
    assert!(s["marks"][1]["measured"].is_null());
}

#[test]
fn req_11_012_own_marks_and_printable_file() {
    let mut t = T::with_art("own");
    let id = t.run(
        "shape.ellipse",
        json!({"cx": 90, "cy": 70, "rx": 3, "ry": 3, "layer": 0}),
    )["id"]
        .clone();
    let wide = t.job_box();
    t.run("pnc.mark_use", json!({"ids": [id]}));
    let m = t.marks();
    assert_eq!(m.len(), 1);
    assert!((m[0].1[0] - 90.0).abs() < 1e-6 && (m[0].1[1] - 70.0).abs() < 1e-6);
    assert!(t.job_box()[0] > wide[0] + 5.0, "znacznik nie jest wypalany");
    t.run("pnc.mark_use", json!({"ids": [id], "on": false}));
    assert!(t.marks().is_empty());
    near(t.job_box(), wide, 1e-9);
    // plik do druku: cztery czarne znaczniki na stronie wielkości stołu
    t.run("pnc.marks_add", json!({}));
    assert_eq!(t.marks().len(), 4);
    let p = t.path("znaczniki.svg");
    let r = t.run("pnc.marks_save", json!({"path": p}));
    assert_eq!(r["marks"], 4);
    let svg = std::fs::read_to_string(&p).unwrap();
    assert!(svg.contains("width=\"400mm\"") && svg.matches("fill=\"#000\"").count() == 4);
    // ponowne dodanie zastępuje znaczniki
    t.run("pnc.marks_add", json!({"count": 2}));
    assert_eq!(t.marks().len(), 2);
    t.run("edit.undo", json!({}));
    assert_eq!(t.marks().len(), 4);
}

/// Kamera nad środkiem stołu 400 × 400 mm.
fn above() -> (Eye, Pose) {
    (
        Eye {
            size: [1600, 1200],
            f: 1500.0,
            c: [805.0, 596.0],
            fisheye: false,
            k: [0.0, 0.0],
        },
        Pose {
            rx: 180.0 - 6.0,
            ry: 4.0,
            rz: 3.0,
            t: [0.0, 0.0, 420.0],
        },
    )
}

const MID: P2 = [150.0, 120.0];

/// Zdjęcie stołu, na którym leży wydruk przekształcony przez `m`.
fn photo(m: Affine, print: impl Fn(P2) -> bool) -> Frame {
    let (eye, pose) = above();
    let back = m.inverse();
    eye.shoot(&pose, |p| {
        if print(hit(back, [p[0] + MID[0], p[1] + MID[1]])) {
            [35.0; 3]
        } else {
            [205.0; 3]
        }
    })
}

#[test]
fn req_11_014_req_12_025_camera_finds_printed_marks() {
    let m = Affine::translate((25.0, -9.0)) * Affine::rotate(6f64.to_radians());
    for kind in ["tag", "cross", "dot"] {
        let mut t = T::with_art(&format!("cam-{kind}"));
        t.run(
            "pnc.marks_add",
            json!({"kind": kind, "count": 4, "size": 12}),
        );
        assert!(t.err("pnc.detect", json!({})).contains("wyrównana"));
        let at: Vec<P2> = t.marks().iter().map(|m| m.1).collect();
        let tag = marks(
            at.iter()
                .enumerate()
                .map(|(id, p)| Mark {
                    family: "36h11",
                    id,
                    at: [p[0] - 6.0, -p[1] - 6.0],
                    side: 12.0,
                })
                .collect(),
            false,
        );
        let f = photo(m, |p| {
            // rysunek obok znaczników nie może ich udawać
            let frame = (p[0] - 130.0).abs().max((p[1] - 100.0).abs() * 1.5);
            (frame > 29.0 && frame < 30.0)
                || match kind {
                    "tag" => tag([p[0], -p[1]])[0] < 100.0,
                    "cross" => at.iter().any(|a| {
                        let (x, y) = ((p[0] - a[0]).abs(), (p[1] - a[1]).abs());
                        x.max(y) < 6.0 && x.min(y) < 0.4
                    }),
                    _ => at.iter().any(|a| (p[0] - a[0]).hypot(p[1] - a[1]) < 6.0),
                }
        });
        t.show(&f);
        let (eye, pose) = above();
        t.align(&eye, &pose, MID, 130.0);
        let r = t.run("pnc.detect", json!({}));
        assert_eq!(r["found"].as_array().unwrap().len(), 4, "{kind}: {r}");
        assert_eq!(r["missing"], json!([]));
        // numery rozstrzygają o kolejności, a cztery jednakowe rogi nie
        assert_eq!(r["ambiguous"], kind != "tag", "{kind}");
        let s = t.run("pnc.apply", json!({}));
        assert!(s["active"]["max"].as_f64().unwrap() < 0.15, "{kind}: {s}");
        same(t.matrix(), m, 0.2);
        // obraz spod projektu daje ten sam wynik bez nowego zdjęcia
        t.run("camera.overlay_update", json!({}));
        let r = t.run("pnc.detect", json!({"source": "overlay"}));
        assert_eq!(r["found"].as_array().unwrap().len(), 4, "{kind}");
        t.show(&photo(m, |_| false));
        let e = t.err("pnc.detect", json!({}));
        assert!(e.contains("0 z 4"), "{kind}: {e}");
    }
}

/// Zdjęcie jasnego arkusza na ciemnym stole.
fn sheet(m: Affine, shape: impl Fn(P2) -> bool) -> Frame {
    let (eye, pose) = above();
    let back = m.inverse();
    eye.shoot(&pose, |p| {
        if shape(hit(back, [p[0] + MID[0], p[1] + MID[1]])) {
            [190.0, 160.0, 120.0]
        } else {
            [45.0; 3]
        }
    })
}

fn within(p: P2, b: [f64; 4]) -> bool {
    p[0] > b[0] && p[1] > b[1] && p[0] < b[2] && p[1] < b[3]
}

#[test]
fn req_12_024_req_12_026_material_on_the_bed() {
    let mut t = T::with_art("stock");
    let (eye, pose) = above();
    // resztka 120 × 80 z wyciętym otworem 20 × 20
    let shape =
        |p: P2| within(p, [80.0, 60.0, 200.0, 140.0]) && !within(p, [170.0, 100.0, 190.0, 120.0]);
    t.show(&sheet(Affine::IDENTITY, shape));
    assert!(t.err("stock.detect", json!({})).contains("wyrównana"));
    t.align(&eye, &pose, MID, 130.0);
    for id in ["stock.add", "stock.check", "stock.reference"] {
        assert!(t.err(id, json!({})).contains("stock.detect"), "{id}");
    }
    let r = t.run("stock.detect", json!({}));
    let k = &r["sheets"][0];
    assert_eq!(r["sheets"].as_array().unwrap().len(), 1);
    assert_eq!(k["holes"].as_array().unwrap().len(), 1);
    assert!((k["area"].as_f64().unwrap() - 9200.0).abs() < 60.0, "{k}");
    let c: [P2; 4] = serde_json::from_value(k["rect"]["corners"].clone()).unwrap();
    assert!(
        (c[0][0] - 80.0).abs() < 0.3 && (c[0][1] - 60.0).abs() < 0.3,
        "{c:?}"
    );
    // projekt mieści się obok otworu, a drugi prostokąt w niego wchodzi
    assert_eq!(t.run("stock.check", json!({}))["fits"], true);
    let id = t.run(
        "shape.rect",
        json!({"x": 165, "y": 90, "w": 20, "h": 20, "layer": 0}),
    )["id"]
        .clone();
    let r = t.run("stock.check", json!({}));
    assert_eq!((&r["fits"], &r["outside"]), (&json!(false), &json!([id])));
    t.run("object.delete", json!({"ids": [id]}));
    // obrys jest pomocniczy: laser go nie wypala
    let before = t.job_box();
    let ids = t.run("stock.add", json!({}))["ids"].clone();
    assert_eq!(ids.as_array().unwrap().len(), 1);
    near(t.job_box(), before, 1e-9);
    t.run("edit.undo", json!({}));
    // arkusz się przesunął i obrócił: zadanie idzie za nim
    t.run("stock.reference", json!({}));
    let m = Affine::translate((38.0, -18.0)) * Affine::rotate(8f64.to_radians());
    t.show(&sheet(m, shape));
    let r = t.run("stock.follow", json!({"to": "reference"}));
    assert_eq!(r["status"]["active"]["origin"], "material");
    // prostokąt pasuje też po obrocie o 180°, ale wycięte miejsce to rozstrzyga
    assert_eq!(r["ambiguous"], false);
    same(t.matrix(), m, 0.4);
    near(t.job_box(), box_of(m), 0.4);
    assert_eq!(t.run("stock.check", json!({}))["fits"], true);
    // zapamiętanie przy czynnej korekcie niczego nie przesuwa
    t.run("stock.reference", json!({}));
    t.run("stock.follow", json!({"to": "reference"}));
    same(t.matrix(), m, 0.5);
    // inny kawałek
    t.show(&sheet(m, |p| within(p, [80.0, 60.0, 130.0, 140.0])));
    let e = t.err("stock.follow", json!({"to": "reference"}));
    assert!(e.contains("nie pasuje"), "{e}");
    same(t.matrix(), m, 0.5);
    // zero projektu w rogu arkusza
    let r = t.run("stock.follow", json!({"to": "corner"}));
    same(t.matrix(), m * Affine::translate((80.0, 60.0)), 0.5);
    assert_eq!(r["status"]["active"]["max"], Value::Null);
    // pusty stół
    t.show(&sheet(m, |_| false));
    assert!(t
        .err("stock.detect", json!({}))
        .contains("nie widać materiału"));
    t.run("stock.empty", json!({}));
    t.show(&sheet(m, shape));
    assert_eq!(t.run("stock.detect", json!({}))["empty_bed"], true);
    assert_eq!(
        t.run("stock.empty", json!({"clear": true}))["empty_bed"],
        false
    );
}

#[test]
fn req_12_017_head_camera_scans_the_bed() {
    let mut t = T::new("scan");
    t.connect();
    let eye = Eye {
        size: [320, 240],
        f: 300.0,
        c: [160.0, 120.0],
        fisheye: false,
        k: [0.0, 0.0],
    };
    let pose = Pose {
        rx: 180.0,
        ry: 0.0,
        rz: 0.0,
        t: [0.0, 0.0, 200.0],
    };
    // kamera patrzy 30 mm w prawo od wiązki
    let see = |head: P2| {
        eye.shoot(&pose, |p| {
            let q = [p[0] + head[0] + 30.0, p[1] + head[1]];
            if within(q, [120.0, 100.0, 260.0, 210.0]) {
                [200.0; 3]
            } else {
                [40.0; 3]
            }
        })
    };
    t.show(&see([200.0, 200.0]));
    assert!(t.err("camera.scan_start", json!({})).contains("na głowicy"));
    t.run(
        "camera.save",
        json!({"name": "k", "old": "k", "on_head": true}),
    );
    t.stand([200.0, 200.0]);
    t.align(&eye, &pose, [230.0, 200.0], 80.0);
    let l = t.run("camera.list", json!({}));
    assert_eq!(l["cameras"][0]["aligned_at"], json!([200.0, 200.0]));
    assert!(t.err("camera.scan_shot", json!({})).contains("scan_start"));
    let p = t.run("camera.scan_start", json!({"area": [90, 70, 370, 240]}));
    assert_eq!(p["whole"], true, "{p}");
    let view: P2 = serde_json::from_value(p["view"].clone()).unwrap();
    assert!(
        (view[0] - 213.0).abs() < 8.0 && (view[1] - 160.0).abs() < 8.0,
        "{view:?}"
    );
    let positions: Vec<P2> = serde_json::from_value(p["positions"].clone()).unwrap();
    assert_eq!(positions.len(), 4, "{positions:?}");
    for at in positions {
        t.run("device.set_position", json!({"x": at[0], "y": at[1]}));
        t.wait_at(at);
        t.show(&see(at));
        t.run("camera.scan_shot", json!({}));
    }
    t.run("camera.scan_finish", json!({}));
    assert!(t
        .err("camera.scan_finish", json!({}))
        .contains("scan_start"));
    // arkusz na złożonym obrazie leży tam, gdzie naprawdę
    let r = t.run("stock.detect", json!({"source": "overlay"}));
    let c: [P2; 4] = serde_json::from_value(r["sheets"][0]["rect"]["corners"].clone()).unwrap();
    let want = [
        [120.0, 100.0],
        [260.0, 100.0],
        [260.0, 210.0],
        [120.0, 210.0],
    ];
    for (a, b) in c.iter().zip(want) {
        assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 0.7, "{c:?}");
    }
    // zwykłe zdjęcie kamerą na głowicy też wie, gdzie stoi głowica
    t.stand([150.0, 160.0]);
    t.show(&see([150.0, 160.0]));
    t.run("camera.overlay_update", json!({}));
    t.run("machine.disconnect", json!({}));
    assert!(t
        .err("camera.overlay_update", json!({}))
        .contains("urządzenia"));
    // zmiana sposobu zamocowania unieważnia wyrównanie
    t.run(
        "camera.save",
        json!({"name": "k", "old": "k", "on_head": false}),
    );
    assert_eq!(
        t.run("camera.list", json!({}))["cameras"][0]["alignment"],
        Value::Null
    );
}
