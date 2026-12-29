//! Obraz stołu w Print & Cut: znaczniki bez numerów, obrys i obrót arkusza, wycięte miejsca,
//! śledzenie przesunięcia i kamera na głowicy. Położenia są znane, bo obrazy rysuje test.

mod common;

use bc_camera::align::{bed_image, AlignMethod, Alignment, Bed, Look, Mosaic, Rgba};
use bc_camera::marks::spots;
use bc_camera::stock::{area, sheets, track, Options};
use bc_camera::CameraError;
use common::{Eye, Pose, P2};

const BED: [f64; 4] = [0.0, 0.0, 300.0, 200.0];

/// Obraz stołu z jasnością podaną w mm; każdy piksel to średnia z 16 próbek i szum ±3.
fn paint(ppm: f64, color: impl Fn(P2) -> f64) -> (Rgba, Bed) {
    let bed = Bed {
        bbox: BED,
        px_per_mm: ppm,
    };
    let [w, h] = bed.size();
    let mut noise = 5u32;
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut s = 0.0;
            for k in 0..16 {
                let q = [
                    (f64::from(x) + (f64::from(k % 4) + 0.5) / 4.0) / ppm,
                    BED[3] - (f64::from(y) + (f64::from(k / 4) + 0.5) / 4.0) / ppm,
                ];
                s += color(q) / 16.0;
            }
            noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
            let v = (s + f64::from(noise >> 24) / 255.0 * 6.0 - 3.0).clamp(0.0, 255.0) as u8;
            data.extend([v, v, v, 255]);
        }
    }
    (Rgba { w, h, data }, bed)
}

/// Punkt stołu → układ arkusza obróconego o `deg` wokół `at`.
fn local(p: P2, at: P2, deg: f64) -> P2 {
    let (s, c) = deg.to_radians().sin_cos();
    let d = [p[0] - at[0], p[1] - at[1]];
    [d[0] * c + d[1] * s, d[1] * c - d[0] * s]
}

fn global(p: P2, at: P2, deg: f64) -> P2 {
    let (s, c) = deg.to_radians().sin_cos();
    [at[0] + p[0] * c - p[1] * s, at[1] + p[0] * s + p[1] * c]
}

fn inside(p: P2, w: f64, h: f64) -> bool {
    p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= w && p[1] <= h
}

/// Stół z ażurem: ciemne oczka co 8 mm.
fn honeycomb(p: P2) -> f64 {
    let q = [p[0].rem_euclid(8.0) - 4.0, p[1].rem_euclid(8.0) - 4.0];
    if q[0].hypot(q[1]) < 3.0 {
        40.0
    } else {
        62.0
    }
}

fn gap(a: P2, b: P2) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[test]
fn req_12_025_crosses_and_dots_are_found_to_a_tenth_of_a_mm() {
    let marks = [
        ([40.3, 30.7], 0.0),
        ([250.2, 41.1], 9.0),
        ([61.9, 160.4], -31.0),
    ];
    let dot: P2 = [200.6, 150.3];
    let (img, bed) = paint(6.0, |p| {
        let cross = marks.iter().any(|(at, deg)| {
            let q = local(p, *at, *deg);
            (q[0].abs() < 5.0 && q[1].abs() < 0.25) || (q[1].abs() < 5.0 && q[0].abs() < 0.25)
        });
        // linia, litera L i kwadrat nie są znacznikami
        let other = (p[0] > 100.0 && p[0] < 180.0 && (p[1] - 100.0).abs() < 0.3)
            || (inside([p[0] - 120.0, p[1] - 20.0], 12.0, 12.0) && (p[0] < 120.6 || p[1] < 20.6))
            || inside([p[0] - 220.0, p[1] - 90.0], 9.0, 9.0);
        if cross || other || gap(p, dot) < 3.0 {
            30.0
        } else {
            210.0
        }
    });
    let mm = |p: P2| [p[0] / bed.px_per_mm, BED[3] - p[1] / bed.px_per_mm];
    let seen = spots(&img);
    assert_eq!(seen.len(), 4, "{seen:?}");
    for (at, size) in marks.iter().map(|m| (m.0, 10.0)).chain([(dot, 6.0)]) {
        let s = seen
            .iter()
            .min_by(|a, b| gap(mm(a.at), at).total_cmp(&gap(mm(b.at), at)))
            .unwrap();
        assert!(gap(mm(s.at), at) < 0.1, "{at:?}: {:?}", mm(s.at));
        let got = s.size / bed.px_per_mm;
        assert!((got / size - 1.0).abs() < 0.12, "{size}: {got}");
    }
}

