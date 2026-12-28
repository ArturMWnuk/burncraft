//! Własne ustawienia cięcia obiektu (`cut`, ADR 0016 §4): podział warstwy na przebiegi.

mod common;

use bc_doc::{Document, LayerMode};
use common::*;
use serde_json::{json, Value};

/// Dokument z obiektami warstwy 0; `cut` podane w JSON jak w pliku projektu.
fn doc(cuts: &[Value]) -> Document {
    let mut d = Document::new("t");
    for i in 0..cuts.len() {
        d.add(0, rect(10.0 + 20.0 * i as f64, 10.0, 10.0, 10.0))
            .unwrap();
    }
    let mut v = serde_json::to_value(&d).unwrap();
    for (i, c) in cuts.iter().enumerate() {
        if !c.is_null() {
            v["objects"][i]["cut"] = c.clone();
        }
    }
    bc_doc::bcraft::document_from_json(&v.to_string()).unwrap()
}

#[test]
fn req_07_094_objects_with_own_cut_become_separate_ops() {
    let d = doc(&[
        json!({"power_max": 30, "speed": 50}),
        Value::Null,
        json!({"power_max": 60, "speed": 50, "passes": 2}),
        json!({"power_max": 30, "speed": 50}),
    ]);
    let j = plan(&d);
    let got: Vec<(f64, f64, u32, usize)> = j
        .ops
        .iter()
        .map(|o| {
            (
                o.settings.power_max,
                o.settings.speed,
                o.pass,
                o.objects.len(),
            )
        })
        .collect();
    // najpierw obiekty bez własnych ustawień, potem zestawy w kolejności obiektów
    assert_eq!(
        got,
        [
            (20.0, 100.0, 0, 1),
            (30.0, 50.0, 0, 2),
            (60.0, 50.0, 0, 1),
            (60.0, 50.0, 1, 1)
        ]
    );
    assert!(j.ops.iter().all(|o| o.layer == 0));
    // moc minimalna warstwy (10 %) nie przekracza mocy pola
    let j = plan(&doc(&[json!({"power_max": 5})]));
    assert_eq!(j.ops[0].settings.power_min, 5.0);
}

#[test]
fn req_07_095_cut_changes_interval_z_pulse_and_scan_offset() {
    let mut d = doc(&[
        json!({"interval": 1.0, "z_offset": 2.5, "pwm_hz": 20000, "pulse_ns": 120}),
        json!({"interval": 2.0, "scan_offset": 0.3}),
    ]);
    set_mode(&mut d, 0, LayerMode::Fill);
    let j = plan(&d);
    assert_eq!(j.ops.len(), 2);
    let v = serde_json::to_value(&j.ops[0].settings).unwrap();
    assert_eq!(v["pulse_ns"], 120.0);
    assert_eq!(v["pwm_hz"], 20000);
    assert_eq!(j.ops[0].z, 2.5);
    assert_eq!(j.ops[1].z, 0.0);
    let rows = |op: usize| {
        let mut y: Vec<i64> = op_segs(&j, op)
            .iter()
            .filter(|s| s.power > 0.0)
            .map(|s| (s.to.y * 1000.0).round() as i64)
            .collect();
        y.sort_unstable();
        y.dedup();
        y.len()
    };
    assert_eq!((rows(0), rows(1)), (10, 5));
    // powrotne linie drugiego pola są przesunięte o scan offset
    let x: Vec<f64> = op_segs(&j, 1)
        .iter()
        .filter(|s| s.power > 0.0)
        .map(|s| s.to.x)
        .collect();
    assert!(x.iter().any(|v| (v - 30.3).abs() < 1e-6), "{x:?}");
}

#[test]
fn req_07_094_group_passes_cut_to_children() {
    let mut d = doc(&[Value::Null, json!({"power_max": 80})]);
    let kids = std::mem::take(&mut d.objects);
    d.add(0, bc_doc::Kind::Group { children: kids }).unwrap();
    let mut v = serde_json::to_value(&d).unwrap();
    v["objects"][0]["cut"] = json!({"power_max": 40, "speed": 30});
    let d = bc_doc::bcraft::document_from_json(&v.to_string()).unwrap();
    let j = plan(&d);
    let got: Vec<(f64, f64)> = j
        .ops
        .iter()
        .map(|o| (o.settings.power_max, o.settings.speed))
        .collect();
    // pole dziecka ma pierwszeństwo, reszta z grupy
    assert_eq!(got, [(40.0, 30.0), (80.0, 30.0)]);
}

#[test]
fn req_02_047_schema_6_keeps_cut_and_rejects_bad_values() {
    let d = doc(&[json!({"power_max": 30})]);
    let back = bc_doc::bcraft::document_from_json(&serde_json::to_string(&d).unwrap()).unwrap();
    assert_eq!(back, d);
    for bad in [
        json!({"power_max": 130}),
        json!({"speed": 0}),
        json!({"passes": 0}),
        json!({"interval": 0}),
        json!({"pulse_ns": -1}),
    ] {
        let mut v = serde_json::to_value(&d).unwrap();
        v["objects"][0]["cut"] = bad.clone();
        assert!(
            bc_doc::bcraft::document_from_json(&v.to_string()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn req_15_056_power_limit_checks_objects_with_own_cut() {
    let d = doc(&[json!({"power_max": 30}), json!({"power_max": 90})]);
    let j = plan_with(
        &d,
        bc_plan::PlanOptions {
            power_limit: Some(80.0),
            ..Default::default()
        },
    );
    let w: Vec<&bc_plan::Warning> = j
        .warnings
        .iter()
        .filter(|w| w.code == "power_above_limit")
        .collect();
    assert_eq!(w.len(), 1);
    assert!(w[0].message.contains("90"), "{}", w[0].message);
}
