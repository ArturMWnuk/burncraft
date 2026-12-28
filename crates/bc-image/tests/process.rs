//! Przetwarzanie obrazu na siatkę lasera (ADR 0017 §4–§6): każdy tryb ma obraz wzorcowy
//! (`tests/golden`, zapis: `BC_UPDATE_GOLDEN=1`) i sprawdzane własności.

use bc_doc::{ImageMask, ImageMode, ImageSettings};
use bc_geom::Affine;
use bc_image::{decode, encode, Decoded, OutFormat, Placement, Raster};
use std::sync::Arc;

const DITHERS: [ImageMode; 6] = [
    ImageMode::Atkinson,
    ImageMode::Dither,
    ImageMode::Stucki,
    ImageMode::Jarvis,
    ImageMode::Sierra,
    ImageMode::Burkes,
];

fn src(w: u32, h: u32, f: impl Fn(u32, u32) -> u8) -> Arc<Decoded> {
    let px: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| f(x, y))
        .collect();
    Arc::new(decode(&encode(&px, w, h, 254.0, OutFormat::Png).unwrap()).unwrap())
}

/// Próbka: gradient poziomy, koło i pasy — 96 × 64 px.
fn sample() -> Arc<Decoded> {
    src(96, 64, |x, y| {
        let (dx, dy) = (x as i32 - 48, y as i32 - 40);
        if y < 24 {
            (x * 255 / 95) as u8
        } else if dx * dx + dy * dy < 14 * 14 {
            90
        } else if x < 24 {
            if (y / 4) % 2 == 0 {
                0
            } else {
                255
            }
        } else {
            200
        }
    })
}

fn set(mode: ImageMode) -> ImageSettings {
    ImageSettings {
        mode,
        ..Default::default()
    }
}

/// Obraz o pikselu 0,1 mm i linie co `interval`.
fn raster(d: &Arc<Decoded>, s: &ImageSettings, interval: f64) -> Raster {
    let c = s.crop.map_or([d.width, d.height], |c| [c[2], c[3]]);
    let p = Placement {
        w: f64::from(c[0]) * 0.1,
        h: f64::from(c[1]) * 0.1,
        affine: Affine::IDENTITY,
    };
    Raster::new(d.clone(), s, &p, interval, 0.0).unwrap()
}

fn one(d: &Arc<Decoded>, s: &ImageSettings) -> Vec<u8> {
    raster(d, s, 0.1).render()
}

fn golden(name: &str, mode: ImageMode) -> Vec<u8> {
    let r = raster(&sample(), &set(mode), 0.1);
    assert_eq!((r.cols(), r.rows()), (96, 64));
    let px = r.render();
    let file =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/{name}.png"));
    if std::env::var_os("BC_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, encode(&px, 96, 64, 254.0, OutFormat::Png).unwrap()).unwrap();
    }
    let want = image::open(&file).unwrap().to_luma8().into_raw();
    assert!(px == want, "{name}: wynik różni się od wzorca");
    px
}

fn mean(v: &[u8]) -> f64 {
    v.iter().map(|&x| f64::from(x)).sum::<f64>() / v.len() as f64
}

fn binary(v: &[u8]) -> bool {
    v.iter().all(|&x| x == 0 || x == 255)
}

/// Dither oddaje średnią szarość jednolitego pola.
fn keeps_tone(mode: ImageMode, tol: f64) {
    for g in [40u8, 100, 128, 180, 230] {
        let v = one(&src(128, 128, |_, _| g), &set(mode));
        assert!(binary(&v), "{mode:?}");
        assert!(
            (mean(&v) - f64::from(g)).abs() < tol,
            "{mode:?} {g}: {}",
            mean(&v)
        );
    }
}

#[test]
fn req_06_001_threshold() {
    golden("threshold", ImageMode::Threshold);
    let d = src(4, 1, |x, _| [0, 99, 100, 255][x as usize]);
    let s = ImageSettings {
        threshold: 100,
        ..set(ImageMode::Threshold)
    };
    assert_eq!(one(&d, &s), [0, 0, 255, 255]);
}

#[test]
fn req_06_002_ordered() {
    golden("ordered", ImageMode::Ordered);
    keeps_tone(ImageMode::Ordered, 3.0);
    // wzór powtarza się co 8 pikseli
    let v = one(&src(32, 32, |_, _| 128), &set(ImageMode::Ordered));
    for i in 0..24 * 32 {
        assert_eq!(v[i], v[i + 8 * 32]);
    }
}

