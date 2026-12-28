//! Tryby i korekty M4.3 (ADR 0018 §1, §2).

use bc_doc::{Halftone, HalftoneShape, ImageMode, ImageSettings, Pulse, Sketch};
use bc_geom::Affine;
use bc_image::{decode, encode, Decoded, OutFormat, Placement, Raster};
use std::sync::Arc;

fn src(w: u32, h: u32, f: impl Fn(u32, u32) -> u8) -> Arc<Decoded> {
    let px: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| f(x, y))
        .collect();
    Arc::new(decode(&encode(&px, w, h, 254.0, OutFormat::Png).unwrap()).unwrap())
}

fn set(mode: ImageMode) -> ImageSettings {
    ImageSettings {
        mode,
        ..Default::default()
    }
}

/// Piksel obrazu i odstęp linii 0,1 mm, linie skanowania pod kątem `angle`.
fn at(d: &Arc<Decoded>, s: &ImageSettings, angle: f64) -> Raster {
    let p = Placement {
        w: f64::from(d.width) * 0.1,
        h: f64::from(d.height) * 0.1,
        affine: Affine::IDENTITY,
    };
    Raster::new(d.clone(), s, &p, 0.1, angle).unwrap()
}

fn one(d: &Arc<Decoded>, s: &ImageSettings) -> Vec<u8> {
    at(d, s, 0.0).render()
}

fn mean(v: &[u8]) -> f64 {
    v.iter().map(|&x| f64::from(x)).sum::<f64>() / v.len() as f64
}

fn golden(name: &str, s: &ImageSettings) -> Vec<u8> {
    let d = src(96, 64, |x, y| {
        let (dx, dy) = (x as i32 - 48, y as i32 - 40);
        if y < 24 {
            (x * 255 / 95) as u8
        } else if dx * dx + dy * dy < 14 * 14 {
            90
        } else {
            200
        }
    });
    let px = one(&d, s);
    let file =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/{name}.png"));
    if std::env::var_os("BC_UPDATE_GOLDEN").is_some() {
        std::fs::write(&file, encode(&px, 96, 64, 254.0, OutFormat::Png).unwrap()).unwrap();
    }
    let want = image::open(&file).unwrap().to_luma8().into_raw();
    assert!(px == want, "{name}: wynik różni się od wzorca");
    assert!(px.iter().all(|&v| v == 0 || v == 255));
    px
}

#[test]
fn req_06_010_halftone_lpi_angle_shape() {
    use HalftoneShape::*;
    golden("halftone", &set(ImageMode::Halftone));
    let s = |lpi, angle, shape| ImageSettings {
        halftone: Halftone { lpi, angle, shape },
        ..set(ImageMode::Halftone)
    };
    // każdy kształt oddaje średnią szarość
    for shape in [Round, Ellipse, Diamond, Line] {
        for g in [40u8, 128, 210] {
            let v = one(&src(400, 400, |_, _| g), &s(20.0, 30.0, shape));
            let m = mean(&v);
            assert!((m - f64::from(g)).abs() < 4.0, "{shape:?} {g}: {m}");
        }
    }
    // linie pod kątem 0: co 25,4/12,7 = 2 mm = 20 wierszy, każdy wiersz jednolity
    let v = one(&src(200, 200, |_, _| 128), &s(12.7, 0.0, Line));
    let rows: Vec<bool> = v
        .chunks(200)
        .map(|r| {
            assert!(r.iter().all(|&x| x == r[0]));
            r[0] == 0
        })
        .collect();
    let starts = rows.windows(2).filter(|w| !w[0] && w[1]).count();
    assert!((9..=10).contains(&starts), "{starts}");
    // kąt kropek jest względem obszaru roboczego, nie linii skanowania
    let r = at(&src(200, 200, |_, _| 128), &s(12.7, 0.0, Line), 90.0);
    let v = r.render();
    let same = v
        .chunks(r.cols() as usize)
        .filter(|r| r.iter().all(|&x| x == r[0]));
    assert_eq!(same.count(), 0, "linie poprzeczne do skanowania");
    assert!(s(0.0, 0.0, Line).validate().is_err());
}

