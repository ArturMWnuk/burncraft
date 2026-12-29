//! Kalibracja obiektywu i wyrównanie na sztucznych zdjęciach o znanej geometrii.

mod common;

use bc_camera::align::{bed_image, undistort, AlignMethod, Alignment, Bed, Look};
use bc_camera::detect::{find_pattern, tags, Pattern, PatternKind};
use bc_camera::frame::Frame;
use bc_camera::lens::{calibrate, Grade, Lens, LensModel, View};
use bc_camera::CameraError;
use common::*;

fn pattern(kind: PatternKind, cols: u32, rows: u32, step: f64) -> Pattern {
    Pattern {
        kind,
        cols,
        rows,
        step,
    }
}

fn views(
    eye: &Eye,
    poses: &[Pose],
    p: &Pattern,
    color: impl Fn([f64; 2]) -> [f64; 3],
) -> Vec<View> {
    poses
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let f = eye.shoot(k, &color);
            find_pattern(&f.gray(), p).unwrap_or_else(|e| panic!("ujęcie {i}: {e}"))
        })
        .collect()
}

/// Największa różnica między obiektywem policzonym a prawdziwym, w pikselach, w części kadru
/// objętej wzorcem.
fn worst(lens: &Lens, eye: &Eye, reach: f64) -> f64 {
    let mut e = 0.0f64;
    for i in -8..=8 {
        for j in -6..=6 {
            let d = [f64::from(i) / 8.0 * reach, f64::from(j) / 8.0 * reach];
            let (a, b) = (lens.project(d), eye.see(d[0], d[1]));
            e = e.max((a[0] - b[0]).hypot(a[1] - b[1]));
        }
    }
    e
}

#[test]
fn req_12_012_chessboard_recovers_the_lens() {
    let eye = Eye::standard();
    let p = pattern(PatternKind::Chessboard, 10, 7, 20.0);
    let v = views(&eye, &poses(260.0, 60.0), &p, chessboard(10, 7, 20.0));
    assert!(v.iter().all(|v| v.len() == 9 * 6));
    let l = calibrate(&v, eye.size, None).unwrap();
    let q = l.quality.clone().unwrap();
    assert_eq!(l.model, LensModel::Standard, "{q:?}");
    assert!(q.rms < 0.25, "{q:?}");
    assert_eq!(q.grade, Grade::Good, "{q:?}");
    assert!((l.f[0] / eye.f - 1.0).abs() < 0.01, "{l:?}");
    assert!(worst(&l, &eye, 0.5) < 1.5, "{} {l:?}", worst(&l, &eye, 0.5));
}

#[test]
fn req_12_012_chessboard_needs_the_whole_pattern_and_several_views() {
    let eye = Eye::standard();
    let p = pattern(PatternKind::Chessboard, 10, 7, 20.0);
    // część wzorca poza kadrem
    let f = eye.shoot(
        &Pose {
            rx: 0.0,
            ry: 0.0,
            rz: 0.0,
            t: [150.0, 0.0, 260.0],
        },
        chessboard(10, 7, 20.0),
    );
    assert!(matches!(
        find_pattern(&f.gray(), &p),
        Err(CameraError::NotFound(_))
    ));
    let f = eye.shoot(&poses(260.0, 60.0)[0], chessboard(10, 7, 20.0));
    // inny wzorzec niż podany
    assert!(find_pattern(&f.gray(), &pattern(PatternKind::Chessboard, 9, 7, 20.0)).is_err());
    let v = find_pattern(&f.gray(), &p).unwrap();
    assert!(calibrate(&[v.clone(), v.clone()], eye.size, None).is_err());
    // trzy takie same ujęcia: kalibracja bez wartości musi dostać złą ocenę
    if let Ok(l) = calibrate(&[v.clone(), v.clone(), v], eye.size, None) {
        assert_eq!(l.quality.unwrap().grade, Grade::Poor);
    }
}

#[test]
fn req_12_013_dots_recover_a_fisheye_lens() {
    let eye = Eye::fisheye();
    let p = pattern(PatternKind::Dots, 11, 8, 20.0);
    let v = views(&eye, &poses(150.0, 55.0), &p, dots(11, 8, 20.0));
    assert!(v.iter().all(|v| v.len() == 88));
    let l = calibrate(&v, eye.size, None).unwrap();
    let q = l.quality.clone().unwrap();
    assert_eq!(l.model, LensModel::Fisheye, "{q:?}");
    assert!(q.rms < 0.4, "{q:?}");
    assert!((l.f[0] / eye.f - 1.0).abs() < 0.02, "{l:?}");
    assert!(worst(&l, &eye, 0.9) < 3.0, "{} {l:?}", worst(&l, &eye, 0.9));
}

