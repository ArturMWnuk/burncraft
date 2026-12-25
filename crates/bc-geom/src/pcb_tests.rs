//! Negatyw miedzi: pola, kompensacja wiązki, pas, odstępy, obrys (REQ-11-039…041).

use crate::ops::{area, boolean, BoolOp};
use crate::pcb::{board_from_strokes, etch_mask, MaskOptions};
use crate::{ellipse_path, rect_path, BezPath, ParamCurveNearest, Point};

fn opt(beam: f64) -> MaskOptions {
    MaskOptions {
        beam,
        clearance: 0.0,
        band: None,
    }
}

fn near(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() < eps, "{a} ≠ {b} (±{eps})");
}

/// Najmniejsza odległość punktu od konturów.
fn dist(p: Point, paths: &[BezPath]) -> f64 {
    paths
        .iter()
        .flat_map(|q| q.segments().collect::<Vec<_>>())
        .map(|s| s.nearest(p, 1e-9).distance_sq.sqrt())
        .fold(f64::MAX, f64::min)
}

#[test]
fn req_11_039_mask_is_board_minus_copper() {
    let board = [rect_path(0., 0., 40., 30., 0.)];
    let copper = [
        rect_path(5., 5., 10., 4., 0.),
        rect_path(12., 6., 10., 2., 0.),
    ];
    // znikoma wiązka: dokładny negatyw; zachodzące kształty miedzi liczą się raz
    let m = etch_mask(&copper, &board, &[], &opt(0.002)).unwrap();
    let cu = 40.0 + 20.0 - 3.0 * 2.0;
    near(m.copper_area, cu, 1e-3);
    near(m.board_area, 1200.0, 1e-3);
    near(m.burn_area, 1200.0 - cu, 1e-3);
    near(area(&m.region), 1200.0 - cu, 0.1);
    near(m.outside_area, 0.0, 1e-6);
    assert!(m.gaps.is_empty());
    // miedź w otworze wylewki zostaje, tło w otworze jest wypalane
    let ring = boolean(
        &[rect_path(5., 5., 20., 20., 0.)],
        &[rect_path(10., 10., 10., 10., 0.)],
        BoolOp::Difference,
    )
    .unwrap();
    let mut cu = ring.clone();
    cu.push(rect_path(13., 13., 4., 4., 0.));
    let m = etch_mask(&cu, &board, &[], &opt(0.002)).unwrap();
    near(area(&m.region), 1200.0 - 300.0 - 16.0, 0.2);
    assert_eq!(m.region.len(), 2, "tło i pierścień wokół pada");
}

#[test]
fn req_11_040_beam_radius_keeps_copper_width() {
    let board = [rect_path(0., 0., 40., 30., 0.)];
    let copper = [
        rect_path(10., 10., 20., 0.5, 0.),
        ellipse_path(10., 10.25, 1., 1.),
    ];
    let beam = 0.2;
    let m = etch_mask(&copper, &board, &[], &opt(beam)).unwrap();
    // żaden punkt toru wiązki nie jest bliżej miedzi niż promień wiązki
    let mut on_edge = 0;
    for p in &m.region {
        for q in crate::flatten(p, 0.001).into_iter().flatten() {
            let d = dist(q, &copper);
            let inside = q.x > 1.0 && q.x < 39.0 && q.y > 1.0 && q.y < 29.0;
            assert!(d > beam / 2.0 - 0.003, "{q:?}: {d}");
            if inside {
                assert!(d < beam / 2.0 + 0.003, "{q:?}: {d}");
                on_edge += 1;
            }
        }
    }
    assert!(on_edge > 20);
    // zapas farby odsuwa tor o tę samą wartość
    let wide = etch_mask(
        &copper,
        &board,
        &[],
        &MaskOptions {
            clearance: 0.1,
            ..opt(beam)
        },
    )
    .unwrap();
    assert!(area(&wide.region) < area(&m.region) - 2.0);
}

#[test]
fn req_11_040_gaps_narrower_than_beam_are_reported() {
    let board = [rect_path(0., 0., 40., 30., 0.)];
    // odstępy: 0,2 mm (poziomo) i 0,5 mm (pionowo)
    let copper = [
        rect_path(5., 5., 10., 5., 0.),
        rect_path(15.2, 5., 10., 5., 0.),
        rect_path(5., 10.5, 10., 5., 0.),
    ];
    let m = etch_mask(&copper, &board, &[], &opt(0.1)).unwrap();
    assert!(m.gaps.is_empty());
    near(m.min_gap.unwrap(), 0.2, 1e-3);
    // wiązka dokładnie tak szeroka jak odstęp jeszcze przechodzi
    let m = etch_mask(&copper, &board, &[], &opt(0.2)).unwrap();
    assert!(m.gaps.is_empty(), "{:?}", m.gaps);
    assert_eq!(m.region.len(), 1);
    let m = etch_mask(&copper, &board, &[], &opt(0.3)).unwrap();
    assert_eq!(m.gaps.len(), 1);
    near(m.gaps[0].gap, 0.2, 1e-3);
    near(m.gaps[0].at.x, 15.1, 1e-3);
    assert!(m.gaps[0].at.y > 4.99 && m.gaps[0].at.y < 10.01);
    let m = etch_mask(&copper, &board, &[], &opt(0.6)).unwrap();
    assert_eq!(m.gaps.len(), 3, "także po skosie: {:?}", m.gaps);
    // wcięcie w jednym obszarze miedzi nie jest zwarciem
    let notch = boolean(
        &[rect_path(5., 5., 10., 5., 0.)],
        &[rect_path(9.9, 6., 0.2, 9., 0.)],
        BoolOp::Difference,
    )
    .unwrap();
    assert!(etch_mask(&notch, &board, &[], &opt(0.6))
        .unwrap()
        .gaps
        .is_empty());
}

