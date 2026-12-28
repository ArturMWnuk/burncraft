//! Trasowanie (ADR 0018 §3): znane kształty z tolerancją odległości.

use bc_doc::ImageSettings;
use bc_geom::{BezPath, Point, Shape};
use bc_image::{decode, encode, trace, Decoded, OutFormat, TraceOptions, Traced};
use std::sync::Arc;

fn src(w: u32, h: u32, f: impl Fn(f64, f64) -> u8) -> Arc<Decoded> {
    let px: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| f(f64::from(x) + 0.5, f64::from(y) + 0.5))
        .collect();
    Arc::new(decode(&encode(&px, w, h, 254.0, OutFormat::Png).unwrap()).unwrap())
}

fn run(d: &Arc<Decoded>, o: TraceOptions) -> Traced {
    trace(d, &ImageSettings::default(), &o).unwrap()
}

fn o() -> TraceOptions {
    TraceOptions::default()
}

/// Największa odległość punktów ścieżki od funkcji odległości.
fn deviation(p: &BezPath, dist: impl Fn(Point) -> f64) -> f64 {
    bc_geom::flatten(p, 0.01)
        .iter()
        .flatten()
        .map(|&q| dist(q).abs())
        .fold(0.0, f64::max)
}

fn disc(cx: f64, cy: f64, r: f64) -> impl Fn(f64, f64) -> bool {
    move |x, y| (x - cx).hypot(y - cy) < r
}

fn bw(on: bool) -> u8 {
    if on {
        0
    } else {
        255
    }
}

#[test]
fn req_06_033_threshold_outlines_dark_area() {
    let c = disc(50.0, 40.0, 30.0);
    let t = run(&src(100, 80, |x, y| bw(c(x, y))), o());
    assert_eq!(bc_geom::subpath_count(&t.path), 1);
    let e = deviation(&t.path, |q| q.distance(Point::new(50.0, 40.0)) - 30.0);
    assert!(e < 0.8, "odchyłka {e} px");
    assert!((t.path.area().abs() - 2827.4).abs() < 40.0);
    // odcienie: próg decyduje, które pole jest trasowane
    let d = src(90, 30, |x, _| {
        if x < 30.0 {
            50
        } else if x < 60.0 {
            120
        } else {
            220
        }
    });
    let width = |threshold| {
        let t = run(&d, TraceOptions { threshold, ..o() });
        t.path.bounding_box().width()
    };
    assert!((width(80) - 30.0).abs() < 0.6);
    assert!((width(180) - 60.0).abs() < 0.6);
    // prostokąt: cztery proste i ostre narożniki
    let d = src(60, 50, |x, y| {
        bw((10.0..50.0).contains(&x) && (10.0..40.0).contains(&y))
    });
    let t = run(&d, o());
    assert_eq!(t.nodes, 4, "{}", t.path.to_svg());
    let e = deviation(&t.path, |q| {
        (q.x - 10.0)
            .abs()
            .min((q.x - 50.0).abs())
            .min((q.y - 10.0).abs())
            .min((q.y - 40.0).abs())
    });
    assert!(e < 0.1, "{e}");
    assert!((t.path.area().abs() - 1200.0).abs() < 2.0);
    // otwór jest osobnym konturem w przeciwnym kierunku
    let (a, b) = (disc(40.0, 40.0, 30.0), disc(40.0, 40.0, 12.0));
    let t = run(&src(80, 80, |x, y| bw(a(x, y) && !b(x, y))), o());
    assert_eq!(bc_geom::subpath_count(&t.path), 2);
    assert!((t.path.area().abs() - 2375.0).abs() < 40.0);
}

#[test]
fn req_06_034_cutoff_selects_band() {
    let d = src(90, 30, |x, _| {
        if x < 30.0 {
            20
        } else if x < 60.0 {
            120
        } else {
            250
        }
    });
    let t = run(
        &d,
        TraceOptions {
            threshold: 200,
            cutoff: 70,
            ..o()
        },
    );
    let b = t.path.bounding_box();
    assert!(
        (b.x0 - 30.0).abs() < 0.6 && (b.x1 - 60.0).abs() < 0.6,
        "{b:?}"
    );
    let bad = TraceOptions {
        threshold: 70,
        cutoff: 70,
        ..o()
    };
    assert!(trace(&d, &ImageSettings::default(), &bad).is_err());
}

#[test]
fn req_06_035_smoothness_rounds_corners() {
    let d = src(60, 60, |x, y| {
        bw((10.0..50.0).contains(&x) && (10.0..50.0).contains(&y))
    });
    let gap = |smoothness| {
        let t = run(
            &d,
            TraceOptions {
                smoothness,
                optimize: 1.0,
                ..o()
            },
        );
        bc_geom::flatten(&t.path, 0.01)
            .iter()
            .flatten()
            .map(|q| q.distance(Point::new(10.0, 10.0)))
            .fold(f64::MAX, f64::min)
    };
    assert!(gap(0.0) < 0.1);
    assert!(gap(100.0) > 0.3, "{}", gap(100.0));
}