#[test]
fn req_06_003_atkinson() {
    golden("atkinson", ImageMode::Atkinson);
    // Atkinson oddaje 6/8 błędu: podnosi kontrast, więc sprawdzany jest środek skali
    let v = one(&src(128, 128, |_, _| 128), &set(ImageMode::Atkinson));
    assert!(binary(&v) && (mean(&v) - 128.0).abs() < 4.0, "{}", mean(&v));
}

#[test]
fn req_06_004_floyd_steinberg() {
    golden("dither", ImageMode::Dither);
    keeps_tone(ImageMode::Dither, 2.0);
    // policzone ręcznie: 0,502 → biały, błąd −0,498·7/16; 0,284 → czarny; 0,626 → biały
    let v = one(&src(3, 1, |_, _| 128), &set(ImageMode::Dither));
    assert_eq!(v, [255, 0, 255]);
}

#[test]
fn req_06_005_stucki() {
    golden("stucki", ImageMode::Stucki);
    keeps_tone(ImageMode::Stucki, 2.5);
}

#[test]
fn req_06_006_jarvis() {
    golden("jarvis", ImageMode::Jarvis);
    keeps_tone(ImageMode::Jarvis, 2.5);
}

#[test]
fn req_06_007_sierra() {
    golden("sierra", ImageMode::Sierra);
    keeps_tone(ImageMode::Sierra, 2.5);
}

#[test]
fn req_06_008_burkes() {
    golden("burkes", ImageMode::Burkes);
    keeps_tone(ImageMode::Burkes, 2.5);
}

#[test]
fn req_06_009_newsprint() {
    let v = golden("newsprint", ImageMode::Newsprint);
    assert!(binary(&v));
    keeps_tone(ImageMode::Newsprint, 3.0);
    // skupiona kropka: mniej zmian czerń–biel niż w Ordered
    let flips = |m| {
        let v = one(&src(64, 64, |_, _| 160), &set(m));
        v.chunks(64)
            .map(|r| r.windows(2).filter(|w| w[0] != w[1]).count())
            .sum::<usize>()
    };
    assert!(flips(ImageMode::Newsprint) * 2 < flips(ImageMode::Ordered));
}

#[test]
fn req_06_012_grayscale_keeps_levels() {
    golden("grayscale", ImageMode::Grayscale);
    let d = src(256, 1, |x, _| x as u8);
    assert_eq!(
        one(&d, &set(ImageMode::Grayscale)),
        (0..=255).collect::<Vec<u8>>()
    );
}

fn tone(f: impl Fn(&mut ImageSettings)) -> Vec<u8> {
    let mut s = set(ImageMode::Grayscale);
    f(&mut s);
    one(&src(5, 1, |x, _| [0, 64, 128, 192, 255][x as usize]), &s)
}

#[test]
fn req_06_017_brightness() {
    let up = tone(|s| s.brightness = 20.0);
    assert_eq!(up, [51, 115, 179, 243, 255]);
    let down = tone(|s| s.brightness = -20.0);
    assert_eq!(down, [0, 13, 77, 141, 204]);
}

#[test]
fn req_06_018_contrast() {
    let up = tone(|s| s.contrast = 50.0);
    assert!(
        up[0] == 0 && up[1] < 30 && (126..=130).contains(&up[2]) && up[3] > 225 && up[4] == 255,
        "{up:?}"
    );
    let flat = tone(|s| s.contrast = -100.0);
    assert!(flat.iter().all(|v| (127..=128).contains(v)), "{flat:?}");
}

#[test]
fn req_06_019_gamma() {
    let v = tone(|s| s.gamma = 2.0);
    assert_eq!((v[0], v[4]), (0, 255));
    assert_eq!(v[1], 128, "sqrt(64/255) = 0,501");
    assert!(tone(|s| s.gamma = 0.5)[2] < 70);
}

#[test]
fn req_06_025_negative() {
    assert_eq!(tone(|s| s.negative = true), [255, 191, 127, 63, 0]);
}