#[test]
fn req_11_041_band_around_copper_only() {
    let board = [rect_path(0., 0., 40., 30., 0.)];
    let copper = [rect_path(10., 10., 10., 10., 0.)];
    let o = MaskOptions {
        band: Some(1.0),
        ..opt(0.2)
    };
    let m = etch_mask(&copper, &board, &[], &o).unwrap();
    // tor: od 0,1 do 0,9 mm od miedzi (wypalony pas 1 mm), zaokrąglone rogi
    let ring = |d: f64| 100.0 + 40.0 * d + std::f64::consts::PI * d * d;
    near(area(&m.region), ring(0.9) - ring(0.1), 0.1);
    near(m.burn_area, ring(1.0) - 100.0, 0.01);
    // pas nie wychodzi poza płytkę
    let edge = [rect_path(0.5, 10., 10., 10., 0.)];
    let m = etch_mask(&edge, &board, &[], &o).unwrap();
    for p in &m.region {
        assert!(crate::bbox(p).unwrap().x0 > -1e-6);
    }
    // pas nie szerszy od wiązki nie ma toru
    assert!(etch_mask(
        &copper,
        &board,
        &[],
        &MaskOptions {
            band: Some(0.2),
            ..opt(0.2)
        }
    )
    .is_err());
}

#[test]
fn req_11_041_drill_marks_open_paint_on_pads() {
    let board = [rect_path(0., 0., 40., 30., 0.)];
    let copper = [ellipse_path(20., 15., 2., 2.)];
    let marks = [ellipse_path(20., 15., 0.3, 0.3)];
    let base = area(&etch_mask(&copper, &board, &[], &opt(0.1)).unwrap().region);
    let m = etch_mask(&copper, &board, &marks, &opt(0.1)).unwrap();
    let r: f64 = 0.25;
    near(area(&m.region) - base, std::f64::consts::PI * r * r, 0.005);
    // punkt mniejszy od wiązki daje pojedynczą kropkę, a nie znika
    let m = etch_mask(&copper, &board, &marks, &opt(0.8)).unwrap();
    assert!(m.region.iter().any(|p| {
        let b = crate::bbox(p).unwrap();
        b.width() < 0.1 && (b.center() - Point::new(20., 15.)).hypot() < 0.01
    }));
}

#[test]
fn req_11_039_board_from_outline_strokes() {
    let pen = 0.05;
    let seg = |a: (f64, f64), b: (f64, f64)| {
        // pisak kwadratowy: wystarczy do sprawdzenia konturu
        let (x0, x1) = (a.0.min(b.0) - pen / 2., a.0.max(b.0) + pen / 2.);
        let (y0, y1) = (a.1.min(b.1) - pen / 2., a.1.max(b.1) + pen / 2.);
        rect_path(x0, y0, x1 - x0, y1 - y0, 0.)
    };
    let frame = |x: f64, y: f64, w: f64, h: f64| {
        vec![
            seg((x, y), (x + w, y)),
            seg((x + w, y), (x + w, y + h)),
            seg((x, y + h), (x + w, y + h)),
            seg((x, y), (x, y + h)),
        ]
    };
    let mut s = frame(0., 0., 40., 30.);
    let b = board_from_strokes(&s, pen).unwrap();
    near(area(&b), 1200.0, 0.01);
    let bb = crate::bbox(&b[0]).unwrap();
    near(bb.x0, 0.0, 1e-3);
    near(bb.y1, 30.0, 1e-3);
    // wycięcie wewnątrz płytki
    s.extend(frame(10., 10., 5., 5.));
    near(area(&board_from_strokes(&s, pen).unwrap()), 1175.0, 0.01);
    // kontur otwarty: błąd zamiast pustej płytki
    s.remove(0);
    s.truncate(3);
    assert!(board_from_strokes(&s, pen).is_err());
}

#[test]
fn req_11_039_invalid_options_are_errors() {
    let board = [rect_path(0., 0., 40., 30., 0.)];
    let cu = [rect_path(10., 10., 10., 10., 0.)];
    for beam in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(etch_mask(&cu, &board, &[], &opt(beam)).is_err());
    }
    assert!(
        etch_mask(&[], &board, &[], &opt(0.1)).is_err(),
        "brak miedzi"
    );
    assert!(etch_mask(&cu, &[], &[], &opt(0.1)).is_err(), "brak płytki");
    let m = etch_mask(&cu, &[rect_path(15., 10., 20., 10., 0.)], &[], &opt(0.1)).unwrap();
    near(m.outside_area, 50.0, 1e-3);
}
