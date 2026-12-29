//! Narzędzia kamer (M5.1): obraz jako treść odpowiedzi, nakładka i granice uprawnień agenta.

use base64::Engine;
use serde_json::{json, Value};

use crate::{Config, Server};

fn tool(s: &mut Server, name: &str, args: Value) -> Value {
    s.handle(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}))
        .unwrap()["result"]
        .clone()
}

/// Polecenie użytkownika (nie agenta).
fn user(s: &mut Server, id: &str, p: Value) {
    s.bench.execute(&s.reg, id, p).unwrap();
}

#[test]
fn req_15_075_req_15_076_camera_tools() {
    let file = std::env::temp_dir().join(format!("bc-mcp-cam-{}.png", std::process::id()));
    let png = bc_image::encode(
        &[90u8; 320 * 240],
        320,
        240,
        254.0,
        bc_image::OutFormat::Png,
    )
    .unwrap();
    std::fs::write(&file, &png).unwrap();
    let mut s = crate::tests_m2::server_with(Config::default());
    let r = tool(&mut s, "camera_capture", json!({}));
    assert_eq!(r["isError"], true);
    // adres kamery ustawia tylko użytkownik
    let save = json!({"id": "camera.save", "params": {"name": "k", "source": {"kind": "file", "path": file}}});
    let r = tool(&mut s, "execute", save.clone());
    assert_eq!(r["isError"], true, "{r}");
    user(&mut s, "camera.save", save["params"].clone());
    let r = tool(&mut s, "camera_capture", json!({"max_size": 160}));
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(r["content"][0]["type"], "image");
    assert_eq!(r["content"][0]["mimeType"], "image/png");
    let data = base64::engine::general_purpose::STANDARD
        .decode(r["content"][0]["data"].as_str().unwrap())
        .unwrap();
    assert_eq!(&data[1..4], b"PNG");
    // obraz jest w odpowiedzi raz, a nie drugi raz w danych
    assert_eq!(r["structuredContent"]["width"], 160);
    assert!(r["structuredContent"].get("png").is_none());
    let r = tool(&mut s, "camera_capture", json!({"rectified": true}));
    assert!(r.to_string().contains("wyrównania"), "{r}");
    let r = tool(&mut s, "camera_update_overlay", json!({}));
    assert_eq!(r["isError"], true);
    user(
        &mut s,
        "camera.align",
        json!({"size": [320, 240], "points": [
            {"px": [0, 0], "mm": [0, 300]}, {"px": [320, 0], "mm": [400, 300]},
            {"px": [320, 240], "mm": [400, 0]}, {"px": [0, 240], "mm": [0, 0]}]}),
    );
    let r = tool(&mut s, "camera_update_overlay", json!({}));
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(r["structuredContent"]["cameras"], json!(["k"]));
    let r = tool(&mut s, "camera_capture", json!({"rectified": true}));
    assert_eq!(r["structuredContent"]["kind"], "bed");
    let _ = std::fs::remove_file(&file);
}
