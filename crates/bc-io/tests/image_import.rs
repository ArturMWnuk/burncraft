//! Import plików obrazów i obrazów z SVG do dokumentu (ADR 0017 §3).

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use bc_doc::{Document, Kind, LayerMode};
use bc_image::{encode, OutFormat};
use bc_io::*;

fn pixels(w: u32, h: u32) -> Vec<u8> {
    (0..w * h).map(|i| (i % 256) as u8).collect()
}

fn write(name: &str, data: &[u8]) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("bc-io-image-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join(name);
    std::fs::write(&p, data).unwrap();
    p
}

fn import(doc: &mut Document, imp: &Imported) -> Applied {
    let opt = ImportOptions {
        group: false,
        ..Default::default()
    };
    apply(doc, imp, &opt).unwrap()
}

#[test]
fn req_02_096_import_image_file_with_dpi_size() {
    // 200 × 100 px przy 254 DPI = 20 × 10 mm; zła końcówka pliku nie przeszkadza
    let png = encode(&pixels(200, 100), 200, 100, 254.0, OutFormat::Png).unwrap();
    for name in ["foto.png", "foto.jpg", "FOTO.BMP"] {
        let imp = import_file(&write(name, &png), &ImportOptions::default()).unwrap();
        let mut d = Document::new("t");
        let a = import(&mut d, &imp);
        let b = d.bbox_of(a.ids[0]).unwrap().unwrap();
        assert!(
            (b.width() - 20.0).abs() < 0.01 && (b.height() - 10.0).abs() < 0.01,
            "{b:?}"
        );
        let o = d.find(a.ids[0]).unwrap();
        let Kind::Image { source, .. } = &o.kind else {
            panic!("{o:?}")
        };
        assert_eq!(&*d.images[source], &png[..]);
        assert_eq!(o.name.as_deref(), Some(name));
        assert_eq!(d.layer(o.layer).unwrap().mode, LayerMode::Image);
        d.validate().unwrap();
    }
}

#[test]
fn image_layer_choice_never_changes_used_layers() {
    let png = encode(&pixels(10, 10), 10, 10, 254.0, OutFormat::Png).unwrap();
    let imp = import_file(&write("a.png", &png), &ImportOptions::default()).unwrap();
    let mut d = Document::new("t");
    d.add(
        0,
        Kind::Rect {
            x: 0.,
            y: 0.,
            w: 5.,
            h: 5.,
            radius: 0.,
        },
    )
    .unwrap();
    let a = import(&mut d, &imp);
    let l = d.find(a.ids[0]).unwrap().layer;
    assert_eq!(l, 1, "pierwsza wolna");
    assert_eq!(d.layer(0).unwrap().mode, LayerMode::Line);
    // drugi obraz trafia na tę samą warstwę
    let b = import(&mut d, &imp);
    assert_eq!(d.find(b.ids[0]).unwrap().layer, l);
    assert_eq!(d.images.len(), 1, "te same dane raz");
}

#[test]
fn image_larger_than_workspace_is_scaled_down() {
    let png = encode(&pixels(100, 50), 100, 50, 2.54, OutFormat::Png).unwrap(); // 1000 × 500 mm
    let imp = import_file(&write("duzy.png", &png), &ImportOptions::default()).unwrap();
    let mut d = Document::new("t");
    let a = import(&mut d, &imp);
    let b = d.bbox_of(a.ids[0]).unwrap().unwrap();
    assert!(
        (b.width() - 400.0).abs() < 1e-6 && (b.height() - 200.0).abs() < 1e-6,
        "{b:?}"
    );
    assert!(
        a.warnings.iter().any(|w| w.contains("zmniejszony")),
        "{:?}",
        a.warnings
    );
}

fn svg(body: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100mm" height="50mm" viewBox="0 0 100 50">{body}</svg>"##
    )
}