#[test]
fn req_06_011_sketch_keeps_edges_only() {
    let s = ImageSettings {
        sketch: Sketch {
            radius: 3.0,
            strength: 4.0,
        },
        ..set(ImageMode::Sketch)
    };
    golden("sketch", &s);
    // ciemna i jasna połowa: płaskie pola puste, wiązka przy krawędzi po ciemnej stronie
    let v = one(&src(100, 40, |x, _| if x < 50 { 60 } else { 220 }), &s);
    let dark = |x: std::ops::Range<usize>| {
        v.chunks(100)
            .map(|r| r[x.clone()].iter().filter(|&&p| p == 0).count())
            .sum::<usize>()
    };
    assert_eq!(dark(0..30), 0);
    assert_eq!(dark(70..100), 0);
    assert!(dark(44..50) > 100, "{}", dark(44..50));
}

#[test]
fn req_06_016_pulse_shading_has_minimum_length() {
    let s = |cell, min| ImageSettings {
        pulse: Pulse { cell, min },
        ..set(ImageMode::Pulse)
    };
    golden("pulse", &s(0.8, 0.3));
    for g in [20u8, 60, 128, 200, 245] {
        let v = one(&src(400, 200, |_, _| g), &s(1.0, 0.3));
        assert!((mean(&v) - f64::from(g)).abs() < 4.0, "{g}: {}", mean(&v));
        // żaden impuls nie jest krótszy niż 0,3 mm = 3 punkty
        for row in v.chunks(400) {
            for run in row.split(|&p| p == 255).filter(|r| !r.is_empty()) {
                assert!(run.len() >= 3, "{g}: impuls {}", run.len());
            }
        }
    }
    // ciemniejszy odcień = dłuższe impulsy, a nie tylko więcej impulsów
    let longest = |g| {
        one(&src(400, 50, |_, _| g), &s(1.0, 0.3))
            .chunks(400)
            .flat_map(|r| r.split(|&p| p == 255).map(<[u8]>::len).collect::<Vec<_>>())
            .max()
            .unwrap()
    };
    assert!(longest(100) > longest(200));
    assert!(s(0.2, 0.5).validate().is_err());
}

#[test]
fn pulse_tiles_equal_full_render() {
    let d = src(300, 120, |x, y| ((x * 5 + y * 3) % 256) as u8);
    for m in [ImageMode::Pulse, ImageMode::Halftone, ImageMode::Sketch] {
        let r = at(&d, &set(m), 0.0);
        let full = r.render();
        let t = r.tile(70, 30, 64, 64);
        for y in 0..64usize {
            let a = (y + 30) * 300 + 70;
            assert_eq!(&t.px[y * 64..y * 64 + 64], &full[a..a + 64], "{m:?}");
        }
    }
}

#[test]
fn req_06_020_sharpening() {
    let d = src(60, 20, |x, _| if x < 30 { 100 } else { 150 });
    let s = |sharpen, sharpen_radius| ImageSettings {
        sharpen,
        sharpen_radius,
        ..set(ImageMode::Grayscale)
    };
    let row = |s: &ImageSettings| one(&d, s)[10 * 60..11 * 60].to_vec();
    assert_eq!(row(&s(0.0, 2.0))[29..31], [100, 150]);
    let v = row(&s(100.0, 2.0));
    // krawędź mocniejsza po obu stronach, płaskie pola bez zmian
    assert!(v[29] < 85 && v[30] > 165, "{:?}", &v[25..35]);
    assert_eq!((v[5], v[55]), (100, 150));
    // siła i promień działają osobno
    assert!(row(&s(200.0, 2.0))[29] < v[29]);
    assert!(row(&s(100.0, 6.0))[22] < v[22]);
    assert!(s(100.0, 0.0).validate().is_err());
}

#[test]
fn req_06_021_histogram_equalization() {
    // odcienie 100–131 rozciągają się na cały zakres, z zachowaniem kolejności
    let d = src(32, 8, |x, _| 100 + x as u8);
    let v = one(
        &d,
        &ImageSettings {
            equalize: true,
            ..set(ImageMode::Grayscale)
        },
    );
    assert!(v[0] < 5 && v[31] > 250, "{:?}", &v[..32]);
    assert!(v[..32].windows(2).all(|w| w[0] <= w[1]));
    assert!((i32::from(v[16]) - 131).abs() < 8, "{}", v[16]);
}

