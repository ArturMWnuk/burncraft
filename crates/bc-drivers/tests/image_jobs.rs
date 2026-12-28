//! Od pliku obrazu do emulatora lasera (REQ-07-007): G-code GRBL i EGV K40
//! wypalają dokładnie piksele przetworzonej bitmapy.

mod common;

use std::time::Duration;

use bc_doc::{Document, ImageMode, ImageSettings, Kind, LayerMode, Overscan};
use bc_drivers::ch341::Shared;
use bc_drivers::driver::{Driver, JobOptions, JobStatus};
use bc_drivers::lihuiyu::egv::Steps;
use bc_drivers::lihuiyu::emu::{EmuConfig, LihuiyuEmulator};
use bc_drivers::lihuiyu::{Board, K40Settings, LihuiyuDriver, LihuiyuOptions, BED};
use bc_drivers::{compile, Context};
use bc_image::{encode, OutFormat, Raster};
use common::*;

/// Koło na gradiencie, 80 × 60 px po 0,254 mm (10 kroków K40).
fn doc(mode: ImageMode) -> Document {
    let px: Vec<u8> = (0..60i32)
        .flat_map(|y| (0..80i32).map(move |x| (x, y)))
        .map(|(x, y)| {
            if (x - 40).pow(2) + (y - 30).pow(2) < 400 {
                (x * 3) as u8
            } else {
                230
            }
        })
        .collect();
    let mut d = Document::new("obraz");
    d.workspace.width = BED[0];
    d.workspace.height = BED[1];
    let source = d
        .add_image(encode(&px, 80, 60, 100.0, OutFormat::Png).unwrap().into())
        .unwrap();
    let id = d
        .add(
            0,
            Kind::Image {
                source,
                w: 20.32,
                h: 15.24,
                settings: Box::new(ImageSettings {
                    mode,
                    ..Default::default()
                }),
            },
        )
        .unwrap();
    d.find_mut(id).unwrap().transform = [1.0, 0.0, 0.0, 1.0, 25.4, 25.4];
    let l = d.layer_mut(0).unwrap();
    l.mode = LayerMode::Image;
    l.speed = 100.0;
    l.power_max = 80.0;
    l.power_min = 0.0;
    l.air_assist = false;
    l.params.interval = 0.254;
    l.params.overscan = Overscan::Percent { percent: 2.0 };
    d
}

fn raster(d: &Document) -> Raster {
    bc_image::raster_of(d, &d.objects[0], bc_geom::Affine::IDENTITY, 0.254, 0.0).unwrap()
}

/// Obraz odtworzony z ruchów lasera: (od, do, moc 0–1).
fn paint(
    r: &Raster,
    moves: impl Iterator<Item = (bc_geom::Point, bc_geom::Point, f64)>,
) -> Vec<f64> {
    let g = r.grid();
    let mut out = vec![0.0; (r.cols() * r.rows()) as usize];
    for (a, b, p) in moves {
        let row = f64::from(r.rows()) - (a.y - g.origin.y) / g.py - 0.5;
        assert!((row - row.round()).abs() < 0.11, "linia poza siatką: {row}");
        let (x0, x1) = (
            (a.x.min(b.x) - g.origin.x) / g.px,
            (a.x.max(b.x) - g.origin.x) / g.px,
        );
        for c in 0..r.cols() {
            let m = f64::from(c) + 0.5;
            if m > x0 && m < x1 {
                out[(row.round() as u32 * r.cols() + c) as usize] = p;
            }
        }
    }
    out
}

#[test]
fn req_07_007_dither_on_grbl_matches_bitmap() {
    let d = doc(ImageMode::Dither);
    let f = gc(&d, "grbl");
    let r = raster(&d);
    let got = paint(
        &r,
        burns(&run(f.text()))
            .into_iter()
            .map(|m| (m.from, m.to, 1.0)),
    );
    let want: Vec<f64> = r
        .render()
        .iter()
        .map(|&v| if v == 0 { 1.0 } else { 0.0 })
        .collect();
    assert!(got == want);
}

#[test]
fn req_06_012_grayscale_on_grbl_sends_s_per_pixel() {
    let d = doc(ImageMode::Grayscale);
    let f = gc(&d, "grbl");
    let r = raster(&d);
    let run = run(f.text());
    let got = paint(&r, burns(&run).into_iter().map(|m| (m.from, m.to, m.s)));
    for (g, v) in got.iter().zip(r.render()) {
        let want = 0.8 * (255.0 - f64::from(v)) / 255.0;
        let have = g / 1000.0;
        assert!((have - want).abs() < 0.002, "{have} zamiast {want}");
    }
}

#[test]
fn req_07_007_dither_on_k40_matches_bitmap() {
    let d = doc(ImageMode::Dither);
    let settings = K40Settings {
        board: Board::M2,
        ..Default::default()
    };
    let mut ctx = Context::from_document(&d);
    ctx.k40 = settings.clone();
    ctx.bed = BED;
    let f = compile("lihuiyu", &job(&d), &ctx).unwrap();
    let e = LihuiyuEmulator::shared(EmuConfig {
        board: Board::M2,
        ..Default::default()
    });
    let mut k = LihuiyuDriver::connect(
        "k40",
        Box::new(Shared(e.clone())),
        LihuiyuOptions {
            settings: settings.clone(),
            bed: BED,
        },
    )
    .unwrap();
    k.send_job(&f, JobOptions::default()).unwrap();
    assert_eq!(k.wait_job(Duration::from_secs(60)).status, JobStatus::Done);
    let g = e.lock().unwrap();
    let j = g.trace_job(&Steps::new(&settings, BED[1]));
    let r = raster(&d);
    let got = paint(
        &r,
        j.segments()
            .into_iter()
            .filter(|s| s.power > 0.0)
            .map(|s| (s.from, s.to, 1.0)),
    );
    let want: Vec<f64> = r
        .render()
        .iter()
        .map(|&v| if v == 0 { 1.0 } else { 0.0 })
        .collect();
    let diff = got.iter().zip(&want).filter(|(a, b)| a != b).count();
    assert_eq!(diff, 0, "różne piksele: {diff} z {}", want.len());
}