#[test]
fn req_15_077_outline_and_angle_of_a_sheet() {
    for deg in [0.0, 6.5, -17.0, 41.0] {
        let at = [90.0, 40.0];
        let (img, bed) = paint(3.0, |p| {
            if inside(local(p, at, deg), 120.0, 80.0) {
                185.0
            } else {
                honeycomb(p)
            }
        });
        let s = sheets(&img, None, bed, &Options::default()).unwrap();
        assert_eq!(s.len(), 1);
        let s = &s[0];
        assert!(s.rectangular && !s.clipped && s.holes.is_empty(), "{s:?}");
        assert!((s.rect.angle - deg).abs() < 0.1, "{deg}: {}", s.rect.angle);
        assert!((s.rect.size[0] - 120.0).abs() < 0.4, "{:?}", s.rect.size);
        assert!((s.rect.size[1] - 80.0).abs() < 0.4, "{:?}", s.rect.size);
        for (i, c) in [[0.0, 0.0], [120.0, 0.0], [120.0, 80.0], [0.0, 80.0]]
            .iter()
            .enumerate()
        {
            let e = gap(s.rect.corners[i], global(*c, at, deg));
            assert!(e < 0.3, "{deg}, róg {i}: {e}");
        }
        assert!((s.area / 9600.0 - 1.0).abs() < 0.01, "{}", s.area);
        assert!((area(&s.outline).abs() / s.area - 1.0).abs() < 0.01);
        assert!(s.outline.len() < 40, "{}", s.outline.len());
    }
}

#[test]
fn req_12_026_cut_out_places_are_holes() {
    let at = [60.0, 50.0];
    let hole =
        |q: P2| gap(q, [40.0, 40.0]) < 15.0 || inside([q[0] - 80.0, q[1] - 20.0], 30.0, 40.0);
    let sheet = |p: P2| {
        let q = local(p, at, 8.0);
        // wycięcie przy brzegu zmienia obrys, a nie jest dziurą
        inside(q, 160.0, 90.0) && !inside([q[0] - 130.0, q[1] - 60.0], 30.0, 30.0)
    };
    let (img, bed) = paint(3.0, |p| {
        if sheet(p) && !hole(local(p, at, 8.0)) {
            190.0
        } else {
            honeycomb(p)
        }
    });
    let s = sheets(&img, None, bed, &Options::default()).unwrap();
    assert_eq!(s.len(), 1);
    let s = &s[0];
    assert_eq!(s.holes.len(), 2);
    let mut h: Vec<f64> = s.holes.iter().map(|h| area(h).abs()).collect();
    h.sort_by(f64::total_cmp);
    assert!(
        (h[0] - 706.9).abs() < 20.0 && (h[1] - 1200.0).abs() < 25.0,
        "{h:?}"
    );
    assert!(!s.rectangular);
    let want = 160.0 * 90.0 - 900.0 - 706.9 - 1200.0;
    assert!((s.area - want).abs() < 60.0, "{} {want}", s.area);
    for (q, on) in [
        ([10.0, 10.0], true),
        ([40.0, 40.0], false),
        ([95.0, 40.0], false),
        ([150.0, 80.0], false),
        ([-5.0, 10.0], false),
    ] {
        assert_eq!(s.covers(global(q, at, 8.0)), on, "{q:?}");
    }
    // próg wielkości odrzuca mniejszy otwór
    let o = Options {
        min_hole: 1000.0,
        ..Options::default()
    };
    assert_eq!(sheets(&img, None, bed, &o).unwrap()[0].holes.len(), 1);
}

