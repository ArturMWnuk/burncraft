//! Polecenia obrazów M4.2 (ADR 0017).

use bc_doc::{ImageMode, Kind, LayerMode};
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
        let dir = std::env::temp_dir().join(format!("bc-m42-{name}-{}", std::process::id()));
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

    /// Gradient 100 × 50 px, 254 DPI (10 × 5 mm).
    fn file(&self) -> String {
        let px: Vec<u8> = (0..5000u32).map(|i| ((i % 100) * 255 / 99) as u8).collect();
        let p = self.dir.join("gradient.png");
        std::fs::write(&p, encode(&px, 100, 50, 254.0, OutFormat::Png).unwrap()).unwrap();
        p.to_string_lossy().into_owned()
    }

    fn place(&mut self) -> u64 {
        let f = self.file();
        self.run("image.place", json!({"path": f, "x": 20, "y": 30}))["id"]
            .as_u64()
            .unwrap()
    }

    fn settings(&self, id: u64) -> bc_doc::ImageSettings {
        match &self.w.active().doc.find(id).unwrap().kind {
            Kind::Image { settings, .. } => (**settings).clone(),
            k => panic!("{k:?}"),
        }
    }

    fn bbox(&self, id: u64) -> [f64; 4] {
        let b = self.w.active().doc.bbox_of(id).unwrap().unwrap();
        [b.x0, b.y0, b.x1, b.y1]
    }
}

fn near(a: [f64; 4], b: [f64; 4]) {
    assert!(
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3),
        "{a:?} zamiast {b:?}"
    );
}

#[test]
fn req_15_035_place_image_position_size_layer() {
    let mut t = T::new("place");
    let f = t.file();
    let v = t.run(
        "image.place",
        json!({"path": f, "x": 20, "y": 30, "width": 50}),
    );
    let id = v["id"].as_u64().unwrap();
    near(t.bbox(id), [20.0, 30.0, 70.0, 55.0]);
    assert_eq!(v["pixels"], json!([100, 50]));
    let l = v["layer"].as_u64().unwrap() as u8;
    assert_eq!(t.w.active().doc.layer(l).unwrap().mode, LayerMode::Image);
    assert_eq!(t.w.active().selection, [id]);
    // jawna warstwa z kształtami nie zmienia trybu — odmowa z wyjaśnieniem
    t.run(
        "shape.rect",
        json!({"x": 0, "y": 0, "w": 5, "h": 5, "layer": 4}),
    );
    assert!(t
        .err("image.place", json!({"path": f, "layer": 4}))
        .contains("Image"));
    // dane zamiast ścieżki
    let b = std::fs::read(&f).unwrap();
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(b);
    t.run(
        "image.place",
        json!({"data_base64": b64, "settings": {"mode": "grayscale"}}),
    );
    assert_eq!(t.w.active().doc.images.len(), 1);
    assert!(t.err("image.place", json!({})).contains("path"));
    // cofnięcie usuwa obraz
    t.run("edit.undo", json!({}));
    assert_eq!(t.w.active().doc.objects.len(), 2);
}

#[test]
fn req_02_017_set_crop_mask_are_reversible() {
    let mut t = T::new("set");
    let id = t.place();
    t.run(
        "image.set",
        json!({"ids": [id], "settings": {"mode": "jarvis", "brightness": 10, "negative": true}}),
    );
    let s = t.settings(id);
    assert_eq!(
        (s.mode, s.brightness, s.negative, s.gamma),
        (ImageMode::Jarvis, 10.0, true, 1.0)
    );
    assert!(t
        .err("image.set", json!({"ids": [id], "settings": {"gamma": 0}}))
        .contains("gamma"));
    // przycięcie: piksele zostają na miejscu
    t.run("image.crop", json!({"id": id, "rect": [10, 5, 40, 20]}));
    near(t.bbox(id), [21.0, 32.5, 25.0, 34.5]);
    t.run("image.crop", json!({"id": id, "rect": [0, 0, 50, 50]}));
    near(t.bbox(id), [20.0, 30.0, 25.0, 35.0]);
    t.run("image.crop", json!({"id": id}));
    near(t.bbox(id), [20.0, 30.0, 30.0, 35.0]);
    assert_eq!(t.settings(id).crop, None);
    assert!(t
        .err("image.crop", json!({"id": id, "rect": [90, 0, 20, 10]}))
        .contains("poza"));
    // maska z kształtu na obszarze roboczym
    let m = t.run(
        "shape.rect",
        json!({"x": 20, "y": 30, "w": 5, "h": 5, "layer": 3}),
    )["id"]
        .clone();
    t.run("image.mask", json!({"id": id, "mask_ids": [m]}));
    assert!(t.settings(id).mask.is_some());
    assert!(
        t.w.active().doc.find(m.as_u64().unwrap()).is_none(),
        "kształt staje się maską"
    );
    let v = t.run("image.preview", json!({"id": id}));
    assert!(v["burned"].as_f64().unwrap() < 0.6);
    // zdjęcie maski oddaje kształt
    let v = t.run("image.mask", json!({"id": id}));
    near(
        t.bbox(v["released"].as_u64().unwrap()),
        [20.0, 30.0, 25.0, 35.0],
    );
    assert!(t.settings(id).mask.is_none());
}

