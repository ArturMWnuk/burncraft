//! Narzędzie `detect_material_outline` i korekta położenia widoczna dla agenta (M5.2).

use serde_json::{json, Value};

use crate::{Config, Server};

fn tool(s: &mut Server, name: &str, args: Value) -> Value {
    s.handle(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}))
        .unwrap()["result"]
        .clone()
}

fn user(s: &mut Server, id: &str, p: Value) {
    s.bench.execute(&s.reg, id, p).unwrap();
}

#[test]
fn req_15_077_detect_material_outline() {
    let file = std::env::temp_dir().join(format!("bc-mcp-stock-{}.png", std::process::id()));
    // zdjęcie z góry, 1 px = 1 mm: jasny arkusz 200 × 120 mm z otworem 40 × 30 mm
    let px: Vec<u8> = (0..400 * 400)
        .map(|i| {
            let (x, y) = (i % 400, i / 400);
            let sheet = (100..300).contains(&x) && (180..300).contains(&y);
            let hole = (150..190).contains(&x) && (200..230).contains(&y);
            if sheet && !hole {
                210
            } else {
                40
            }
        })
        .collect();
    let png = bc_image::encode(&px, 400, 400, 25.4, bc_image::OutFormat::Png).unwrap();
    std::fs::write(&file, png).unwrap();
    let mut s = crate::tests_m2::server_with(Config::default());
    let r = tool(&mut s, "detect_material_outline", json!({}));
    assert_eq!(r["isError"], true);
    assert!(r.to_string().contains("wyrównana"), "{r}");
    user(
        &mut s,
        "camera.save",
        json!({"name": "k", "source": {"kind": "file", "path": file}}),
    );
    user(
        &mut s,
        "camera.align",
        json!({"size": [400, 400], "points": [
            {"px": [0, 0], "mm": [0, 400]}, {"px": [400, 0], "mm": [400, 400]},
            {"px": [400, 400], "mm": [400, 0]}, {"px": [0, 400], "mm": [0, 0]}]}),
    );
    let r = tool(&mut s, "detect_material_outline", json!({}));
    assert_eq!(r["isError"], false, "{r}");
    let k = &r["structuredContent"]["sheets"][0];
    let size: [f64; 2] = serde_json::from_value(k["rect"]["size"].clone()).unwrap();
    assert!(
        (size[0] - 200.0).abs() < 1.0 && (size[1] - 120.0).abs() < 1.0,
        "{size:?}"
    );
    let c: [f64; 2] = serde_json::from_value(k["rect"]["corners"][0].clone()).unwrap();
    assert!(
        (c[0] - 100.0).abs() < 1.0 && (c[1] - 100.0).abs() < 1.0,
        "{c:?}"
    );
    assert_eq!(k["rectangular"], true);
    assert_eq!(k["holes"].as_array().unwrap().len(), 1);
    // agent może dopasować zadanie i widzi czynną korektę
    let run = |s: &mut Server, id: &str, p: Value| {
        let r = tool(s, "execute", json!({"id": id, "params": p}));
        assert_eq!(r["isError"], false, "{id}: {r}");
        r
    };
    run(
        &mut s,
        "shape.rect",
        json!({"x": 10, "y": 10, "w": 30, "h": 20, "layer": 0}),
    );
    run(&mut s, "stock.follow", json!({"to": "corner"}));
    let r = run(&mut s, "plan.job", json!({}));
    assert!(r.to_string().contains("position_correction"), "{r}");
    let r = run(&mut s, "pnc.status", json!({}));
    assert!(r.to_string().contains("material"), "{r}");
    let _ = std::fs::remove_file(&file);
}