#[test]
fn req_15_077_empty_bed_picture_helps_with_uneven_light() {
    // światło maleje w prawo, a materiał ma barwę podobną do oświetlonej części stołu
    let light = |p: P2| 160.0 - p[0] * 0.35;
    let (empty, bed) = paint(3.0, light);
    let (img, _) = paint(3.0, |p| {
        light(p)
            + if inside(local(p, [80.0, 60.0], 4.0), 90.0, 70.0) {
                32.0
            } else {
                0.0
            }
    });
    let s = sheets(&img, Some(&empty), bed, &Options::default()).unwrap();
    assert_eq!(s.len(), 1);
    assert!((s[0].rect.angle - 4.0).abs() < 0.15, "{:?}", s[0].rect);
    // pusty stół to brak materiału, a nie przypadkowy obrys
    let e = sheets(&empty, Some(&empty), bed, &Options::default()).unwrap_err();
    assert!(matches!(e, CameraError::NotFound(_)), "{e}");
    let (flat, _) = paint(3.0, |_| 60.0);
    assert!(matches!(
        sheets(&flat, None, bed, &Options::default()),
        Err(CameraError::NotFound(_))
    ));
    let (small, _) = paint(1.0, light);
    assert!(matches!(
        sheets(&img, Some(&small), bed, &Options::default()),
        Err(CameraError::Invalid(_))
    ));
}

#[test]
fn req_15_077_several_sheets_and_a_sheet_past_the_edge() {
    let (img, bed) = paint(3.0, |p| {
        if inside([p[0] - 20.0, p[1] - 20.0], 60.0, 50.0)
            || inside([p[0] - 200.0, p[1] - 90.0], 150.0, 60.0)
        {
            180.0
        } else {
            50.0
        }
    });
    let s = sheets(&img, None, bed, &Options::default()).unwrap();
    assert_eq!(s.len(), 2);
    assert!(s[0].clipped && !s[1].clipped);
    assert!(s[0].area > s[1].area);
}

#[test]
fn req_12_024_moved_sheet_is_tracked() {
    // resztka o nieregularnym kształcie
    let shape = |q: P2| inside(q, 120.0, 70.0) && !inside([q[0] - 80.0, q[1] - 40.0], 40.0, 30.0);
    let look = |at: P2, deg: f64| {
        let (img, bed) = paint(3.0, |p| {
            if shape(local(p, at, deg)) {
                180.0
            } else {
                50.0
            }
        });
        sheets(&img, None, bed, &Options::default())
            .unwrap()
            .remove(0)
    };
    let a = look([40.0, 40.0], 3.0);
    for (at, deg) in [
        ([70.0, 60.0], 12.0),
        ([200.0, 60.0], 95.0),
        ([55.0, 80.0], -20.0),
    ] {
        let m = track(&a, &look(at, deg)).unwrap();
        assert!(!m.ambiguous && m.rms < 0.2, "{m:?}");
        for q in [[0.0, 0.0], [120.0, 0.0], [80.0, 70.0]] {
            let p = global(q, [40.0, 40.0], 3.0);
            let r = m.matrix * bc_geom::Point::new(p[0], p[1]);
            let e = gap([r.x, r.y], global(q, at, deg));
            assert!(e < 0.4, "{at:?} {deg}: {e}");
        }
    }
    // prostokąt wygląda tak samo po obrocie o 180°: wygrywa mniejszy obrót
    let rect = |at: P2, deg: f64, w: f64| {
        let (img, bed) = paint(3.0, |p| {
            if inside(local(p, at, deg), w, 60.0) {
                180.0
            } else {
                50.0
            }
        });
        sheets(&img, None, bed, &Options::default())
            .unwrap()
            .remove(0)
    };
    let r = rect([40.0, 40.0], 0.0, 110.0);
    let m = track(&r, &rect([90.0, 70.0], 5.0, 110.0)).unwrap();
    assert!(m.ambiguous);
    assert!((bc_geom::register::parts(m.matrix).rotation - 5.0).abs() < 0.15);
    // inny kawałek nie jest dopasowywany na siłę
    assert!(track(&r, &rect([90.0, 70.0], 5.0, 150.0)).is_err());
}

