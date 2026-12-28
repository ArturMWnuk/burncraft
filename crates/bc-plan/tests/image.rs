//! Tryb warstwy Image w planerze (REQ-07-007, ADR 0017 §8).

mod common;

use bc_doc::{Document, ImageMode, ImageSettings, Kind, LayerMode, ObjectId, Overscan};
use bc_image::{encode, OutFormat};
use bc_plan::{plan as try_plan, OpKind, PlanOptions, SegKind};
use common::*;

/// Obraz `w × h` px o pikselu 0,1 mm w punkcie (10, 10) na warstwie 0 (Image, 0,1 mm).
fn doc(w: u32, h: u32, mode: ImageMode, f: impl Fn(u32, u32) -> u8) -> (Document, ObjectId) {
    let px: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| f(x, y))
        .collect();
    let mut d = Document::new("t");
    let source = d
        .add_image(encode(&px, w, h, 254.0, OutFormat::Png).unwrap().into())
        .unwrap();
    let id = d
        .add(
            0,
            Kind::Image {
                source,
                w: f64::from(w) * 0.1,
                h: f64::from(h) * 0.1,
                settings: Box::new(ImageSettings {
                    mode,
                    ..Default::default()
                }),
            },
        )
        .unwrap();
    d.find_mut(id).unwrap().transform = [1.0, 0.0, 0.0, 1.0, 10.0, 10.0];
    let l = d.layer_mut(0).unwrap();
    l.mode = LayerMode::Image;
    l.speed = 200.0;
    l.power_max = 50.0;
    l.power_min = 10.0;
    l.params.interval = 0.1;
    l.params.overscan = Overscan::Off;
    (d, id)
}

#[test]
fn req_07_007_image_layer_burns_black_pixels() {
    // góra: czarny pasek 20 px, dół: biały
    let (d, id) = doc(30, 4, ImageMode::Threshold, |x, y| {
        if y < 2 && x < 20 {
            0
        } else {
            255
        }
    });
    let j = plan(&d);
    assert!(j.warnings.is_empty(), "{:?}", j.warnings);
    assert_eq!(j.ops.len(), 1);
    assert_eq!(
        (j.ops[0].kind, j.ops[0].mode),
        (OpKind::Raster, LayerMode::Image)
    );
    assert_eq!(j.ops[0].objects, [id]);
    let rows = scan_rows(&j);
    assert_eq!(rows.len(), 2, "puste wiersze pominięte, piksele scalone");
    let near = |a: f64, b: f64| close(a, b, 1e-9);
    assert!(
        near(rows[0].0, 10.35) && near(rows[0].1, 10.0) && near(rows[0].2, 12.0),
        "{rows:?}"
    );
    // drugi wiersz w przeciwną stronę
    assert!(
        near(rows[1].0, 10.25) && near(rows[1].1, 12.0) && near(rows[1].2, 10.0),
        "{rows:?}"
    );
    assert!(powered(&j)
        .iter()
        .all(|s| s.power == 50.0 && s.speed == 200.0));
}

#[test]
fn req_06_012_grayscale_modulates_power() {
    let (d, _) = doc(4, 1, ImageMode::Grayscale, |x, _| {
        [0, 128, 254, 255][x as usize]
    });
    let p: Vec<f64> = powered(&plan(&d)).iter().map(|s| s.power).collect();
    assert_eq!(p.len(), 3, "biały bez wiązki");
    assert_eq!(p[0], 50.0);
    assert!(close(p[1], 10.0 + 40.0 * 127.0 / 255.0, 1e-3), "{p:?}");
    assert!(p[2] > 10.0 && p[2] < 10.3);
}

#[test]
fn req_07_007_job_equals_processed_bitmap() {
    let (mut d, _) = doc(120, 80, ImageMode::Dither, |x, y| ((x * 2 + y) % 256) as u8);
    d.layer_mut(0).unwrap().params.interval = 0.17;
    let j = plan(&d);
    let r = bc_image::raster_of(&d, &d.objects[0], bc_geom::Affine::IDENTITY, 0.17, 0.0).unwrap();
    let mut got = vec![255u8; (r.cols() * r.rows()) as usize];
    let g = r.grid();
    for s in powered(&j) {
        let row = r.rows() - 1 - ((s.from.y - g.origin.y) / g.py - 0.5).round() as u32;
        let (a, b) = (s.from.x.min(s.to.x), s.from.x.max(s.to.x));
        let c = |x: f64| ((x - g.origin.x) / g.px).round() as u32;
        for x in c(a)..c(b) {
            got[(row * r.cols() + x) as usize] = 0;
        }
    }
    assert!(got == r.render(), "zadanie różni się od podglądu");
}