#[test]
fn req_06_041_req_02_104_export_processed_bitmap() {
    let mut t = T::new("export");
    let id = t.place();
    t.run(
        "image.set",
        json!({"ids": [id], "settings": {"mode": "threshold"}}),
    );
    for ext in ["png", "jpg", "bmp", "tif"] {
        let p = t.dir.join(format!("wynik.{ext}"));
        let v = t.run(
            "image.export",
            json!({"id": id, "path": p.to_string_lossy()}),
        );
        assert_eq!(v["pixels"], json!([100, 50]), "{ext}");
        let e = bc_image::embed(&std::fs::read(&p).unwrap()).unwrap();
        let d = bc_image::decode(&e.data).unwrap();
        assert!(d.at(5, 5) < 2000 && d.at(95, 5) > 63000, "{ext}");
        assert!((e.dpi.unwrap()[0] - 254.0).abs() < 1.0, "{ext}");
    }
    assert!(t
        .err("image.export", json!({"id": id, "path": "x.xyz"}))
        .contains("png"));
    assert!(t.w.active().doc.objects.len() == 1);
}

#[test]
fn req_06_042_preview_tile_matches_grid() {
    let mut t = T::new("preview");
    let id = t.place();
    let v = t.run(
        "image.preview",
        json!({"id": id, "x": 90, "y": 0, "w": 512, "h": 512, "zoom": 4, "spot": 0.15}),
    );
    assert_eq!(v["grid"], json!([100, 50]));
    assert_eq!(v["tile"], json!([90, 0, 10, 50]));
    assert_eq!(v["size"], json!([40, 200]));
    assert!((v["dpi"].as_f64().unwrap() - 254.0).abs() < 0.01);
    use base64::Engine;
    let png = base64::engine::general_purpose::STANDARD
        .decode(v["png"].as_str().unwrap())
        .unwrap();
    assert_eq!(image_size(&png), (40, 200));
    // próba ustawień bez zmiany dokumentu
    let v = t.run(
        "image.preview",
        json!({"id": id, "settings": {"mode": "threshold", "threshold": 0}}),
    );
    assert_eq!(v["burned"], json!(0.0));
    assert_eq!(t.settings(id).mode, ImageMode::Dither);
}

fn image_size(png: &[u8]) -> (u32, u32) {
    let n = |i: usize| u32::from_be_bytes(png[i..i + 4].try_into().unwrap());
    (n(16), n(20))
}

#[test]
fn shape_commands_refuse_images() {
    let mut t = T::new("refuse");
    let id = t.place();
    let r = t.run(
        "shape.rect",
        json!({"x": 20, "y": 30, "w": 5, "h": 5, "layer": 3}),
    )["id"]
        .clone();
    for (c, p) in [
        ("path.boolean", json!({"op": "union", "ids": [id, r]})),
        ("path.offset", json!({"ids": [id], "distance": 1})),
        ("node.list", json!({"id": id})),
    ] {
        assert!(t.err(c, p).contains("obraz"), "{c}");
    }
    assert!(matches!(
        t.w.active().doc.find(id).unwrap().kind,
        Kind::Image { .. }
    ));
}

#[test]
fn copy_paste_between_documents_and_file_roundtrip() {
    let mut t = T::new("paste");
    let id = t.place();
    t.run("edit.copy", json!({"ids": [id]}));
    t.run("document.new", json!({}));
    let v = t.run("edit.paste", json!({}));
    assert_eq!(t.w.active().doc.images.len(), 1);
    assert!(t.run("plan.job", json!({}))["cut_length"].as_f64().unwrap() > 0.0);
    let p = t.dir.join("obraz.bcraft").to_string_lossy().into_owned();
    t.run("file.save", json!({"path": p}));
    t.run("document.new", json!({}));
    t.run("file.open", json!({"path": p}));
    let v = t.run("image.info", json!({"id": v["ids"][0]}));
    assert_eq!((&v["pixels"], &v["bits"]), (&json!([100, 50]), &json!(8)));
}

#[test]
fn plan_preview_merges_image_rows() {
    let mut t = T::new("planpreview");
    t.place();
    let v = t.run("plan.preview", json!({}));
    let segs = v["segments"].as_array().unwrap();
    assert!(segs.len() < 300, "{} odcinków zamiast tysięcy", segs.len());
    assert_eq!(v["images"].as_array().unwrap().len(), 1);
    // numer odcinka zadania do „rozpocznij od tego miejsca”
    let idx: Vec<u64> = segs.iter().map(|s| s["index"].as_u64().unwrap()).collect();
    assert!(idx.windows(2).all(|w| w[0] < w[1]));
    assert!(*idx.last().unwrap() > segs.len() as u64);
}

#[test]
fn render_preview_draws_images() {
    let mut t = T::new("render");
    t.place();
    let doc = t.w.active().doc.clone();
    let opt = bc_sim::PreviewOptions {
        bbox: Some(bc_geom::Rect::new(20.0, 30.0, 30.0, 35.0)),
        max_size: 100,
        show_workspace: false,
    };
    let p = bc_sim::render_design(&doc, &opt).unwrap();
    let d = bc_image::decode(&p.png).unwrap();
    assert!(
        d.at(5, 25) < 12000 && d.at(94, 25) > 50000,
        "{} {}",
        d.at(5, 25),
        d.at(94, 25)
    );
}