#[test]
fn req_06_026_mirror() {
    let d = src(3, 2, |x, y| (x + 3 * y) as u8 * 10);
    let m = |x, y| {
        one(
            &d,
            &ImageSettings {
                mirror_x: x,
                mirror_y: y,
                ..set(ImageMode::Grayscale)
            },
        )
    };
    assert_eq!(m(false, false), [0, 10, 20, 30, 40, 50]);
    assert_eq!(m(true, false), [20, 10, 0, 50, 40, 30]);
    assert_eq!(m(false, true), [30, 40, 50, 0, 10, 20]);
}

#[test]
fn req_06_027_dpi_sets_laser_grid() {
    let d = src(100, 50, |_, _| 100);
    // 10 × 5 mm; odstęp linii warstwy 0,1 mm jest zastąpiony przez DPI obrazu
    let s = ImageSettings {
        dpi: Some(508.0),
        ..set(ImageMode::Dither)
    };
    let r = raster(&d, &s, 0.1);
    assert_eq!((r.cols(), r.rows()), (200, 100));
    assert!((r.grid().px - 0.05).abs() < 1e-12 && (r.grid().py - 0.05).abs() < 1e-12);
    let r = raster(&d, &set(ImageMode::Dither), 0.2);
    assert_eq!((r.cols(), r.rows()), (50, 25));
    // zmniejszanie uśrednia piksele, a nie wybiera co drugi
    let stripes = src(64, 64, |x, _| if x % 2 == 0 { 0 } else { 255 });
    let v = raster(&stripes, &set(ImageMode::Grayscale), 0.2).render();
    assert!(v.iter().all(|&x| (126..=129).contains(&x)), "{:?}", &v[..8]);
}

#[test]
fn req_06_028_pass_through_is_one_to_one() {
    let d = src(5, 3, |x, y| (x * 50 + y) as u8);
    let s = ImageSettings {
        pass_through: true,
        // bez znaczenia w pass-through
        brightness: 50.0,
        negative: true,
        dpi: Some(1000.0),
        ..set(ImageMode::Dither)
    };
    let r = raster(&d, &s, 0.37);
    assert_eq!((r.cols(), r.rows()), (5, 3));
    let want: Vec<u8> = (0..3)
        .flat_map(|y| (0..5).map(move |x| (x * 50 + y) as u8))
        .collect();
    assert_eq!(r.render(), want);
    assert!((r.grid().px - 0.1).abs() < 1e-12);
    // obrót o 90° nadal 1:1, o 10° już nie
    let at = |deg: f64| {
        let p = Placement {
            w: 0.5,
            h: 0.3,
            affine: Affine::rotate(deg.to_radians()),
        };
        Raster::new(d.clone(), &s, &p, 0.1, 0.0).unwrap()
    };
    let q = at(90.0);
    assert_eq!((q.cols(), q.rows(), q.exact()), (3, 5, true));
    // po obrocie w lewo górny wiersz to prawa kolumna obrazu
    assert_eq!(&q.render()[..3], &[200, 201, 202]);
    assert!(!at(10.0).exact());
}

#[test]
fn req_06_029_crop() {
    let d = src(10, 10, |x, y| (y * 10 + x) as u8);
    let s = ImageSettings {
        crop: Some([2, 3, 4, 2]),
        ..set(ImageMode::Grayscale)
    };
    let r = raster(&d, &s, 0.1);
    assert_eq!((r.cols(), r.rows()), (4, 2));
    assert_eq!(r.render(), [32, 33, 34, 35, 42, 43, 44, 45]);
}

#[test]
fn req_02_017_mask_limits_burning() {
    let d = src(20, 10, |_, _| 0);
    // lewa połowa obrazu 2 × 1 mm
    let mask = |invert| ImageSettings {
        mask: Some(ImageMask {
            d: "M0 0 H1 V1 H0 Z".into(),
            invert,
        }),
        ..set(ImageMode::Dither)
    };
    let v = one(&d, &mask(false));
    assert!(v
        .chunks(20)
        .all(|r| r[..10].iter().all(|&x| x == 0) && r[10..].iter().all(|&x| x == 255)));
    let v = one(&d, &mask(true));
    assert!(v
        .chunks(20)
        .all(|r| r[..10].iter().all(|&x| x == 255) && r[10..].iter().all(|&x| x == 0)));
}

#[test]
fn rotated_image_covers_its_area() {
    let d = src(100, 100, |_, _| 0);
    let p = Placement {
        w: 10.0,
        h: 10.0,
        affine: Affine::rotate(30f64.to_radians()),
    };
    for angle in [0.0, 45.0] {
        let r = Raster::new(d.clone(), &set(ImageMode::Dither), &p, 0.1, angle).unwrap();
        let black = r.render().iter().filter(|&&v| v == 0).count() as f64 * 0.01;
        assert!((black - 100.0).abs() < 1.0, "{black} mm²");
    }
}