#[test]
fn req_12_017_head_camera_builds_the_whole_bed() {
    let eye = Eye {
        size: [320, 240],
        f: 300.0,
        c: [162.0, 118.0],
        fisheye: false,
        k: [0.0, 0.0],
    };
    let pose = Pose {
        rx: 180.0 - 5.0,
        ry: 3.0,
        rz: 2.0,
        t: [0.0, 0.0, 110.0],
    };
    // stół w kratkę 25 mm; jasność zależy od pola, więc przesunięte zdjęcie byłoby widoczne
    let table = |p: P2| {
        let (i, j) = ((p[0] / 25.0).floor() as i32, (p[1] / 25.0).floor() as i32);
        [60.0 + f64::from((i * 5 + j * 3).rem_euclid(8)) * 22.0; 3]
    };
    let shoot = |head: P2| eye.shoot(&pose, |p| table([p[0] + head[0], p[1] + head[1]]));
    // wyrównanie zrobione, gdy głowica stała w (150, 100)
    let home = [150.0, 100.0];
    let pairs: Vec<(P2, P2)> = [
        [-30.0, -20.0],
        [30.0, -20.0],
        [30.0, 20.0],
        [-30.0, 20.0],
        [5.0, 8.0],
    ]
    .iter()
    .map(|p| (eye.plane(&pose, *p), [p[0] + home[0], p[1] + home[1]]))
    .collect();
    let a = Alignment::fit(None, eye.size, &pairs, AlignMethod::Points).unwrap();
    let [cx, cy, w, h] = a.view(None, 0.0).unwrap();
    assert!(
        (cx - 150.0).abs() < 15.0 && (cy - 100.0).abs() < 15.0,
        "{cx} {cy}"
    );
    assert!(
        (80.0..125.0).contains(&w) && (55.0..95.0).contains(&h),
        "{w} {h}"
    );
    let bed = Bed::fit(BED, 600).unwrap();
    let mut m = Mosaic::new(bed, 0.0);
    for y in [30.0, 75.0, 120.0, 165.0] {
        for x in [30.0, 90.0, 150.0, 210.0, 270.0] {
            let f = shoot([x, y]);
            m.add(&Look {
                frame: &f,
                lens: None,
                alignment: &a,
                offset: [x - home[0], y - home[1]],
            })
            .unwrap();
        }
    }
    let img = m.image();
    let mut n = 0;
    for i in 0..12 {
        for j in 0..8 {
            let p = [f64::from(i) * 25.0 + 12.5, f64::from(j) * 25.0 + 12.5];
            let at = ((BED[3] - p[1]) * 2.0) as usize * img.w as usize + (p[0] * 2.0) as usize;
            let c = &img.data[at * 4..at * 4 + 4];
            assert_eq!(c[3], 255, "{p:?} poza obrazem");
            let e = (f64::from(c[0]) - table(p)[0]).abs();
            assert!(e < 8.0, "{p:?}: {e}");
            n += 1;
        }
    }
    assert_eq!(n, 96);
    // jedno zdjęcie z pominięciem tego, czego nie widzi, daje to samo co cały obraz
    let f = shoot(home);
    let one = bed_image(
        &[Look {
            frame: &f,
            lens: None,
            alignment: &a,
            offset: [0.0; 2],
        }],
        bed,
        0.0,
    )
    .unwrap();
    let seen = one.data.chunks(4).filter(|c| c[3] > 0).count() as f64 / 4.0;
    assert!(seen > w * h && seen < w * h * 1.6, "{seen} {}", w * h);
}
