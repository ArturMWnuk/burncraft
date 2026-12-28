//! Symulacja wypalenia (ADR 0018 §5): dawka porównana z energią policzoną z parametrów.

use bc_doc::{Document, Kind, LayerMode};
use bc_geom::Rect;
use bc_plan::{plan, Job, PlanOptions};
use bc_sim::{burn_map, render_burn, BurnOptions, PreviewOptions};

fn line(power: f64, speed: f64) -> (Document, Job) {
    let mut d = Document::new("t");
    d.add(
        1,
        Kind::Path {
            d: "M10 10 L50 10".into(),
        },
    )
    .unwrap();
    let l = d.layer_mut(1).unwrap();
    (l.power_min, l.power_max, l.speed) = (power, power, speed);
    let j = plan(&d, &PlanOptions::default()).unwrap();
    (d, j)
}

fn opt() -> BurnOptions {
    BurnOptions {
        watts: 10.0,
        spot: 0.4,
        spread: 0.0,
        ..Default::default()
    }
}

const AREA: Rect = Rect {
    x0: 5.0,
    y0: 5.0,
    x1: 55.0,
    y1: 15.0,
};

#[test]
fn req_09_007_dose_matches_job_energy() {
    // 10 W · 50 % / 20 mm/s · 40 mm = 10 J
    let (_, j) = line(50.0, 20.0);
    let m = burn_map(&j, AREA, 20.0, &opt()).unwrap();
    let total = |d: &[f32]| d.iter().map(|&v| f64::from(v)).sum::<f64>() / (20.0 * 20.0);
    assert!((total(&m.dose) - 10.0).abs() < 0.1, "{} J", total(&m.dose));
    assert!((m.energy - 10.0).abs() < 1e-6, "{}", m.energy);
    // przekrój: plamka Gaussa o średnicy 0,4 mm (1/e²), sigma 0,1 mm
    let at = |x: f64, y: f64| {
        let c = ((x - AREA.x0) * 20.0) as usize;
        let r = ((AREA.y1 - y) * 20.0) as usize;
        f64::from(m.dose[r * m.w as usize + c])
    };
    let g =
        |y: f64| 0.25 / (0.1 * (2.0 * std::f64::consts::PI).sqrt()) * (-(y * y) / 0.02f64).exp();
    for y in [0.025, 0.075, 0.125, 0.225] {
        let (got, want) = (at(30.0, 10.0 + y), g(y));
        assert!(
            (got - want).abs() < 0.1 * g(0.0),
            "{y}: {got} zamiast {want}"
        );
    }
    // przewodzenie rozkłada ciepło szerzej, ale energia zostaje
    let hot = BurnOptions {
        spread: 0.4,
        heat: 1.0,
        ..opt()
    };
    let hot = burn_map(&j, AREA, 20.0, &hot).unwrap();
    assert!((total(&hot.dose) - 10.0).abs() < 0.15);
    assert!(hot.max() < m.max());
}

#[test]
fn req_09_007_dose_scales_with_power_and_speed() {
    let e = |p, v| burn_map(&line(p, v).1, AREA, 10.0, &opt()).unwrap().energy;
    assert!((e(100.0, 20.0) / e(50.0, 20.0) - 2.0).abs() < 1e-6);
    assert!((e(50.0, 40.0) / e(50.0, 20.0) - 0.5).abs() < 1e-6);
}

#[test]
fn req_09_007_filled_area_has_calculated_dose() {
    let mut d = Document::new("t");
    d.add(
        1,
        Kind::Rect {
            x: 10.,
            y: 10.,
            w: 20.,
            h: 20.,
            radius: 0.,
        },
    )
    .unwrap();
    let l = d.layer_mut(1).unwrap();
    l.mode = LayerMode::Fill;
    (l.power_min, l.power_max, l.speed) = (30.0, 30.0, 100.0);
    l.params.interval = 0.1;
    let j = plan(&d, &PlanOptions::default()).unwrap();
    let m = burn_map(&j, Rect::new(5., 5., 35., 35.), 10.0, &opt()).unwrap();
    // 10 W · 30 % / 100 mm/s / 0,1 mm = 0,3 J/mm²
    let mid = m.dose[(m.h / 2 * m.w + m.w / 2) as usize];
    assert!((mid - 0.3).abs() < 0.02, "{mid}");
}

#[test]
fn req_09_007_darker_with_more_energy() {
    let lum = |p: f64| {
        let (d, j) = line(p, 20.0);
        let o = PreviewOptions {
            bbox: Some(AREA),
            max_size: 500,
            show_workspace: false,
        };
        let b = BurnOptions { dose: 1.0, ..opt() };
        let (img, _) = render_burn(&d, &j, &o, &b).unwrap();
        let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        u32::from(pm.pixel(250, 50).unwrap().green())
    };
    let (none, low, high) = (lum(0.0), lum(20.0), lum(100.0));
    assert!(none > low + 20 && low > high + 20, "{none} {low} {high}");
    let (_, j) = line(50.0, 20.0);
    let bad = BurnOptions {
        watts: 0.0,
        ..opt()
    };
    assert!(burn_map(&j, AREA, 10.0, &bad).is_err());
}