#[test]
fn req_12_014_apriltag_grid_recovers_the_lens_and_reports_quality() {
    let eye = Eye::standard();
    let p = pattern(PatternKind::Apriltag, 6, 4, 32.0);
    let sheet = |list: std::ops::Range<usize>| {
        marks(
            list.map(|id| Mark {
                family: "36h11",
                id,
                at: [
                    (id % 6) as f64 * 32.0 + 3.2 - 96.0,
                    (id / 6) as f64 * 32.0 + 3.2 - 64.0,
                ],
                side: 25.6,
            })
            .collect(),
            false,
        )
    };
    // przy tym wzorcu część znaczników może wyjść poza kadr
    let v = views(&eye, &poses(240.0, 70.0), &p, sheet(0..24));
    let l = calibrate(&v, eye.size, None).unwrap();
    let q = l.quality.clone().unwrap();
    assert!(q.rms < 0.4, "{q:?}");
    assert!((l.f[0] / eye.f - 1.0).abs() < 0.015, "{l:?}");
    assert!(worst(&l, &eye, 0.5) < 2.0, "{} {l:?}", worst(&l, &eye, 0.5));
    // wynik jakości: błąd, pokrycie kadru, pochylenie i liczba punktów
    assert_eq!(q.views, 9);
    assert!(
        q.points > 9 * 60 && q.coverage > 0.6 && q.tilt > 30.0,
        "{q:?}"
    );
    assert_ne!(q.grade, Grade::Poor);
}

#[test]
fn req_12_016_tags_are_read_in_every_orientation_and_in_negative() {
    let eye = Eye::standard();
    for (family, id) in [
        ("36h11", 17),
        ("25h9", 3),
        ("16h5", 5),
        ("4x4", 7),
        ("6x6", 41),
        ("aruco", 100),
    ] {
        for (rz, negative) in [(0.0, false), (90.0, true), (200.0, false)] {
            let pose = Pose {
                rx: 20.0,
                ry: -15.0,
                rz,
                t: [10.0, 5.0, 300.0],
            };
            let f = eye.shoot(
                &pose,
                marks(
                    vec![Mark {
                        family,
                        id,
                        at: [-20.0, -20.0],
                        side: 40.0,
                    }],
                    negative,
                ),
            );
            let t = tags(&f.gray(), &[family]);
            assert_eq!(t.len(), 1, "{family} {rz} {negative}: {t:?}");
            assert_eq!((t[0].id, t[0].errors), (id, 0));
            let want = [[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]];
            for (c, w) in t[0].corners.iter().zip(want) {
                let e = eye.plane(&pose, w);
                let d = (c[0] - e[0]).hypot(c[1] - e[1]);
                assert!(d < 0.6, "{family} {rz}: {d}");
            }
        }
    }
    // zdjęcie bez znaczników
    let f = eye.shoot(&poses(260.0, 0.0)[1], chessboard(10, 7, 20.0));
    assert!(tags(&f.gray(), &["36h11", "4x4"]).is_empty());
}

/// Kamera nad stołem 400 × 300 mm; y stołu rośnie do góry.
fn table() -> (Eye, Pose) {
    (
        Eye::standard(),
        Pose {
            rx: 180.0 - 12.0,
            ry: 6.0,
            rz: 3.0,
            t: [0.0, 0.0, 420.0],
        },
    )
}

/// Punkt stołu (0–400, 0–300) → płaszczyzna sceny ze środkiem w zerze.
fn on_table(p: [f64; 2]) -> [f64; 2] {
    [p[0] - 200.0, p[1] - 150.0]
}

fn true_lens(e: &Eye) -> Lens {
    Lens {
        f: [e.f; 2],
        c: e.c,
        k: [e.k[0], e.k[1], 0.0, 0.0],
        ..Lens::plain(e.size)
    }
}

