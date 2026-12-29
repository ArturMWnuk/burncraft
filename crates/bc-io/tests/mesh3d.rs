//! STL i OBJ jako mapa głębi (REQ-02-105, ADR 0024 §6): siatki ze znaną wysokością.

use bc_doc::{Document, ImageMode, Kind};
use bc_io::mesh3d::{read_obj, read_stl, relief, Relief};
use bc_io::{apply, import_file, ImportOptions, Unit};

type Triangle = [[f64; 3]; 3];

/// Ostrosłup: podstawa 40 × 20 mm w (5, 7), wierzchołek 6 mm nad środkiem, podstawa na z = 2.
fn pyramid() -> Vec<Triangle> {
    let (x0, y0, x1, y1, z) = (5.0, 7.0, 45.0, 27.0, 2.0);
    let c = [[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]];
    let top = [25.0, 17.0, 8.0];
    let mut t: Vec<Triangle> = (0..4).map(|i| [c[i], c[(i + 1) % 4], top]).collect();
    t.push([c[0], c[2], c[1]]);
    t.push([c[0], c[3], c[2]]);
    t
}

fn binary(t: &[Triangle]) -> Vec<u8> {
    // nagłówek zaczęty od „solid” ma nie mylić czytnika
    let mut b = b"solid binarny".to_vec();
    b.resize(80, b' ');
    b.extend((t.len() as u32).to_le_bytes());
    for t in t {
        b.extend([0u8; 12]);
        for v in t.iter().flatten() {
            b.extend((*v as f32).to_le_bytes());
        }
        b.extend([0u8; 2]);
    }
    b
}

fn ascii(t: &[Triangle]) -> String {
    let mut s = String::from("solid test\n");
    for t in t {
        s += "facet normal 0 0 1\n outer loop\n";
        for [x, y, z] in t {
            s += &format!("  vertex {x:e} {y} {z}\n");
        }
        s += " endloop\nendfacet\n";
    }
    s + "endsolid test\n"
}

const OBJ: &str = "# ostrosłup\no bryla\nv 5 7 2\nv 45 7 2\nv 45 27 2\nv 5 27 2\nv 25 17 8\nvt 0 0\nvn 0 0 1\nf 1/1/1 2/1/1 5/1/1\nf 2 3 5\nf 3//1 4//1 5//1\nf -2 -5 -1\nf 4 3 2 1 # podstawa\n";

/// Wysokość 0–1 w miejscu podanym w mm od lewego dolnego rogu.
fn level(r: &Relief, x: f64, y: f64) -> f64 {
    let c = ((x / r.size[0] * f64::from(r.width)) as usize).min(r.width as usize - 1);
    let l = (((1.0 - y / r.size[1]) * f64::from(r.height)) as usize).min(r.height as usize - 1);
    f64::from(r.levels[l * r.width as usize + c]) / 65535.0
}

#[test]
fn req_02_105_three_formats_give_the_same_relief() {
    for t in [
        read_stl(&binary(&pyramid())).unwrap(),
        read_stl(ascii(&pyramid()).as_bytes()).unwrap(),
        read_obj(OBJ.as_bytes()).unwrap(),
    ] {
        assert_eq!(t.len(), 6);
        let r = relief(&t, 1.0).unwrap();
        assert!(
            r.size
                .iter()
                .zip([40.0, 20.0, 6.0])
                .all(|(a, b)| (a - b).abs() < 1e-6),
            "{:?}",
            r.size
        );
        assert_eq!(r.empty, 0.0);
        // wysokość ostrosłupa: min odległości od krawędzi względem połowy boku
        for (x, y) in [
            (20.0, 10.0),
            (10.0, 10.0),
            (20.0, 5.0),
            (30.0, 4.0),
            (3.0, 10.0),
            (36.0, 17.0),
        ] {
            let want = f64::min(
                1.0 - (x - 20.0f64).abs() / 20.0,
                1.0 - (y - 10.0f64).abs() / 10.0,
            );
            let got = level(&r, x, y);
            assert!(
                (got - want).abs() < 0.01,
                "({x}, {y}): {got} zamiast {want}"
            );
        }
    }
}