#[test]
fn req_16_002_tiles_equal_full_render() {
    let d = src(300, 200, |x, y| ((x * 7 + y * 3) % 256) as u8);
    let modes = DITHERS.into_iter().chain([
        ImageMode::Threshold,
        ImageMode::Ordered,
        ImageMode::Newsprint,
        ImageMode::Grayscale,
    ]);
    for m in modes {
        let r = raster(&d, &set(m), 0.13);
        let (w, h) = (r.cols(), r.rows());
        let full = r.render();
        for (x, y, tw, th) in [(0, 0, 64, 64), (64, 64, 64, 64), (w - 50, h - 30, 64, 64)] {
            let t = r.tile(x, y, tw, th);
            assert_eq!((t.w, t.h), (tw.min(w - x), th.min(h - y)));
            for row in 0..t.h {
                let a = ((y + row) * w + x) as usize;
                let b = (row * t.w) as usize;
                assert_eq!(
                    &t.px[b..b + t.w as usize],
                    &full[a..a + t.w as usize],
                    "{m:?}"
                );
            }
        }
    }
}

#[test]
fn req_06_042_spot_shows_line_overlap() {
    // co druga kolumna czarna, piksel 0,1 mm
    let d = src(16, 16, |x, _| if x % 2 == 0 { 0 } else { 255 });
    let r = raster(&d, &set(ImageMode::Threshold), 0.1);
    let dark = |spot: f64| {
        let t = r.spot_tile(0, 0, 16, 16, 8, spot);
        assert_eq!((t.w, t.h), (128, 128));
        1.0 - mean(&t.px) / 255.0
    };
    // plamka mniejsza niż piksel zostawia przerwy, dwa razy większa zalewa wszystko
    let (thin, one, wide) = (dark(0.02), dark(0.1), dark(0.25));
    assert!(thin < one && one < wide, "{thin} {one} {wide}");
    assert!(wide > 0.99, "{wide}");
    assert!(one > 0.5 && one < 0.95, "{one}");
    // bez plamki: piksele 1:1
    let t = r.spot_tile(0, 0, 16, 16, 1, 0.0);
    assert_eq!(t.px, r.render());
}

#[test]
fn pyramid_levels_halve_and_average() {
    let d = src(100, 60, |x, _| if x % 2 == 0 { 0 } else { 254 });
    assert!(d.level_count() >= 3);
    assert_eq!(d.level_size(1), (50, 30));
    let t = d.level_tile(1, 0, 0, 64, 64);
    assert_eq!((t.w, t.h), (50, 30));
    assert!(t.px.iter().all(|&v| v == 127), "{:?}", &t.px[..6]);
    // poza obrazem: pusty kafelek
    assert_eq!(d.level_tile(0, 100, 0, 64, 64).w, 0);
}

#[test]
fn grid_size_is_limited() {
    let d = src(10, 10, |_, _| 0);
    let p = Placement {
        w: 1000.0,
        h: 1000.0,
        affine: Affine::IDENTITY,
    };
    assert!(Raster::new(d, &set(ImageMode::Dither), &p, 0.001, 0.0).is_err());
}

/// REQ-16-002 w liczbach: uruchamiane osobno w trybie release
/// (`cargo test --release -p bc-image --test process -- --ignored --nocapture`).
#[test]
#[ignore = "pomiar wydajności, tylko w release"]
fn req_16_002_perf_20000x20000_under_3s() {
    let n = 20_000u32;
    let d = src(n, n, |x, y| ((x / 16 + y / 16) % 256) as u8);
    for m in DITHERS {
        let r = raster(&d, &set(m), 0.1);
        assert_eq!((r.cols(), r.rows()), (n, n));
        let t = std::time::Instant::now();
        let last = r.tile(n - 512, n - 512, 512, 512);
        let first = t.elapsed();
        r.tile(0, 0, 512, 512);
        eprintln!(
            "{m:?}: ostatni kafelek {first:?}, następny {:?}",
            t.elapsed() - first
        );
        assert_eq!(last.px.len(), 512 * 512);
        assert!(first.as_secs_f64() < 3.0, "{m:?}: {first:?}");
    }
}
