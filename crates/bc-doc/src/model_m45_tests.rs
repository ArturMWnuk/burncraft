//! Kody i dane zmienne w pliku projektu (ADR 0020, schemat 10).

use std::sync::Arc;

use bc_codes::{CodeSpec, Symbology};
use serde_json::json;

use crate::bcraft::{document_from_json, from_bytes, to_bytes, Extras};
use crate::data::{Binding, Field, ImageBinding, Table};
use crate::{Document, Kind};

fn sample() -> Document {
    let mut d = Document::new("Etykiety");
    let spec = CodeSpec::new(Symbology::Qr, "SN {nr}");
    let path = bc_codes::layout(&spec).unwrap().path.to_svg();
    let id = d
        .add(
            1,
            Kind::Code {
                spec: Box::new(spec),
                d: path,
            },
        )
        .unwrap();
    d.find_mut(id).unwrap().data = Some(Box::new(Binding {
        offset: 2,
        ..Binding::default()
    }));
    d.data.record = 7;
    d.data.fields.insert(
        "nr".into(),
        Field::Serial {
            start: 100,
            step: 1,
            end: Some(999),
            digits: 5,
            radix: 10,
            wrap: false,
        },
    );
    d.data.sources.insert(
        "lista".into(),
        Table {
            path: "lista.csv".into(),
            sheet: None,
            header: true,
            delimiter: None,
            columns: vec!["Imię".into(), "Logo".into()],
            rows: Arc::new(vec![vec!["Żaneta".into(), "logo.svg".into()]]),
        },
    );
    d
}

#[test]
fn req_02_015_016_codes_and_data_survive_the_project_file() {
    let d = sample();
    d.validate().unwrap();
    let bytes = to_bytes(&d, &Extras::default()).unwrap();
    let (back, _) = from_bytes(&bytes).unwrap();
    assert_eq!(back, d);
    let (t, b) = back.objects[0].template().unwrap();
    assert_eq!((t.as_str(), b.offset), ("SN {nr}", 2));
    assert_eq!(back.objects[0].kind.type_name(), "code");
    // kod ma kontury bez ponownego kodowania
    assert!(back.bbox().unwrap().unwrap().width() > 5.0);
}

#[test]
fn req_02_047_schema_9_gets_empty_data() {
    let mut v = serde_json::to_value(Document::new("Stary")).unwrap();
    v["schema"] = json!(9);
    assert!(v.get("data").is_none());
    let d = document_from_json(&v.to_string()).unwrap();
    assert!(d.data.is_default() && d.bound().is_empty());
}

#[test]
fn req_02_016_damaged_descriptions_are_refused() {
    let broken = |f: &dyn Fn(&mut Document)| {
        let mut d = sample();
        f(&mut d);
        document_from_json(&serde_json::to_string(&d).unwrap()).unwrap_err()
    };
    broken(&|d| d.data.record = 0);
    broken(&|d| {
        let t = d.data.sources.get_mut("lista").unwrap();
        t.rows = Arc::new(vec![vec!["jedna kolumna".into()]]);
    });
    broken(&|d| {
        if let Kind::Code { spec, .. } = &mut d.objects[0].kind {
            spec.module = 0.0;
        }
    });
    broken(&|d| {
        d.objects[0].data.as_mut().unwrap().image = Some(ImageBinding {
            template: "{Logo}".into(),
            w: 0.0,
            h: 10.0,
            shown: String::new(),
            error: None,
        });
    });
}
