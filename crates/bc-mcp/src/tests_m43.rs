//! Narzędzia MCP M4.3: `trace_image` i symulacja wypalenia w `render_preview`.

use bc_image::{encode, OutFormat};
use serde_json::{json, Value};

use crate::{Config, Server};

fn call(s: &mut Server, name: &str, args: Value) -> Value {
    s.handle(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": name, "arguments": args}}))
        .unwrap()["result"]
        .clone()
}

#[test]
fn req_15_036_trace_image_tool() {
    let mut s = crate::tests_m2::server_with(Config::default());
    let px: Vec<u8> = (0..2500usize)
        .map(|i| {
            if (10..40).contains(&(i % 50)) && (10..40).contains(&(i / 50)) {
                0
            } else {
                255
            }
        })
        .collect();
    let f = std::env::temp_dir().join(format!("bc-mcp-trace-{}.png", std::process::id()));
    std::fs::write(&f, encode(&px, 50, 50, 254.0, OutFormat::Png).unwrap()).unwrap();
    let r = call(
        &mut s,
        "trace_image",
        json!({"path": f, "width": 50, "options": {"ignore": 5}}),
    );
    std::fs::remove_file(&f).unwrap();
    assert_eq!(r["isError"], false, "{r}");
    let c = &r["structuredContent"];
    let c = c.get("result").unwrap_or(c);
    assert_eq!(c["contours"], 1, "{r}");
    assert_eq!(s.bench.active().doc.objects.len(), 1);
}

#[test]
fn req_15_024_render_preview_burn_sim() {
    let mut s = crate::tests_m2::server_with(Config::default());
    call(
        &mut s,
        "execute",
        json!({"id": "shape.rect", "params": {"x": 50, "y": 50, "w": 100, "h": 50, "layer": 2}}),
    );
    let r = call(
        &mut s,
        "render_preview",
        json!({"mode": "burn_sim", "max_size": 400, "laser": {"watts": 20}}),
    );
    assert_eq!(r["isError"], false, "{}", r["content"][0]["text"]);
    assert_eq!(r["content"][0]["type"], "image");
    let c = &r["structuredContent"];
    assert_eq!(
        (c["mode"].as_str(), c["width"].as_u64()),
        (Some("burn_sim"), Some(400))
    );
    assert!(c["energy"].as_f64().unwrap() > 0.0);
    assert!(c["note"].as_str().unwrap().contains("przybliżenie"));
    let r = call(
        &mut s,
        "render_preview",
        json!({"mode": "burn_sim", "laser": {"spot": 0}}),
    );
    assert_eq!(r["isError"], true);
}