#[test]
fn req_12_015_clicks_place_the_camera_over_the_bed() {
    let (eye, pose) = table();
    let l = true_lens(&eye);
    let marks = [
        [20.0, 20.0],
        [380.0, 20.0],
        [380.0, 280.0],
        [20.0, 280.0],
        [200.0, 150.0],
    ];
    // kliknięcia z błędem do 1 piksela
    let slip = [
        [0.6, -0.4],
        [-0.5, 0.7],
        [0.3, 0.8],
        [-0.8, -0.3],
        [0.2, 0.1],
    ];
    let pairs: Vec<_> = marks
        .iter()
        .zip(slip)
        .map(|(m, s)| {
            let p = eye.plane(&pose, on_table(*m));
            ([p[0] + s[0], p[1] + s[1]], *m)
        })
        .collect();
    let a = Alignment::fit(Some(&l), eye.size, &pairs, AlignMethod::Points).unwrap();
    assert!(a.max.unwrap() < 1.0 && a.rms.unwrap() > 0.0, "{a:?}");
    // cztery punkty nie dają miary błędu
    let four = Alignment::fit(Some(&l), eye.size, &pairs[..4], AlignMethod::Points).unwrap();
    assert_eq!((four.rms, four.max), (None, None));
    // punkty na jednej prostej i za mało punktów
    let line: Vec<_> = (0..5)
        .map(|i| {
            let m = [50.0 + 60.0 * f64::from(i), 100.0];
            (eye.plane(&pose, on_table(m)), m)
        })
        .collect();
    assert!(Alignment::fit(Some(&l), eye.size, &line, AlignMethod::Points).is_err());
    assert!(Alignment::fit(Some(&l), eye.size, &pairs[..3], AlignMethod::Points).is_err());
}

/// Kolor zależny od miejsca na stole: sprawdza, czy obraz stołu trafia we właściwe miejsca.
fn paint(p: [f64; 2]) -> [f64; 3] {
    let [x, y] = [p[0] + 200.0, p[1] + 150.0];
    if !(0.0..=400.0).contains(&x) || !(0.0..=300.0).contains(&y) {
        return [90.0; 3];
    }
    [40.0 + x * 0.5, 40.0 + y * 0.6, 100.0]
}

fn check_bed(img: &bc_camera::align::Rgba, bed: Bed, tolerance: f64) -> usize {
    let mut seen = 0;
    for y in (0..img.h).step_by(7) {
        for x in (0..img.w).step_by(7) {
            let i = ((y * img.w + x) * 4) as usize;
            let px = &img.data[i..i + 4];
            let mm = [
                bed.bbox[0] + (f64::from(x) + 0.5) / bed.px_per_mm,
                bed.bbox[3] - (f64::from(y) + 0.5) / bed.px_per_mm,
            ];
            let near = |v: f64, hi: f64| v < 6.0 || v > hi - 6.0;
            if px[3] == 0 || near(mm[0], 400.0) || near(mm[1], 300.0) {
                continue;
            }
            seen += 1;
            let want = [40.0 + mm[0] * 0.5, 40.0 + mm[1] * 0.6];
            for k in 0..2 {
                let d = (f64::from(px[k]) - want[k]).abs();
                assert!(d < tolerance, "{mm:?}: {px:?} {want:?}");
            }
        }
    }
    seen
}

fn aligned(eye: &Eye, pose: &Pose, l: &Lens) -> Alignment {
    let pairs: Vec<_> = [
        [20.0, 20.0],
        [380.0, 20.0],
        [380.0, 280.0],
        [20.0, 280.0],
        [200.0, 150.0],
    ]
    .iter()
    .map(|m| (eye.plane(pose, on_table(*m)), *m))
    .collect();
    Alignment::fit(Some(l), eye.size, &pairs, AlignMethod::Points).unwrap()
}

#[test]
fn req_12_022_rectified_picture_shows_the_bed_in_millimetres() {
    let (eye, pose) = table();
    let l = true_lens(&eye);
    let a = aligned(&eye, &pose, &l);
    assert!(a.max.unwrap() < 0.01, "{a:?}");
    let f = eye.shoot(&pose, paint);
    let bed = Bed::fit([0.0, 0.0, 400.0, 300.0], 800).unwrap();
    assert_eq!(bed.size(), [800, 600]);
    let look = Look {
        frame: &f,
        lens: Some(&l),
        alignment: &a,
        offset: [0.0; 2],
    };
    let img = bed_image(&[look], bed, 0.0).unwrap();
    // 1 mm to 0,5–0,6 poziomu jasności, a szum ma ±3 poziomy
    assert!(check_bed(&img, bed, 6.0) > 5000);
    // sama korekcja obiektywu zachowuje rozmiar
    let u = undistort(&f, &l).unwrap();
    assert_eq!([u.w, u.h], eye.size);
    // inna proporcja obrazu niż przy kalibracji
    let small = Frame {
        w: 10,
        h: 10,
        rgb: vec![0; 300],
    };
    assert!(undistort(&small, &l).is_err());
    // ta sama kamera w połowie rozdzielczości
    let half = f.shrink(640);
    assert_eq!([half.w, half.h], [640, 480]);
    let look = Look {
        frame: &half,
        lens: Some(&l),
        alignment: &a,
        offset: [0.0; 2],
    };
    check_bed(&bed_image(&[look], bed, 0.0).unwrap(), bed, 6.0);
}