#[test]
fn req_02_067_svg_embedded_images() {
    let data = B64.encode(encode(&pixels(8, 4), 8, 4, 254.0, OutFormat::Png).unwrap());
    let s = svg(&format!(
        r##"<image x="10" y="10" width="40" height="20" xlink:href="data:image/png;base64,{data}"/><rect x="60" y="5" width="10" height="10" fill="none" stroke="#ff0000"/>"##
    ));
    let imp = svg::import(s.as_bytes(), &ImportOptions::default()).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    let mut d = Document::new("t");
    let a = import(&mut d, &imp);
    assert_eq!(a.ids.len(), 2);
    let img = d.find(a.ids[0]).unwrap();
    assert!(matches!(img.kind, Kind::Image { .. }));
    let b = d.bbox_of(a.ids[0]).unwrap().unwrap();
    assert!(
        (b.x0 - 10.0).abs() < 1e-3
            && (b.y0 - 20.0).abs() < 1e-3
            && (b.x1 - 50.0).abs() < 1e-3
            && (b.y1 - 40.0).abs() < 1e-3,
        "{b:?}"
    );
    // obraz nie jest odbity: górny wiersz pliku na górze
    assert!(
        img.transform[0] > 0.0 && img.transform[3] > 0.0,
        "{:?}",
        img.transform
    );
    assert_ne!(img.layer, d.find(a.ids[1]).unwrap().layer);
}

#[test]
fn svg_links_to_files_are_not_read() {
    let p = write(
        "sekret.png",
        &encode(&pixels(8, 4), 8, 4, 254.0, OutFormat::Png).unwrap(),
    );
    let s = svg(&format!(
        r##"<image width="10" height="10" xlink:href="{}"/>"##,
        p.display()
    ));
    let imp = svg::import(s.as_bytes(), &ImportOptions::default()).unwrap();
    assert!(imp.items.is_empty());
    assert!(
        imp.warnings.iter().any(|w| w.contains("spoza pliku")),
        "{:?}",
        imp.warnings
    );
}

#[test]
fn svg_export_embeds_images_and_dxf_skips_them() {
    let png = encode(&pixels(20, 10), 20, 10, 254.0, OutFormat::Png).unwrap();
    let mut d = Document::new("t");
    import(
        &mut d,
        &import_file(&write("e.png", &png), &ImportOptions::default()).unwrap(),
    );
    let s = String::from_utf8(export(&d, ExportFormat::Svg, &ExportOptions::default()).unwrap())
        .unwrap();
    assert!(s.contains("<image") && !s.contains("<path"), "{s}");
    let back = svg::import(s.as_bytes(), &ImportOptions::default()).unwrap();
    let mut d2 = Document::new("t");
    let a = import(&mut d2, &back);
    let (x, y) = (
        d.bbox().unwrap().unwrap(),
        d2.bbox_of(a.ids[0]).unwrap().unwrap(),
    );
    assert!(
        (x.x1 - y.x1).abs() < 1e-3 && (x.y1 - y.y1).abs() < 1e-3,
        "{x:?} {y:?}"
    );
    let dxf = export(&d, ExportFormat::DxfR12, &ExportOptions::default()).unwrap();
    assert!(!String::from_utf8_lossy(&dxf).contains("POLYLINE"));
}

#[test]
fn broken_images_do_not_panic() {
    let good = [
        encode(&pixels(16, 16), 16, 16, 254.0, OutFormat::Png).unwrap(),
        encode(&pixels(16, 16), 16, 16, 254.0, OutFormat::Bmp).unwrap(),
        encode(&pixels(16, 16), 16, 16, 254.0, OutFormat::Tiff).unwrap(),
        encode(&pixels(16, 16), 16, 16, 254.0, OutFormat::Jpeg).unwrap(),
    ];
    let mut seed = 7u32;
    for g in &good {
        for _ in 0..150 {
            let mut b = g.clone();
            for _ in 0..4 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let i = seed as usize % b.len();
                b[i] = (seed >> 24) as u8;
            }
            b.truncate(b.len() - (seed >> 8) as usize % (b.len() / 2));
            let _ = image_file::import(&b, "x");
        }
    }
}