#[test]
fn overscan_scan_offset_passes_and_angle() {
    let (mut d, _) = doc(20, 10, ImageMode::Threshold, |_, _| 0);
    let area = |j: &bc_plan::Job, pitch: f64| powered_len(j) * pitch;
    {
        let l = d.layer_mut(0).unwrap();
        l.passes = 2;
        l.params.overscan = Overscan::Percent { percent: 1.0 };
        l.params.scan_offsets = vec![bc_doc::ScanOffset {
            speed: 200.0,
            offset: 0.05,
        }];
    }
    let j = plan(&d);
    assert_eq!(j.ops.len(), 2);
    let rows = scan_rows(&j);
    assert!(
        close(rows[0].1, 10.0, 1e-9) && close(rows[1].1, 12.05, 1e-9),
        "{rows:?}"
    );
    // dobieg 2 mm bez wiązki przed i za wierszem
    let idle: Vec<_> = op_segs(&j, 0)
        .into_iter()
        .filter(|s| s.kind == SegKind::Cut && s.power == 0.0)
        .collect();
    assert_eq!(idle.len(), 20);
    assert!(idle.iter().all(|s| close(s.from.distance(s.to), 2.0, 1e-9)));
    let l = d.layer_mut(0).unwrap();
    l.passes = 1;
    l.params.scan_offsets.clear();
    l.params.scan_angle = 90.0;
    let j = plan(&d);
    assert!(
        powered(&j).iter().all(|s| close(s.from.x, s.to.x, 1e-9)),
        "linie pionowe"
    );
    assert!(close(area(&j, 0.1), 2.0, 0.05), "{}", area(&j, 0.1));
    d.layer_mut(0).unwrap().params.cross_hatch = true;
    assert!(close(area(&plan(&d), 0.1), 4.0, 0.1));
}

#[test]
fn wrong_layer_and_missing_data_give_warnings() {
    let (mut d, id) = doc(10, 10, ImageMode::Dither, |_, _| 0);
    let r = d.add(0, rect(50., 50., 10., 10.)).unwrap();
    let j = plan(&d);
    let w = j
        .warnings
        .iter()
        .find(|w| w.code == "shape_on_image_layer")
        .unwrap();
    assert_eq!(w.objects, [r]);
    set_mode(&mut d, 0, LayerMode::Line);
    let j = plan(&d);
    let w = j
        .warnings
        .iter()
        .find(|w| w.code == "image_on_vector_layer")
        .unwrap();
    assert_eq!(w.objects, [id]);
    assert_eq!(j.ops.len(), 1, "prostokąt obrazu nie jest cięty");
    assert!(close(powered_len(&j), 40.0, 1e-6));
    set_mode(&mut d, 0, LayerMode::Image);
    d.images.clear();
    let j = plan(&d);
    assert!(j
        .warnings
        .iter()
        .any(|w| w.code == "image_missing" && w.objects == [id]));
    assert!(j.ops.is_empty());
}

#[test]
fn req_06_028_rotated_pass_through_warns() {
    let (mut d, id) = doc(10, 10, ImageMode::Dither, |_, _| 0);
    let o = d.find_mut(id).unwrap();
    if let Kind::Image { settings, .. } = &mut o.kind {
        settings.pass_through = true;
    }
    assert!(plan(&d).warnings.is_empty());
    d.find_mut(id).unwrap().transform =
        (bc_geom::Affine::translate((50., 50.)) * bc_geom::Affine::rotate(0.3)).as_coeffs();
    assert!(plan(&d)
        .warnings
        .iter()
        .any(|w| w.code == "pass_through_rotated"));
}

#[test]
fn planner_cache_follows_image_settings() {
    let (mut d, id) = doc(40, 40, ImageMode::Dither, |x, _| (x * 6) as u8);
    let mut p = bc_plan::Planner::new();
    let o = PlanOptions::default();
    let a = p.plan(&d, &o, &mut |_, _| Ok(())).unwrap();
    p.plan(&d, &o, &mut |_, _| Ok(())).unwrap();
    assert_eq!(p.last_recomputed(), 0);
    if let Kind::Image { settings, .. } = &mut d.find_mut(id).unwrap().kind {
        settings.negative = true;
    }
    let b = p.plan(&d, &o, &mut |_, _| Ok(())).unwrap();
    assert_eq!(p.last_recomputed(), 1);
    assert_ne!(a.hash(), b.hash());
}

#[test]
fn too_many_moves_is_an_error_with_advice() {
    let (mut d, id) = doc(2, 2, ImageMode::Dither, |_, _| 128);
    d.find_mut(id).unwrap().transform = [1500.0, 0.0, 0.0, 1500.0, 0.0, 0.0];
    d.layer_mut(0).unwrap().params.interval = 0.03;
    let e = try_plan(&d, &PlanOptions::default())
        .unwrap_err()
        .to_string();
    assert!(e.contains("odstęp linii"), "{e}");
}