#[test]
fn req_12_023_material_height_moves_the_picture() {
    let (eye, pose) = table();
    let l = true_lens(&eye);
    let a = aligned(&eye, &pose, &l);
    // punkt na płycie grubości 18 mm; oś z stołu patrzy na kamerę
    let h = a.at_height(Some(&l), 18.0).unwrap();
    for m in [[60.0, 60.0], [330.0, 240.0], [200.0, 40.0]] {
        let p = on_table(m);
        let want = eye.space(&pose, [p[0], p[1], 18.0]);
        let got = l.project(bc_camera::math::apply(&h, m).unwrap());
        let d = (got[0] - want[0]).hypot(got[1] - want[1]);
        assert!(d < 0.5, "{m:?}: {d}");
        // bez poprawki błąd jest wyraźny
        let flat = l.project(bc_camera::math::apply(&a.h, m).unwrap());
        assert!((flat[0] - want[0]).hypot(flat[1] - want[1]) > 1.5, "{m:?}");
    }
    assert!(a.at_height(None, 18.0).is_err());
    assert!(a.at_height(None, 0.0).is_ok());
}

#[test]
fn req_12_011_two_cameras_are_stitched_without_a_seam() {
    let l = true_lens(&Eye::standard());
    let eye = Eye::standard();
    let make = |x: f64| Pose {
        rx: 180.0,
        ry: 0.0,
        rz: 0.0,
        t: [x, 0.0, 250.0],
    };
    let (p1, p2) = (make(100.0), make(-100.0));
    let bed = Bed::fit([0.0, 0.0, 400.0, 300.0], 800).unwrap();
    let place = |p: &Pose, x: f64| {
        let pairs: Vec<_> = [
            [x, 60.0],
            [x + 180.0, 60.0],
            [x + 180.0, 240.0],
            [x, 240.0],
            [x + 90.0, 150.0],
        ]
        .iter()
        .map(|m| (eye.plane(p, on_table(*m)), *m))
        .collect();
        Alignment::fit(Some(&l), eye.size, &pairs, AlignMethod::Points).unwrap()
    };
    let (a1, a2) = (place(&p1, 20.0), place(&p2, 200.0));
    let (f1, f2) = (eye.shoot(&p1, paint), eye.shoot(&p2, paint));
    let look = |f, a| Look {
        frame: f,
        lens: Some(&l),
        alignment: a,
        offset: [0.0; 2],
    };
    let one = check_bed(&bed_image(&[look(&f1, &a1)], bed, 0.0).unwrap(), bed, 6.0);
    let both = bed_image(&[look(&f1, &a1), look(&f2, &a2)], bed, 0.0).unwrap();
    let all = check_bed(&both, bed, 6.0);
    assert!(all as f64 > one as f64 * 1.25, "{one} {all}");
}

#[test]
fn req_12_021_blur_smooths_and_keeps_transparency() {
    let mut i = bc_camera::align::Rgba {
        w: 40,
        h: 20,
        data: (0..800)
            .flat_map(|i| match i % 40 {
                x if x < 10 => [0; 4],
                x if x < 25 => [200, 200, 200, 255],
                _ => [0, 0, 0, 255],
            })
            .collect(),
    };
    i.blur(3);
    let at = |x: usize, y: usize| &i.data[(y * 40 + x) * 4..][..4];
    assert_eq!(at(5, 10), [0; 4]);
    // przezroczyste miejsce nie przyciemnia brzegu
    assert_eq!(at(10, 10), [200, 200, 200, 255]);
    let edge = at(25, 10)[0];
    assert!((60..140).contains(&edge), "{edge}");
    assert_eq!(at(39, 0)[0], 0);
}
