//! Dopasowanie do znaczników: znana transformacja musi wrócić z par punktów.

use bc_geom::register::{errors, fit, match_spots, parts, Model, Spot};
use bc_geom::{Affine, Point};

const MARKS: [(f64, f64); 4] = [(10.0, 10.0), (190.0, 12.0), (188.0, 140.0), (9.0, 138.0)];

fn pairs(m: Affine, n: usize) -> Vec<(Point, Point)> {
    MARKS[..n]
        .iter()
        .map(|p| (Point::from(*p), m * Point::from(*p)))
        .collect()
}

fn close(a: Affine, b: Affine) {
    for p in [(0.0, 0.0), (300.0, 0.0), (0.0, 300.0), (300.0, 300.0)] {
        let d = (a * Point::from(p)).distance(b * Point::from(p));
        assert!(d < 1e-6, "{p:?}: {d}");
    }
}

fn turned(deg: f64, k: f64) -> Affine {
    Affine::translate((31.5, -12.25)) * Affine::rotate(deg.to_radians()) * Affine::scale(k)
}

#[test]
fn req_11_012_two_marks_give_rotation_shift_and_scale() {
    for deg in [-179.0, -90.0, -7.5, 0.0, 3.0, 45.0, 120.0] {
        let m = turned(deg, 1.0);
        close(fit(&pairs(m, 2), Model::Rigid).unwrap(), m);
        let m = turned(deg, 1.013);
        close(fit(&pairs(m, 2), Model::Similarity).unwrap(), m);
        // bez zgody na skalę różnica zostaje jako błąd po obu stronach
        let r = fit(&pairs(m, 2), Model::Rigid).unwrap();
        let e = errors(r, &pairs(m, 2));
        assert!((e[0] - e[1]).abs() < 1e-9 && e[0] > 1.0, "{e:?}");
        assert!((parts(r).rotation - deg).abs() < 1e-9);
    }
}

#[test]
fn req_11_013_three_and_four_marks_correct_skew_and_scale() {
    let skew = Affine::new([1.0, 0.0, 3f64.to_radians().tan(), 1.0, 0.0, 0.0]);
    let m = Affine::translate((-20.0, 44.0))
        * Affine::rotate(11f64.to_radians())
        * skew
        * Affine::scale_non_uniform(1.01, 0.985);
    for n in [3, 4] {
        close(fit(&pairs(m, n), Model::Affine).unwrap(), m);
    }
    let p = parts(m);
    assert!((p.rotation - 11.0).abs() < 1e-9, "{p:?}");
    assert!((p.scale[0] - 1.01).abs() < 1e-9 && (p.scale[1] - 0.985).abs() < 1e-9);
    assert!((p.skew - 3.0).abs() < 1e-9, "{p:?}");
    // przy 4 znacznikach pomyłka jednego pomiaru jest widoczna
    let mut wrong = pairs(m, 4);
    wrong[2].1.x += 2.0;
    let e = errors(fit(&wrong, Model::Affine).unwrap(), &wrong);
    assert!(e.iter().all(|v| *v > 0.3), "{e:?}");
    assert!(Model::Affine.measures(4) && !Model::Affine.measures(3));
}

#[test]
fn req_11_013_useless_points_are_refused() {
    let at = |v: &[(f64, f64)]| -> Vec<(Point, Point)> {
        v.iter()
            .map(|p| (Point::from(*p), Point::from(*p)))
            .collect()
    };
    let line = at(&[(0.0, 0.0), (50.0, 50.0), (100.0, 100.0), (150.0, 150.0)]);
    assert!(fit(&line, Model::Affine).is_none());
    assert!(fit(&line, Model::Rigid).is_some());
    assert!(fit(&at(&[(5.0, 5.0), (5.0, 5.0)]), Model::Rigid).is_none());
    assert!(fit(&at(&[(5.0, 5.0)]), Model::Rigid).is_none());
    // odbicie: znaczniki zmierzone w złej kolejności
    let mut m = pairs(Affine::IDENTITY, 3);
    let (a, b) = (m[1].1, m[2].1);
    (m[1].1, m[2].1) = (b, a);
    assert!(fit(&m, Model::Affine).is_none());
    m[0].1.x = f64::NAN;
    assert!(fit(&m, Model::Affine).is_none());
}

fn spots(m: Affine, p: &[(f64, f64)]) -> Vec<Spot> {
    p.iter()
        .map(|p| Spot {
            at: m * Point::from(*p),
            size: 8.0,
        })
        .collect()
}

#[test]
fn req_12_025_unnumbered_marks_are_matched() {
    let design = spots(
        Affine::IDENTITY,
        &[(10.0, 10.0), (190.0, 10.0), (10.0, 140.0)],
    );
    let m = turned(14.0, 1.004);
    // kolejność inna niż w projekcie i śmieci dookoła
    let mut seen = spots(
        m,
        &[(10.0, 140.0), (77.0, 60.0), (190.0, 10.0), (10.0, 10.0)],
    );
    seen.push(Spot {
        at: Point::new(3.0, 3.0),
        size: 40.0,
    });
    let r = match_spots(&design, &seen).unwrap();
    assert_eq!(r.found, vec![Some(3), Some(2), Some(0)]);
    assert!(!r.ambiguous);
    // cztery rogi prostokąta pasują też po obrocie o 180°
    let four = [(10.0, 10.0), (190.0, 10.0), (190.0, 140.0), (10.0, 140.0)];
    let r = match_spots(&spots(Affine::IDENTITY, &four), &spots(m, &four)).unwrap();
    assert_eq!(r.found, vec![Some(0), Some(1), Some(2), Some(3)]);
    assert!(r.ambiguous);
    // jednego z czterech nie widać
    let r = match_spots(&spots(Affine::IDENTITY, &four), &spots(m, &four[..3])).unwrap();
    assert_eq!(r.found, vec![Some(0), Some(1), Some(2), None]);
    // inny układ albo jeden znacznik to za mało
    let other = [(0.0, 0.0), (50.0, 0.0), (0.0, 50.0)];
    assert!(match_spots(&design, &spots(m, &other)).is_none());
    assert!(match_spots(&design, &spots(m, &four[..1])).is_none());
}