#[test]
fn req_06_022_power_curve_in_grayscale() {
    let d = src(5, 1, |x, _| [0, 64, 128, 191, 255][x as usize]);
    let s = |mode| ImageSettings {
        power_curve: vec![[0.0, 0.0], [50.0, 20.0], [100.0, 80.0]],
        ..set(mode)
    };
    let v = one(&d, &s(ImageMode::Grayscale));
    // 100 % → 80 % mocy, 50 % → 20 %, brak wiązki zostaje
    assert_eq!(v[0], 51);
    assert!((i32::from(v[2]) - 204).abs() <= 1, "{v:?}");
    assert_eq!(v[4], 255);
    // tryby dwustanowe nie mają mocy pośredniej, więc krzywa ich nie zmienia
    assert_eq!(
        one(&d, &s(ImageMode::Threshold)),
        one(&d, &set(ImageMode::Threshold))
    );
    let bad = ImageSettings {
        power_curve: vec![[0.0, 0.0], [120.0, 50.0]],
        ..Default::default()
    };
    assert!(bad.validate().is_err());
}

#[test]
fn req_06_023_tone_curve() {
    let d = src(256, 1, |x, _| x as u8);
    let s = |curve: &[[f64; 2]]| ImageSettings {
        curve: curve.to_vec(),
        ..set(ImageMode::Grayscale)
    };
    let v = one(
        &d,
        &s(&[[0.0, 0.0], [64.0, 32.0], [192.0, 224.0], [255.0, 255.0]]),
    );
    assert_eq!((v[0], v[64], v[192], v[255]), (0, 32, 224, 255));
    assert!(v.windows(2).all(|w| w[0] <= w[1]), "krzywa nie faluje");
    // punkty skrajne przedłużają się poziomo
    let v = one(&d, &s(&[[100.0, 0.0], [150.0, 255.0]]));
    assert_eq!((v[50], v[200]), (0, 255));
    for bad in [
        &[[0.0, 0.0]][..],
        &[[9.0, 0.0], [9.0, 5.0]],
        &[[0.0, -1.0], [9.0, 5.0]],
    ] {
        assert!(s(bad).validate().is_err(), "{bad:?}");
    }
}

#[test]
fn req_06_024_black_and_white_points() {
    let d = src(256, 1, |x, _| x as u8);
    let s = ImageSettings {
        black_point: 50,
        white_point: 200,
        ..set(ImageMode::Grayscale)
    };
    let v = one(&d, &s);
    assert!(v[..=50].iter().all(|&x| x == 0) && v[200..].iter().all(|&x| x == 255));
    assert!((i32::from(v[125]) - 128).abs() <= 1);
    // jasne tło powyżej progu bieli: ani jednego punktu ditheru
    let bg = src(100, 100, |_, _| 235);
    let dots = |s: &ImageSettings| one(&bg, s).iter().filter(|&&p| p == 0).count();
    assert!(dots(&set(ImageMode::Dither)) > 100);
    assert_eq!(
        dots(&ImageSettings {
            white_point: 230,
            ..set(ImageMode::Dither)
        }),
        0
    );
    let bad = ImageSettings {
        black_point: 200,
        white_point: 200,
        ..Default::default()
    };
    assert!(bad.validate().is_err());
}

#[test]
fn canvas_table_follows_new_corrections() {
    let d = src(32, 8, |x, _| 100 + x as u8);
    let s = ImageSettings {
        equalize: true,
        ..Default::default()
    };
    let t = bc_image::tone_lut(&s, Some(&d));
    assert!(t[100] < 5 && t[131] > 250);
}

/// Zupełnie czarne pole też jest gładkie: zostaje tylko jego brzeg.
#[test]
fn req_06_011_sketch_clears_solid_black() {
    let d = src(80, 80, |x, y| {
        if (20..60).contains(&x) && (20..60).contains(&y) {
            0
        } else {
            255
        }
    });
    let r = at(&d, &set(ImageMode::Sketch), 0.0);
    let px = r.render();
    let v = |x: usize, y: usize| px[y * 80 + x];
    assert_eq!((v(40, 40), v(35, 44)), (255, 255), "środek czarnego pola");
    assert_eq!((v(40, 20), v(5, 5)), (0, 255), "brzeg i tło");
}