#[test]
fn req_06_036_optimize_reduces_nodes_within_tolerance() {
    let shape = |x: f64, y: f64| {
        let a = (y - 100.0).atan2(x - 100.0);
        bw((x - 100.0).hypot(y - 100.0) < 60.0 + 12.0 * (5.0 * a).sin())
    };
    let d = src(200, 200, shape);
    let t = |optimize| run(&d, TraceOptions { optimize, ..o() });
    let (fine, coarse) = (t(0.2), t(1.5));
    assert!(
        coarse.nodes * 2 < fine.nodes,
        "{} {}",
        coarse.nodes,
        fine.nodes
    );
    let dist = |q: Point| {
        let a = (q.y - 100.0).atan2(q.x - 100.0);
        q.distance(Point::new(100.0, 100.0)) - 60.0 - 12.0 * (5.0 * a).sin()
    };
    assert!(deviation(&coarse.path, dist) < 3.0);
    assert!(deviation(&fine.path, dist) < 1.2);
    assert!(coarse.nodes <= 30, "{}", coarse.nodes);
}

#[test]
fn req_06_037_ignore_small_objects() {
    let (a, b, c) = (
        disc(30.0, 30.0, 15.0),
        disc(60.0, 10.0, 2.0),
        disc(30.0, 30.0, 2.0),
    );
    let d = src(80, 60, |x, y| bw((a(x, y) && !c(x, y)) || b(x, y)));
    let n = |ignore| bc_geom::subpath_count(&run(&d, TraceOptions { ignore, ..o() }).path);
    assert_eq!(n(0), 3);
    // znika i kropka, i mały otwór
    assert_eq!(n(40), 1);
}

#[test]
fn req_06_038_centerline() {
    // kreska grubości 6 px wzdłuż łuku
    let d = src(120, 80, |x, y| {
        let r = (x - 60.0).hypot(y - 80.0);
        bw((r - 50.0).abs() < 3.0 && y < 70.0)
    });
    let line = TraceOptions {
        centerline: true,
        ..o()
    };
    let t = run(&d, line.clone());
    assert_eq!(bc_geom::subpath_count(&t.path), 1, "{}", t.path.to_svg());
    assert!(!bc_geom::is_closed(&t.path));
    let e = deviation(&t.path, |q| q.distance(Point::new(60.0, 80.0)) - 50.0);
    assert!(e < 1.2, "{e}");
    assert!(bc_geom::path_length(&t.path) > 110.0);
    // krzyżyk: cztery ramiona ze wspólnym środkiem, bez krótkich odrostów
    let d = src(80, 80, |x, y| {
        bw(((x - 40.0).abs() < 3.0 || (y - 40.0).abs() < 3.0)
            && (8.0..72.0).contains(&x)
            && (8.0..72.0).contains(&y))
    });
    let t = run(&d, line.clone());
    assert!(bc_geom::subpath_count(&t.path) <= 4, "{}", t.path.to_svg());
    let e = deviation(&t.path, |q| (q.x - 40.0).abs().min((q.y - 40.0).abs()));
    assert!(e < 1.0, "{e}");
    // pierścień daje zamkniętą linię
    let (a, b) = (disc(40.0, 40.0, 30.0), disc(40.0, 40.0, 25.0));
    let t = run(&src(80, 80, |x, y| bw(a(x, y) && !b(x, y))), line);
    assert_eq!(bc_geom::subpath_count(&t.path), 1);
    assert!(bc_geom::is_closed(&t.path));
}

#[test]
fn req_06_038_sketch_under_uneven_light() {
    // tło od 90 do 250, kreska o 60 ciemniejsza: jeden próg nie wystarcza
    let line = |y: f64| (y - 30.0).abs() < 2.0;
    let d = src(200, 60, |x, y| {
        (90.0 + x * 0.8 - if line(y) { 60.0 } else { 0.0 }) as u8
    });
    let t = run(
        &d,
        TraceOptions {
            sketch: true,
            centerline: true,
            ignore: 20,
            ..o()
        },
    );
    let b = t.path.bounding_box();
    assert!(b.width() > 180.0 && b.height() < 4.0, "{b:?}");
}

#[test]
fn trace_uses_corrections_crop_and_mask() {
    let c = disc(20.0, 20.0, 10.0);
    let d = src(80, 40, |x, y| bw(c(x, y)));
    let s = ImageSettings {
        negative: true,
        ..Default::default()
    };
    // negatyw: tło z otworem
    assert_eq!(
        bc_geom::subpath_count(&trace(&d, &s, &o()).unwrap().path),
        2
    );
    let s = ImageSettings {
        crop: Some([20, 0, 60, 40]),
        ..Default::default()
    };
    let b = trace(&d, &s, &o()).unwrap().path.bounding_box();
    // układ przyciętego obrazu: połowa koła od lewej krawędzi
    assert!(b.x0.abs() < 0.1 && (b.x1 - 10.0).abs() < 0.8, "{b:?}");
    // pusty obraz to zrozumiały wynik, nie błąd
    let t = run(&src(10, 10, |_, _| 255), o());
    assert_eq!((t.nodes, t.path.elements().len()), (0, 0));
}
