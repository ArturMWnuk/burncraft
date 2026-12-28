//! M4.2 — obrazy przez MCP (REQ-15-035, 088, ADR 0017).

use super::*;
use serde_json::json;

fn rpc(s: &mut Server, method: &str, params: Value) -> Value {
    let r = s
        .handle(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
        .unwrap();
    assert!(r.get("error").is_none(), "{method}: {r}");
    r["result"].clone()
}

fn server() -> Server {
    let mut s = Server::new(Session::default(), Config::default());
    rpc(
        &mut s,
        "initialize",
        json!({"protocolVersion": "2025-06-18", "clientInfo": {"name": "t", "version": "1"}}),
    );
    s
}

fn picture(name: &str) -> String {
    let px: Vec<u8> = (0..400u32).map(|i| (i % 256) as u8).collect();
    let p = std::env::temp_dir().join(format!("bc-mcp-m42-{name}-{}.png", std::process::id()));
    std::fs::write(
        &p,
        bc_image::encode(&px, 20, 20, 254.0, bc_image::OutFormat::Png).unwrap(),
    )
    .unwrap();
    p.to_string_lossy().into_owned()
}

#[test]
fn req_15_035_place_image_tool() {
    let mut s = server();
    let r = rpc(
        &mut s,
        "tools/call",
        json!({"name": "place_image", "arguments":
        {"path": picture("tool"), "x": 10, "y": 10, "width": 40, "settings": {"mode": "atkinson"}}}),
    );
    assert_eq!(r["isError"], false, "{r}");
    let v = &r["structuredContent"];
    assert_eq!(v["size"], json!([40.0, 40.0]));
    let q = rpc(
        &mut s,
        "tools/call",
        json!({"name": "query_objects", "arguments": {"type": "image"}}),
    );
    assert_eq!(q["structuredContent"]["objects"][0]["id"], v["id"]);
}

#[test]
fn req_15_088_engrave_photo_prompt() {
    let mut s = server();
    assert!(rpc(&mut s, "prompts/list", json!({}))
        .to_string()
        .contains("engrave_photo"));
    let r = rpc(
        &mut s,
        "prompts/get",
        json!({"name": "engrave_photo", "arguments": {"path": "foto.jpg", "material": "Lipa", "width": "80"}}),
    );
    let t = r["messages"][0]["content"]["text"].as_str().unwrap();
    for k in [
        "foto.jpg",
        "Lipa",
        "80",
        "place_image",
        "image.preview",
        "image.set",
        "create_material_test",
        "job.start",
        "potwierdz",
    ] {
        assert!(t.contains(k), "brak {k}: {t}");
    }
}