#[test]
fn req_02_105_file_becomes_a_16_bit_depth_image() {
    let dir = std::env::temp_dir().join(format!("bc-mesh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let opt = ImportOptions::default();
    for (name, data) in [("a.stl", binary(&pyramid())), ("b.OBJ", OBJ.into())] {
        let p = dir.join(name);
        std::fs::write(&p, data).unwrap();
        let imp = import_file(&p, &opt).unwrap();
        let mut d = Document::new("t");
        let ids = apply(&mut d, &imp, &opt).unwrap().ids;
        let o = d.find(ids[0]).unwrap();
        let Kind::Image {
            w,
            h,
            settings,
            source,
        } = &o.kind
        else {
            panic!("{:?}", o.kind)
        };
        assert!((w - 40.0).abs() < 1e-6 && (h - 20.0).abs() < 1e-6);
        assert_eq!(settings.mode, ImageMode::Depth16);
        assert!((settings.depth.relief - 6.0).abs() < 1e-6);
        let png = &d.images[source];
        let img = image::load_from_memory(png).unwrap().into_luma16();
        // ciemne = głęboko: szczyt jasny, brzeg ciemny
        assert!(img.get_pixel(img.width() / 2, img.height() / 2)[0] > 65000);
        assert!(img.get_pixel(0, 0)[0] < 700);
    }
    // jednostki pliku
    let inch = ImportOptions {
        units: Some(Unit::Inch),
        ..Default::default()
    };
    let imp = import_file(&dir.join("a.stl"), &inch).unwrap();
    assert!(matches!(imp.items[0].kind, Kind::Image { w, .. } if (w - 1016.0).abs() < 1e-3));
    assert!(imp.warnings.iter().any(|w| w.contains("0,01–100")));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn req_02_105_part_outside_the_model_is_reported() {
    // sam trójkąt: połowa mapy pusta
    let t = [[0.0, 0.0, 1.0], [10.0, 0.0, 1.0], [0.0, 10.0, 3.0]];
    let imp = bc_io::mesh3d::import(&binary(&[t]), "t", false, &ImportOptions::default()).unwrap();
    assert!(
        imp.warnings.iter().any(|w| w.contains("poza modelem")),
        "{:?}",
        imp.warnings
    );
    assert!((relief(&[t], 1.0).unwrap().empty - 0.5).abs() < 0.01);
}

#[test]
fn req_02_105_broken_models_are_refused() {
    let flat = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
    assert!(relief(&[flat], 1.0)
        .unwrap_err()
        .to_string()
        .contains("płaski"));
    assert!(relief(&[], 1.0).is_err());
    let mut cut = binary(&pyramid());
    cut.truncate(200);
    assert!(read_stl(&cut).is_err());
    assert!(read_stl(b"").is_err());
    assert!(read_stl(b"solid x\nvertex 1 2\nendloop\n").is_err());
    assert!(read_stl(b"solid x\nvertex 1 2 nan\nendloop\n").is_err());
    // liczba trójkątów z nagłówka nie steruje pamięcią
    let mut huge = vec![0u8; 84];
    huge[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(read_stl(&huge).is_err());
    for f in [
        "v 0 0 0\nf 1 2 3",
        "v 0 0\n",
        "v 0 0 0\nf 0 1 1",
        "v 0 0 0\nf a b c",
    ] {
        assert!(read_obj(f.as_bytes()).is_err(), "{f}");
    }
    let wide = [[0.0, 0.0, 0.0], [2e4, 0.0, 1.0], [0.0, 10.0, 0.0]];
    assert!(relief(&[wide], 1.0)
        .unwrap_err()
        .to_string()
        .contains("jednostki"));
}