/// Klin głębi: cztery kolumny o głębokości 0, 1/3, 2/3 i 1.
fn wedge(mode: ImageMode, f: impl Fn(&mut ImageSettings)) -> Document {
    let (mut d, id) = doc(4, 1, mode, |x, _| 255 - (x * 85) as u8);
    if let Kind::Image { settings, .. } = &mut d.find_mut(id).unwrap().kind {
        f(settings);
    }
    d
}

#[test]
fn req_06_013_slices_burn_deeper_areas_more_times() {
    let mut d = wedge(ImageMode::Slice, |s| s.depth.slices = 3);
    let j = plan(&d);
    assert!(j.warnings.is_empty(), "{:?}", j.warnings);
    assert_eq!(j.ops.len(), 3, "warstwa głębi = osobna operacja");
    assert!(powered(&j).iter().all(|s| s.power == 50.0), "pełna moc");
    let lens: Vec<f64> = (0..3)
        .map(|i| {
            op_segs(&j, i)
                .iter()
                .filter(|s| s.power > 0.0)
                .map(|s| s.from.distance(s.to))
                .sum()
        })
        .collect();
    for (got, want) in lens.iter().zip([0.3, 0.2, 0.1]) {
        assert!(close(*got, want, 1e-9), "{lens:?}");
    }
    assert!(j.ops.iter().all(|o| o.z == 0.0), "Z stoi bez follow_focus");
    d.layer_mut(0).unwrap().passes = 2;
    assert_eq!(plan(&d).ops.len(), 6);
}

#[test]
fn req_06_013_slices_follow_focus_and_rotate() {
    let d = wedge(ImageMode::Slice, |s| {
        s.depth.slices = 4;
        s.depth.relief = 2.0;
        s.depth.follow_focus = true;
        s.depth.rotate = 90.0;
    });
    let j = plan(&d);
    let z: Vec<f64> = j.ops.iter().map(|o| o.z).collect();
    assert_eq!(z, [0.0, -0.5, -1.0, -1.5]);
    let vertical = |i: usize| {
        op_segs(&j, i)
            .iter()
            .filter(|s| s.power > 0.0)
            .all(|s| close(s.from.x, s.to.x, 1e-9))
    };
    assert!(!vertical(0) && vertical(1) && !vertical(2) && vertical(3));
}

#[test]
fn req_06_014_depth_map_power_follows_depth() {
    let d = wedge(ImageMode::Depth, |_| ());
    let j = plan(&d);
    assert_eq!(j.ops.len(), 1);
    let mut p: Vec<f64> = powered(&j).iter().map(|s| s.power).collect();
    p.sort_by(f64::total_cmp);
    assert_eq!(p.len(), 3, "powierzchnia bez wiązki");
    for (got, want) in p.iter().zip([10.0 + 40.0 / 3.0, 10.0 + 80.0 / 3.0, 50.0]) {
        assert!(close(*got, want, 1e-3), "{p:?}");
    }
}

#[test]
fn req_06_015_depth_16_keeps_fine_steps() {
    // 1000 kolejnych odcieni 16-bitowych mieści się w czterech odcieniach 8-bitowych
    let (mut d, id) = doc(4, 1, ImageMode::Depth16, |_, _| 0);
    assert!(
        plan(&d)
            .warnings
            .iter()
            .any(|w| w.code == "depth_8bit_source" && w.objects == [id]),
        "ostrzeżenie o obrazie 8-bit"
    );
    let px: Vec<u16> = (0..1000).map(|x| 30_000 + x).collect();
    let mut png = std::io::Cursor::new(Vec::new());
    image::ImageBuffer::<image::Luma<u16>, _>::from_raw(1000, 1, px)
        .unwrap()
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let name = d.add_image(png.into_inner().into()).unwrap();
    let set = |d: &mut Document, m: ImageMode| {
        if let Kind::Image {
            source,
            w,
            h,
            settings,
        } = &mut d.find_mut(id).unwrap().kind
        {
            (*source, *w, *h) = (name.clone(), 100.0, 0.1);
            settings.mode = m;
        }
    };
    let levels = |d: &Document| {
        let mut p: Vec<f64> = powered(&plan(d)).iter().map(|s| s.power).collect();
        p.sort_by(f64::total_cmp);
        p.dedup();
        p.len()
    };
    set(&mut d, ImageMode::Depth16);
    assert!(plan(&d).warnings.is_empty());
    assert_eq!(levels(&d), 1000);
    set(&mut d, ImageMode::Depth);
    assert!(levels(&d) <= 5);
}
