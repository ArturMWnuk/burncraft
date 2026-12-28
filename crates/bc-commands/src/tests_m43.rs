//! Polecenia M4.3 (ADR 0018): kalibracja, maska, trasowanie, bitmapa z zaznaczenia, symulacja.

use bc_doc::Kind;
use bc_image::{encode, OutFormat};
use serde_json::{json, Value};

use crate::{Registry, Session, Workbench};

struct T {
    r: Registry,
    w: Workbench,
    dir: std::path::PathBuf,
}

impl T {
    fn new(name: &str) -> T {
        let dir = std::env::temp_dir().join(format!("bc-m43-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        T {
            r: Registry::builtin(),
            w: Workbench::new(Session::default()),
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

    /// 100 × 50 px, 254 DPI (10 × 5 mm): czarny prostokąt 20…60 × 10…40 px.
    fn file(&self, name: &str) -> String {
        let px: Vec<u8> = (0..5000usize)
            .map(|i| {
                if (20..60).contains(&(i % 100)) && (10..40).contains(&(i / 100)) {
                    0
                } else {
                    255
                }
            })
            .collect();
        let p = self.dir.join(name);
        std::fs::write(&p, encode(&px, 100, 50, 254.0, OutFormat::Png).unwrap()).unwrap();
        p.to_string_lossy().into_owned()
    }

    fn place(&mut self) -> u64 {
        let f = self.file("a.png");
        self.run("image.place", json!({"path": f, "x": 20, "y": 30}))["id"]
            .as_u64()
            .unwrap()
    }

    fn bbox(&self, id: u64) -> [f64; 4] {
        let b = self.w.active().doc.bbox_of(id).unwrap().unwrap();
        [b.x0, b.y0, b.x1, b.y1]
    }

    fn count(&self) -> usize {
        self.w.active().doc.objects.len()
    }
}

fn near(a: [f64; 4], b: [f64; 4], tol: f64) {
    assert!(
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < tol),
        "{a:?} zamiast {b:?}"
    );
}

#[test]
fn req_06_032_calibrate_by_two_points() {
    let mut t = T::new("cal");
    let id = t.place();
    // odcinek 4 mm na obrazie ma naprawdę 8 mm: skala 2 wokół pierwszego punktu
    let r = t.run(
        "image.calibrate",
        json!({"id": id, "from": [[22, 31], [26, 31]], "distance": 8}),
    );
    assert!((r["scale"].as_f64().unwrap() - 2.0).abs() < 1e-9);
    near(t.bbox(id), [18.0, 29.0, 38.0, 39.0], 1e-6);
    t.run("edit.undo", json!({}));
    near(t.bbox(id), [20.0, 30.0, 30.0, 35.0], 1e-6);
    // dwa punkty docelowe: także obrót i przesunięcie
    t.run(
        "image.calibrate",
        json!({"id": id, "from": [[20, 30], [30, 30]], "to": [[50, 60], [50, 80]]}),
    );
    near(t.bbox(id), [40.0, 60.0, 50.0, 80.0], 1e-6);
    assert!(t
        .err(
            "image.calibrate",
            json!({"id": id, "from": [[1, 1], [1, 1]], "distance": 5})
        )
        .contains("punkt"));
    assert!(t
        .err(
            "image.calibrate",
            json!({"id": id, "from": [[1, 1], [2, 1]]})
        )
        .contains("distance"));
}

#[test]
fn req_06_030_vector_mask_keeps_shape_on_request() {
    let mut t = T::new("mask");
    let id = t.place();
    let e = t.run(
        "shape.ellipse",
        json!({"cx": 24, "cy": 32.5, "rx": 1.2, "ry": 1.2, "layer": 3}),
    )["id"]
        .clone();
    t.run(
        "image.mask",
        json!({"id": id, "mask_ids": [e], "keep": true}),
    );
    assert!(
        t.w.active().doc.find(e.as_u64().unwrap()).is_some(),
        "kształt zostaje do wycięcia"
    );
    let burned = |t: &mut T| {
        t.run("image.preview", json!({"id": id}))["burned"]
            .as_f64()
            .unwrap()
    };
    // koło r = 1,2 mm w środku czarnego pola 4 × 3 mm, obraz 50 mm²
    let disc = std::f64::consts::PI * 1.44;
    let v = burned(&mut t);
    assert!((v - disc / 50.0).abs() < 0.003, "{v}");
    t.run("image.mask", json!({"id": id, "invert": true}));
    let v = burned(&mut t);
    assert!((v - (12.0 - disc) / 50.0).abs() < 0.003, "{v}");
}

#[test]
fn req_06_033_trace_creates_path_over_image() {
    let mut t = T::new("trace");
    let id = t.place();
    let r = t.run(
        "image.trace",
        json!({"id": id, "options": {"threshold": 100}}),
    );
    assert_eq!(
        (r["contours"].as_u64(), r["nodes"].as_u64()),
        (Some(1), Some(4))
    );
    let p = r["ids"][0].as_u64().unwrap();
    near(t.bbox(p), [22.0, 31.0, 26.0, 34.0], 0.02);
    assert_eq!(t.count(), 2);
    assert_ne!(
        t.w.active()
            .doc
            .layer(t.w.active().doc.find(p).unwrap().layer)
            .unwrap()
            .mode,
        bc_doc::LayerMode::Image
    );
    t.run("edit.undo", json!({}));
    assert_eq!(t.count(), 1);
    // obrócony obraz: ścieżka obraca się razem z nim
    t.run("object.transform", json!({"ids": [id], "rotate": 90}));
    let p = t.run("image.trace", json!({"id": id, "keep_image": false}))["ids"][0]
        .as_u64()
        .unwrap();
    let b = t.bbox(p);
    assert!(
        (b[2] - b[0] - 3.0).abs() < 0.03 && (b[3] - b[1] - 4.0).abs() < 0.03,
        "{b:?}"
    );
    assert_eq!(t.count(), 1, "obraz usunięty na życzenie");
    // plik wprost, bez zostawiania obrazu
    let f = t.file("b.png");
    let p = t.run(
        "image.trace",
        json!({"path": f, "x": 100, "y": 100, "width": 100}),
    )["ids"][0]
        .as_u64()
        .unwrap();
    near(t.bbox(p), [120.0, 110.0, 160.0, 140.0], 0.2);
    assert!(t.err("image.trace", json!({"id": p})).contains("obraz"));
    assert!(t
        .err(
            "image.trace",
            json!({"path": f, "options": {"threshold": 0}})
        )
        .contains("threshold"));
}

#[test]
fn req_06_035_trace_preview_changes_nothing() {
    let mut t = T::new("preview");
    let id = t.place();
    let r = t.run(
        "image.trace_preview",
        json!({"id": id, "options": {"optimize": 0.5}}),
    );
    assert_eq!(r["size"], json!([100, 50]));
    assert!(r["d"].as_str().unwrap().starts_with('M'));
    assert!(r["png"].as_str().unwrap().len() > 50);
    assert_eq!(t.count(), 1);
}

#[test]
fn req_06_039_batch_trace_continues_after_error() {
    let mut t = T::new("batch");
    let (a, b) = (t.file("a.png"), t.file("b.png"));
    let bad = t.dir.join("zly.png");
    std::fs::write(&bad, b"nie obraz").unwrap();
    let out = t.dir.join("wynik");
    let r = t.run(
        "image.trace_files",
        json!({"files": [a, bad, b], "folder": out, "format": "svg"}),
    );
    let f = r["files"].as_array().unwrap();
    assert_eq!(f.len(), 3);
    assert!(f[1]["error"].is_string() && f[0]["error"].is_null() && f[2]["error"].is_null());
    assert_eq!(r["done"], 2);
    let svg = std::fs::read_to_string(f[0]["output"].as_str().unwrap()).unwrap();
    assert!(svg.contains("<svg"));
    assert_eq!(t.count(), 0, "projekt bez zmian");
    // istniejących plików nie nadpisuje bez zgody
    let r = t.run(
        "image.trace_files",
        json!({"files": [a], "folder": out, "format": "svg"}),
    );
    assert!(r["files"][0]["error"]
        .as_str()
        .unwrap()
        .contains("istnieje"));
    let r = t.run(
        "image.trace_files",
        json!({"files": [a], "folder": out, "format": "dxf"}),
    );
    let dxf = r["files"][0]["output"].as_str().unwrap().to_string();
    assert!(dxf.ends_with("a.dxf"));
    // rozmiar w mm zachowany po imporcie
    t.run("file.import", json!({"path": dxf}));
    let id = t.w.active().doc.objects[0].id;
    let b = t.bbox(id);
    assert!((b[2] - b[0] - 4.0).abs() < 0.05, "{b:?}");
}

#[test]
fn req_06_040_selection_to_bitmap() {
    let mut t = T::new("bitmap");
    let a = t.run(
        "shape.rect",
        json!({"x": 10, "y": 10, "w": 10, "h": 10, "layer": 2}),
    )["id"]
        .clone();
    let b = t.run("shape.path", json!({"d": "M30 10 L30 20", "layer": 2}))["id"].clone();
    let r = t.run(
        "image.from_selection",
        json!({"ids": [a, b], "dpi": 254, "line_width": 1}),
    );
    let id = r["id"].as_u64().unwrap();
    assert_eq!(t.count(), 1, "kształty zastąpione bitmapą");
    let box_ = t.bbox(id);
    near(box_, [9.5, 9.5, 30.5, 20.5], 0.15);
    // 100 mm² prostokąta i około 10 mm² kreski
    let v = t.run("image.preview", json!({"id": id, "w": 1000, "h": 1000}));
    let area = v["burned"].as_f64().unwrap() * (box_[2] - box_[0]) * (box_[3] - box_[1]);
    assert!((area - 111.0).abs() < 3.0, "{area}");
    t.run("edit.undo", json!({}));
    assert_eq!(t.count(), 2);
    t.run(
        "image.from_selection",
        json!({"ids": [a], "dpi": 100, "keep": true}),
    );
    assert_eq!(t.count(), 3);
    assert!(matches!(
        t.w.active().doc.objects[2].kind,
        Kind::Image { .. }
    ));
    assert!(t
        .err("image.from_selection", json!({"ids": [a], "dpi": 20000}))
        .contains("DPI"));
}

#[test]
fn req_09_007_plan_burn_reports_energy() {
    let mut t = T::new("burn");
    t.run("shape.path", json!({"d": "M10 10 L50 10", "layer": 1}));
    t.run(
        "layer.set",
        json!({"index": 1, "speed": 20, "power_min": 50, "power_max": 50}),
    );
    let r = t.run(
        "plan.burn",
        json!({"bbox": [5, 5, 55, 15], "max_size": 500, "laser": {"watts": 10, "spread": 0}}),
    );
    assert!(
        (r["energy"].as_f64().unwrap() - 10.0).abs() < 0.01,
        "{}",
        r["energy"]
    );
    assert_eq!(r["size"], json!([500, 100]));
    assert!(r["note"].as_str().unwrap().contains("przybliżenie"));
    assert!(t
        .err("plan.burn", json!({"laser": {"watts": -1}}))
        .contains("watts"));
}
