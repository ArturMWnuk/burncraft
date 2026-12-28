//! M4.1 — biblioteka materiałów (REQ-07-083…091, ADR 0016): wpisy, zdjęcia,
//! stosowanie do warstwy, łączenie, CSV i JSON.

use std::path::{Path, PathBuf};

use base64::Engine;
use bc_commands::prefs::PrefStore;
use bc_commands::{CmdError, Registry, SafetyTier, Workbench};
use serde_json::{json, Value};

fn run(r: &Registry, w: &mut Workbench, id: &str, p: Value) -> Value {
    w.execute(r, id, p.clone())
        .unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn err(r: &Registry, w: &mut Workbench, id: &str, p: Value) -> CmdError {
    w.execute(r, id, p).unwrap_err()
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bc-m41-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn bench(dir: &Path) -> Workbench {
    Workbench {
        prefs: Some(PrefStore::new(dir)),
        ..Default::default()
    }
}

fn png() -> Vec<u8> {
    let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
    v.extend_from_slice(b"piksele");
    v
}

fn plywood() -> Value {
    json!({
        "material": "Sklejka brzozowa", "thickness": 3.0, "operation": "Cięcie",
        "device": "K40 w garażu", "source": "co2", "lens_focal": 50.8,
        "note": "nadmuch 1 bar; druga strona \"ładna\"",
        "settings": {"mode": "line", "speed": 12.5, "power_max": 65, "power_min": 40, "passes": 2,
            "air_assist": true, "params": {"kerf": 0.08, "z_step": 0.5, "scan_offsets": [{"speed": 100, "offset": 0.05}]}}
    })
}

fn save(r: &Registry, w: &mut Workbench, e: Value) -> String {
    run(r, w, "material.save", json!({ "entry": e }))["entry"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn ids(v: &Value) -> Vec<String> {
    v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn req_07_083_hierarchy_material_thickness_operation() {
    let (r, dir) = (Registry::builtin(), tmp("tree"));
    let mut w = bench(&dir);
    // biblioteka zaczyna pusta — program nie podaje gotowych ustawień
    let v = run(&r, &mut w, "material.list", json!({}));
    assert_eq!(v["entries"], json!([]));
    assert_eq!(v["tree"], json!([]));
    let a = save(&r, &mut w, plywood());
    let mut e = plywood();
    e["thickness"] = json!(6);
    let b = save(&r, &mut w, e.clone());
    e["operation"] = json!("Grawer");
    e["thickness"] = Value::Null;
    let c = save(&r, &mut w, e.clone());
    e["material"] = json!("Akryl");
    let d = save(&r, &mut w, e);
    // druga sesja czyta ten sam plik
    let mut w2 = bench(&dir);
    let v = run(&r, &mut w2, "material.list", json!({}));
    let t = &v["tree"];
    assert_eq!(t[0]["material"], "Akryl");
    assert_eq!(t[1]["material"], "Sklejka brzozowa");
    let th: Vec<&Value> = t[1]["thicknesses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| &x["thickness"])
        .collect();
    assert_eq!(th, [&Value::Null, &json!(3.0), &json!(6.0)]);
    assert_eq!(t[1]["thicknesses"][1]["operations"][0]["id"], json!(a));
    assert_eq!(
        t[1]["thicknesses"][1]["operations"][0]["operation"],
        "Cięcie"
    );
    assert_eq!(ids(&v), [d, c, a.clone(), b]);
    // edycja zachowuje identyfikator, zmiana częściowa zachowuje resztę
    let v = run(
        &r,
        &mut w,
        "material.save",
        json!({"entry": {"id": a, "note": "nowa"}}),
    );
    assert_eq!(v["entry"]["id"], json!(a));
    assert_eq!(v["entry"]["note"], "nowa");
    assert_eq!(v["entry"]["settings"]["params"]["kerf"], 0.08);
    // usuwanie
    run(&r, &mut w, "material.delete", json!({ "ids": [a] }));
    assert_eq!(
        err(&r, &mut w, "material.get", json!({ "id": a })).code,
        "not_found"
    );
    assert!(dir.join("materials.json.bak").exists());
}

#[test]
fn req_07_083_bad_entries_and_damaged_file_change_nothing() {
    let (r, dir) = (Registry::builtin(), tmp("bad"));
    let mut w = bench(&dir);
    for (k, v) in [
        ("material", json!("  ")),
        ("operation", json!("")),
        ("thickness", json!(-1)),
        ("lens_focal", json!(0)),
        ("source", json!("latarka")),
        ("settings", json!({"mode": "line", "speed": 0})),
        (
            "settings",
            json!({"mode": "line", "speed": 5, "power_max": 200}),
        ),
        (
            "settings",
            json!({"mode": "line", "speed": 5, "params": {"interval": 0}}),
        ),
    ] {
        let mut e = plywood();
        e[k] = v;
        assert_eq!(
            err(&r, &mut w, "material.save", json!({ "entry": e })).code,
            "invalid_params",
            "{k}"
        );
    }
    let f = dir.join("materials.json");
    assert!(!f.exists());
    std::fs::write(&f, "{ to nie json").unwrap();
    let e = err(&r, &mut w, "material.save", json!({"entry": plywood()}));
    assert!(e.message.contains("materials.json"), "{e}");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "{ to nie json");
    // bez katalogu preferencji
    let mut w = Workbench::default();
    assert_eq!(
        err(&r, &mut w, "material.list", json!({})).code,
        "invalid_state"
    );
}

#[test]
fn req_07_084_entry_assigned_to_device_and_source() {
    let (r, dir) = (Registry::builtin(), tmp("device"));
    let mut w = bench(&dir);
    let a = save(&r, &mut w, plywood());
    let mut e = plywood();
    e["device"] = Value::Null;
    e["source"] = json!("diode");
    let b = save(&r, &mut w, e.clone());
    e["device"] = json!("Dioda 10 W");
    let c = save(&r, &mut w, e);
    let got = |w: &mut Workbench, p| ids(&run(&r, w, "material.list", p));
    // urządzenie: wpisy tego urządzenia i wpisy bez przypisania
    let v = got(&mut w, json!({"device": "K40 w garażu"}));
    assert_eq!(v, [b.clone(), a.clone()]);
    let mut v = got(&mut w, json!({"source": "diode"}));
    v.sort();
    let mut want = vec![b, c];
    want.sort();
    assert_eq!(v, want);
    assert_eq!(got(&mut w, json!({"source": "co2"})), [a]);
}

#[test]
fn req_15_048_search_words_thickness_and_polish_letters() {
    let (r, dir) = (Registry::builtin(), tmp("search"));
    let mut w = bench(&dir);
    let a = save(&r, &mut w, plywood());
    let mut e = plywood();
    e["thickness"] = json!(0.3);
    let b = save(&r, &mut w, e);
    let got = |w: &mut Workbench, q: &str| ids(&run(&r, w, "material.list", json!({ "query": q })));
    assert_eq!(got(&mut w, "sklejka 3 mm"), std::slice::from_ref(&a));
    assert_eq!(got(&mut w, "SKLEJKA 3mm ciecie"), std::slice::from_ref(&a));
    assert_eq!(got(&mut w, "0,3"), std::slice::from_ref(&b));
    assert_eq!(got(&mut w, "garaz ladna"), [b, a]);
    assert!(got(&mut w, "akryl").is_empty());
}

#[test]
fn req_07_085_req_07_087_note_and_lens_kept() {
    let (r, dir) = (Registry::builtin(), tmp("note"));
    let mut w = bench(&dir);
    let a = save(&r, &mut w, plywood());
    let e = run(&r, &mut bench(&dir), "material.get", json!({ "id": a }))["entry"].clone();
    assert_eq!(e["note"], "nadmuch 1 bar; druga strona \"ładna\"");
    assert_eq!(e["lens_focal"], 50.8);
    let v = run(
        &r,
        &mut w,
        "material.save",
        json!({"entry": {"id": a, "lens_focal": null}}),
    );
    assert_eq!(v["entry"]["lens_focal"], Value::Null);
}

#[test]
fn req_07_086_photos_of_entry() {
    let (r, dir) = (Registry::builtin(), tmp("photo"));
    let mut w = bench(&dir);
    let a = save(&r, &mut w, plywood());
    let b = save(&r, &mut w, {
        let mut e = plywood();
        e["thickness"] = json!(5);
        e
    });
    let f = dir.join("zdjęcie.png");
    std::fs::write(&f, png()).unwrap();
    let v = run(
        &r,
        &mut w,
        "material.photo_add",
        json!({"id": a, "path": f}),
    );
    let name = v["entry"]["photos"][0].as_str().unwrap().to_string();
    let b64 = base64::engine::general_purpose::STANDARD.encode(png());
    // to samo zdjęcie z pamięci: ta sama nazwa, jeden plik
    let v = run(
        &r,
        &mut w,
        "material.photo_add",
        json!({"id": b, "data": b64}),
    );
    assert_eq!(v["entry"]["photos"], json!([name]));
    let p = run(&r, &mut w, "material.photo", json!({ "name": name }));
    assert_eq!(p["mime"], "image/png");
    assert_eq!(p["data"], json!(b64));
    let file = dir.join("material-photos").join(&name);
    run(
        &r,
        &mut w,
        "material.photo_remove",
        json!({"id": a, "name": name}),
    );
    assert!(file.exists(), "używa go drugi wpis");
    run(&r, &mut w, "material.delete", json!({ "ids": [b] }));
    assert!(!file.exists());
    // nie-obraz i wyjście poza folder
    std::fs::write(&f, "tekst").unwrap();
    assert_eq!(
        err(
            &r,
            &mut w,
            "material.photo_add",
            json!({"id": a, "path": f})
        )
        .code,
        "invalid_params"
    );
    assert_eq!(
        err(
            &r,
            &mut w,
            "material.photo",
            json!({"name": "../materials.json"})
        )
        .code,
        "invalid_params"
    );
}

#[test]
fn req_07_088_apply_entry_to_layer() {
    let (r, dir) = (Registry::builtin(), tmp("apply"));
    let mut w = bench(&dir);
    let a = save(&r, &mut w, plywood());
    run(
        &r,
        &mut w,
        "layer.set",
        json!({"index": 3, "name": "Kontur", "color": "#123456", "output": false}),
    );
    run(
        &r,
        &mut w,
        "layer.params",
        json!({"index": 3, "params": {"gcode_pre": "M8", "priority": 4, "overcut": 1.0}}),
    );
    let v = run(
        &r,
        &mut w,
        "material.apply",
        json!({"layer": 3, "entry_id": a}),
    );
    let l = &v["layer"];
    assert_eq!(l["speed"], 12.5);
    assert_eq!(l["power_max"], 65.0);
    assert_eq!(l["passes"], 2);
    assert_eq!(l["params"]["kerf"], 0.08);
    // ustawienia spoza wpisu wracają do wartości domyślnych…
    assert_eq!(l["params"]["overcut"], 0.0);
    // …a nazwa, kolor, wyjście, makra i priorytet warstwy zostają
    assert_eq!(l["name"], "Kontur");
    assert_eq!(l["color"], "#123456");
    assert_eq!(l["output"], false);
    assert_eq!(l["params"]["gcode_pre"], "M8");
    assert_eq!(l["params"]["priority"], 4);
    run(&r, &mut w, "edit.undo", json!({}));
    assert_eq!(w.active().doc.layer(3).unwrap().speed, 100.0);
    assert_eq!(
        err(
            &r,
            &mut w,
            "material.apply",
            json!({"layer": 3, "entry_id": "brak"})
        )
        .code,
        "not_found"
    );
    // zapis ustawień warstwy jako nowy wpis, bez makr G-code
    run(&r, &mut w, "edit.redo", json!({}));
    let v = run(
        &r,
        &mut w,
        "material.from_layer",
        json!({"layer": 3, "material": "MDF", "thickness": 3, "operation": "Cięcie"}),
    );
    assert_eq!(v["entry"]["settings"]["speed"], 12.5);
    assert!(!v.to_string().contains("M8"), "{v}");
    assert_eq!(
        r.get("material.apply").unwrap().spec.safety_tier,
        SafetyTier::Design
    );
}

#[test]
fn req_07_091_json_round_trip_with_photos() {
    let (r, dir) = (Registry::builtin(), tmp("json"));
    let mut w = bench(&dir.join("a"));
    let a = save(&r, &mut w, plywood());
    let b64 = base64::engine::general_purpose::STANDARD.encode(png());
    run(
        &r,
        &mut w,
        "material.photo_add",
        json!({"id": a, "data": b64}),
    );
    let f = dir.join("lib.json");
    let v = run(&r, &mut w, "material.export", json!({ "path": f }));
    assert_eq!(v["entries"], 1);
    let mut w2 = bench(&dir.join("b"));
    let v = run(&r, &mut w2, "material.import", json!({ "path": f }));
    assert_eq!(v["added"], 1);
    let (x, y) = (
        run(&r, &mut w, "material.get", json!({ "id": a })),
        run(&r, &mut w2, "material.get", json!({ "id": a })),
    );
    assert_eq!(x["entry"], y["entry"]);
    let name = &y["entry"]["photos"][0];
    assert_eq!(
        run(&r, &mut w2, "material.photo", json!({ "name": name }))["data"],
        json!(b64)
    );
    // ponowny import nic nie zmienia
    let v = run(&r, &mut w2, "material.import", json!({ "path": f }));
    assert_eq!((&v["added"], &v["unchanged"]), (&json!(0), &json!(1)));
}

#[test]
fn req_07_091_import_drops_foreign_gcode_macros() {
    let (r, dir) = (Registry::builtin(), tmp("macro"));
    let mut w = bench(&dir.join("a"));
    save(&r, &mut w, plywood());
    let f = dir.join("lib.json");
    run(&r, &mut w, "material.export", json!({ "path": f }));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    v["entries"][0]["settings"]["params"]["gcode_pre"] = json!("M3 S1000");
    std::fs::write(&f, v.to_string()).unwrap();
    let mut w2 = bench(&dir.join("b"));
    let r2 = run(&r, &mut w2, "material.import", json!({ "path": f }));
    assert!(r2["warnings"][0].as_str().unwrap().contains("G-code"));
    let all = run(&r, &mut w2, "material.list", json!({}));
    assert!(!all.to_string().contains("M3 S1000"));
}

#[test]
fn req_07_089_merge_conflicts() {
    let (r, dir) = (Registry::builtin(), tmp("merge"));
    let mut w = bench(&dir.join("a"));
    let a = save(&r, &mut w, plywood());
    let f = dir.join("lib.json");
    run(&r, &mut w, "material.export", json!({ "path": f }));
    // mój wpis zmieniony po eksporcie
    run(
        &r,
        &mut w,
        "material.save",
        json!({"entry": {"id": a, "note": "moje"}}),
    );
    let note =
        |w: &mut Workbench| run(&r, w, "material.get", json!({ "id": a }))["entry"]["note"].clone();
    let dry = run(
        &r,
        &mut w,
        "material.import",
        json!({"path": f, "conflict": "replace", "dry_run": true}),
    );
    assert_eq!(dry["updated"], 1);
    assert_eq!(note(&mut w), "moje");
    let v = run(&r, &mut w, "material.import", json!({ "path": f }));
    assert_eq!(v["kept"], 1);
    assert_eq!(v["conflicts"][0]["id"], json!(a));
    assert_eq!(note(&mut w), "moje");
    // mój jest nowszy
    let v = run(
        &r,
        &mut w,
        "material.import",
        json!({"path": f, "conflict": "newer"}),
    );
    assert_eq!(v["kept"], 1);
    let v = run(
        &r,
        &mut w,
        "material.import",
        json!({"path": f, "conflict": "both"}),
    );
    assert_eq!(v["added"], 1);
    assert_eq!(ids(&run(&r, &mut w, "material.list", json!({}))).len(), 2);
    let v = run(
        &r,
        &mut w,
        "material.import",
        json!({"path": f, "conflict": "replace"}),
    );
    assert_eq!(v["updated"], 1);
    assert_ne!(note(&mut w), "moje");
    // ten sam klucz z innym id (np. z drugiego komputera) to też konflikt, nie drugi wpis
    let mut w2 = bench(&dir.join("b"));
    let mut e = plywood();
    e["material"] = json!("sklejka BRZOZOWA");
    e["settings"]["speed"] = json!(20);
    save(&r, &mut w2, e);
    let v = run(&r, &mut w2, "material.import", json!({ "path": f }));
    assert_eq!((&v["added"], &v["kept"]), (&json!(0), &json!(1)));
}

#[test]
fn req_07_090_csv_round_trip_and_spreadsheet_edits() {
    let (r, dir) = (Registry::builtin(), tmp("csv"));
    let mut w = bench(&dir.join("a"));
    let mut e = plywood();
    e["note"] = json!("=1+1; wiersz\ndrugi \"cytat\"");
    let a = save(&r, &mut w, e);
    let get = |w: &mut Workbench| run(&r, w, "material.get", json!({ "id": a }))["entry"].clone();
    let orig = get(&mut w);
    for (i, sep) in [",", ";"].iter().enumerate() {
        let f = dir.join(format!("lib{i}.csv"));
        run(
            &r,
            &mut w,
            "material.export",
            json!({"path": f, "separator": sep}),
        );
        let text = std::fs::read_to_string(&f).unwrap();
        // średnik = przecinek dziesiętny (polski arkusz); formuła z apostrofem
        assert!(
            text.contains(if *sep == ";" { "12,5" } else { "12.5" }),
            "{text}"
        );
        assert!(text.contains("'=1+1"), "{text}");
        let mut w2 = bench(&dir.join(format!("b{i}")));
        run(&r, &mut w2, "material.import", json!({ "path": f }));
        let mut got = get(&mut w2);
        got["modified_ms"] = orig["modified_ms"].clone();
        assert_eq!(got, orig, "separator {sep}");
    }
    // plik z arkusza: BOM, część kolumn, bez id, przecinek dziesiętny
    let f = dir.join("arkusz.csv");
    std::fs::write(
        &f,
        "\u{feff}material;thickness_mm;operation;mode;speed_mm_s;power_max_pct;kolor\r\nFilc;2,5;Cięcie;line;30,5;45;czerwony\r\n",
    )
    .unwrap();
    let v = run(&r, &mut w, "material.import", json!({ "path": f }));
    assert_eq!(v["added"], 1);
    assert!(v["warnings"][0].as_str().unwrap().contains("kolor"));
    let l = run(&r, &mut w, "material.list", json!({"query": "filc"}));
    let e = &l["entries"][0];
    assert_eq!(e["thickness"], 2.5);
    assert_eq!(e["settings"]["speed"], 30.5);
    assert_eq!(e["settings"]["power_max"], 45.0);
}

#[test]
fn req_07_090_csv_error_names_row_and_changes_nothing() {
    let (r, dir) = (Registry::builtin(), tmp("csverr"));
    let mut w = bench(&dir);
    let f = dir.join("x.csv");
    std::fs::write(
        &f,
        "material,operation,mode,speed_mm_s,power_max_pct\nFilc,Cięcie,line,30,45\nFilc,Grawer,fill,szybko,45\n",
    )
    .unwrap();
    let e = err(&r, &mut w, "material.import", json!({ "path": f }));
    assert!(
        e.message.contains("wiersz 3") && e.message.contains("speed_mm_s"),
        "{e}"
    );
    assert!(ids(&run(&r, &mut w, "material.list", json!({}))).is_empty());
    std::fs::write(&f, "a,b\n1,2\n").unwrap();
    assert!(err(&r, &mut w, "material.import", json!({ "path": f }))
        .message
        .contains("material"));
}
