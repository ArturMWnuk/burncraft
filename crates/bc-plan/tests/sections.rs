//! Obrotnica i podajnik w planie (M5.3, ADR 0024): sekcje, ostrzeżenia i granice stołu.

mod common;

use bc_doc::{FeederAxis, RotaryAxis, RotaryKind, StartFrom};
use bc_plan::{Job, Move, PlanOptions};
use common::*;

fn has(j: &Job, code: &str) -> bool {
    j.warnings.iter().any(|w| w.code == code)
}

#[test]
fn req_11_005_design_longer_than_the_circumference_overlaps() {
    let (mut d, _) = doc1(rect(10.0, 10.0, 20.0, 200.0));
    d.rotary.enabled = true;
    d.rotary.object_diameter = 80.0;
    assert!(!has(&plan(&d), "rotary_overlap"));
    d.rotary.object_diameter = 60.0;
    assert!(has(&plan(&d), "rotary_overlap"));
}

#[test]
fn req_11_018_only_x_is_limited_by_the_bed() {
    let (mut d, _) = doc1(rect(10.0, 10.0, 20.0, 900.0));
    assert!(has(&plan(&d), "outside_workspace"));
    d.feeder.enabled = true;
    assert!(!has(&plan(&d), "outside_workspace"));
    let (mut d, _) = doc1(rect(-10.0, 10.0, 20.0, 20.0));
    d.rotary.enabled = true;
    assert!(has(&plan(&d), "outside_workspace"));
}

#[test]
fn req_11_007_sections_keep_every_burned_millimetre() {
    let (mut d, _) = doc1(path("M10 10 L60 90 L15 70 Z"));
    d.rotary.enabled = true;
    let whole = powered_len(&plan(&d));
    for h in [80.0, 33.3, 7.0, 0.5] {
        d.rotary.section = h;
        let j = plan(&d);
        assert!((powered_len(&j) - whole).abs() < 1e-6, "sekcja {h}");
        for op in &j.ops {
            let ys: Vec<f64> = op
                .moves
                .iter()
                .filter_map(|m| match m {
                    Move::Cut { to, .. } => Some(to.y),
                    _ => None,
                })
                .collect();
            let span = ys.iter().fold(f64::MIN, |a, b| a.max(*b))
                - ys.iter().fold(f64::MAX, |a, b| a.min(*b));
            assert!(span <= h + 1e-6, "{span} > {h}");
        }
    }
    // rozsądna granica liczby sekcji
    d.rotary.section = 0.001;
    assert!(bc_plan::plan(&d, &PlanOptions::default()).is_err());
}

#[test]
fn req_11_007_pause_only_once() {
    let (mut d, _) = doc1(rect(10.0, 10.0, 20.0, 40.0));
    params(&mut d, 0).pause_message = Some("Załóż okulary".into());
    d.rotary.enabled = true;
    d.rotary.section = 10.0;
    let j = plan(&d);
    assert_eq!(j.ops.len(), 4);
    assert_eq!(j.ops.iter().filter(|o| o.pause.is_some()).count(), 1);
}

#[test]
fn req_11_018_manual_feeder_stages() {
    let (mut d, _) = doc1(rect(10.0, 30.0, 20.0, 300.0));
    d.feeder.enabled = true;
    d.feeder.axis = FeederAxis::Manual;
    d.feeder.section = 100.0;
    // stół: sekcje od jego krawędzi (30…330 zajmuje cztery)
    let adv = |j: &Job| -> Vec<f64> { j.ops.iter().map(|o| o.stage.unwrap().advance).collect() };
    let j = plan(&d);
    assert_eq!(adv(&j), [0.0, 100.0, 200.0, 300.0]);
    assert!(j.ops[0].pause.is_none());
    assert!(j.ops[1].pause.as_deref().unwrap().contains("100.0 mm"));
    // względem projektu wystarczą trzy
    d.start.from = StartFrom::UserOrigin;
    assert_eq!(adv(&plan(&d)), [0.0, 100.0, 200.0]);
}

#[test]
fn req_11_008_settings_that_cannot_work_are_refused() {
    let mut r = bc_doc::RotarySettings {
        enabled: true,
        kind: RotaryKind::Chuck,
        axis: RotaryAxis::A,
        travel_only: true,
        ..Default::default()
    };
    assert!(r.validate().unwrap_err().contains("section"));
    r.section = 10.0;
    r.validate().unwrap();
    r.object_diameter = 5.0;
    assert!(r.validate().is_err());
    r.object_diameter = f64::NAN;
    assert!(r.validate().is_err());
}
