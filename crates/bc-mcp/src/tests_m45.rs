//! Narzędzie `add_barcode` i prompt `batch_serial_numbers` (M4.5).

use serde_json::{json, Value};

use crate::{Config, Server};

fn rpc(s: &mut Server, method: &str, params: Value) -> Value {
    s.handle(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
        .unwrap()
}

fn tool(s: &mut Server, name: &str, args: Value) -> Value {
    rpc(s, "tools/call", json!({"name": name, "arguments": args}))["result"].clone()
}

#[test]
fn req_15_034_add_barcode_tool() {
    let mut s = crate::tests_m2::server_with(Config::default());
    let r = tool(
        &mut s,
        "add_barcode",
        json!({"symbology": "ean13", "data": "590123412345", "x": 10, "y": 10}),
    );
    assert_eq!(r["isError"], false, "{r}");
    assert!(r.to_string().contains("5901234123457"), "{r}");
    let r = tool(&mut s, "query_objects", json!({"type": "code"}));
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(s.bench.active().doc.objects[0].kind.type_name(), "code");
    // zła treść: czytelny błąd, projekt bez zmian
    let r = tool(
        &mut s,
        "add_barcode",
        json!({"symbology": "ean13", "data": "abc"}),
    );
    assert_eq!(r["isError"], true);
    assert_eq!(s.bench.active().doc.objects.len(), 1);
}

#[test]
fn req_15_091_batch_serial_numbers_prompt() {
    let mut s = crate::tests_m2::server_with(Config::default());
    let l = rpc(&mut s, "prompts/list", json!({}));
    assert!(l.to_string().contains("batch_serial_numbers"));
    let r = rpc(
        &mut s,
        "prompts/get",
        json!({"name": "batch_serial_numbers", "arguments": {"count": "50", "start": "100"}}),
    );
    let text = r["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    for part in [
        "50 sztuk",
        "100",
        "data.field_set",
        "add_barcode",
        "SN-{nr}",
        "data.merge",
        "job.start",
        "potwierdzi",
        "rekord 1,",
    ] {
        assert!(text.contains(part), "brak {part}");
    }
    let r = rpc(
        &mut s,
        "prompts/get",
        json!({"name": "batch_serial_numbers", "arguments": {}}),
    );
    assert!(r["error"].is_object());
}
