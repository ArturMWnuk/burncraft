//! Narzędzie MCP M4.4: `add_text`.

use serde_json::{json, Value};

use crate::{Config, Server};

fn call(s: &mut Server, args: Value) -> Value {
    s.handle(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "add_text", "arguments": args}}))
        .unwrap()["result"]
        .clone()
}

#[test]
fn req_15_033_add_text_tool() {
    let mut s = crate::tests_m2::server_with(Config::default());
    let r = call(
        &mut s,
        json!({"text": "Zażółć", "x": 20, "y": 30, "font": "Hershey Sans", "size": 8}),
    );
    assert_eq!(r["isError"], false, "{r}");
    let doc = &s.bench.active().doc;
    assert_eq!(doc.objects[0].kind.type_name(), "text");
    let b = doc.bbox().unwrap().unwrap();
    assert!(b.x0 >= 19.0 && b.y1 > 37.0, "{b:?}");
    // nieznany font to czytelny błąd z podpowiedzią, gdzie szukać nazw
    let r = call(
        &mut s,
        json!({"text": "A", "x": 0, "y": 0, "font": "Nie Ma"}),
    );
    assert_eq!(r["isError"], true);
    assert!(r.to_string().contains("font.list"), "{r}");
    assert_eq!(s.bench.active().doc.objects.len(), 1);
}
