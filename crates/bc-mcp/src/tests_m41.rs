//! M4.1 — biblioteka materiałów i testy przez MCP (REQ-15-048…050, 085, 090, ADR 0016).

use super::*;
use bc_commands::prefs::PrefStore;
use serde_json::json;

fn server(name: &str) -> Server {
    let d = std::env::temp_dir().join(format!("bc-mcp-m41-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let mut s = Server::new(Session::default(), Config::default());
    s.bench.prefs = Some(PrefStore::new(d));
    s.handle(json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "clientInfo": {"name": "t", "version": "1"}}}));
    s
}

fn rpc(s: &mut Server, method: &str, params: Value) -> Value {
    let r = s
        .handle(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
        .unwrap();
    assert!(r.get("error").is_none(), "{method}: {r}");
    r["result"].clone()
}

fn call(s: &mut Server, name: &str, args: Value) -> Value {
    let r = rpc(s, "tools/call", json!({"name": name, "arguments": args}));
    assert_eq!(r["isError"], false, "{name}: {}", r["content"][0]["text"]);
    r["structuredContent"].clone()
}

fn entry(s: &mut Server) -> Value {
    call(
        s,
        "execute",
        json!({"id": "material.save", "params": {"entry": {
            "material": "Sklejka", "thickness": 3, "operation": "Cięcie",
            "settings": {"mode": "line", "speed": 12, "power_max": 60, "power_min": 30}}}}),
    )["result"]["entry"]["id"]
        .clone()
}

#[test]
fn req_15_048_req_15_049_search_and_apply_tools() {
    let mut s = server("apply");
    let id = entry(&mut s);
    let v = call(
        &mut s,
        "material_library_search",
        json!({"query": "sklejka 3mm"}),
    );
    assert_eq!(v["entries"][0]["id"], id);
    let v = call(&mut s, "material_library_search", json!({"query": "akryl"}));
    assert_eq!(v["entries"], json!([]));
    call(
        &mut s,
        "apply_material",
        json!({"layer": 2, "entry_id": id}),
    );
    let l = s.bench.active().doc.layer(2).unwrap();
    assert_eq!((l.speed, l.power_max), (12.0, 60.0));
    let tools = rpc(&mut s, "tools/list", json!({}));
    let ro = |n: &str| {
        tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == n)
            .unwrap_or_else(|| panic!("{n}"))["annotations"]["readOnlyHint"]
            .clone()
    };
    assert_eq!(ro("material_library_search"), true);
    assert_eq!(ro("apply_material"), false);
    assert_eq!(ro("create_material_test"), false);
}

#[test]
fn req_15_050_create_material_test_only_prepares_project() {
    let mut s = server("test");
    let v = call(
        &mut s,
        "create_material_test",
        json!({"kind": "grid", "x": {"param": "power_max", "from": 10, "to": 30, "steps": 3},
            "y": {"param": "speed", "from": 50, "to": 100, "steps": 2}}),
    );
    assert_eq!(v["cells"].as_array().unwrap().len(), 6);
    assert_eq!(s.bench.active().doc.objects.len(), 1);
    // wypalenie to osobne polecenie i nadal wymaga zgody użytkownika
    let r = rpc(
        &mut s,
        "tools/call",
        json!({"name": "execute", "arguments": {"id": "job.start", "params": {"selection_only": true}}}),
    );
    assert_eq!(r["isError"], true, "{r}");
    assert!(r.to_string().contains("confirmation_required"), "{r}");
}

#[test]
fn req_15_085_materials_resource() {
    let mut s = server("resource");
    let id = entry(&mut s);
    let l = rpc(&mut s, "resources/list", json!({}));
    assert!(l.to_string().contains("burncraft://materials"));
    let r = rpc(
        &mut s,
        "resources/read",
        json!({"uri": "burncraft://materials"}),
    );
    let v: Value = serde_json::from_str(r["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(v["tree"][0]["thicknesses"][0]["operations"][0]["id"], id);
    assert_eq!(v["entries"][0]["material"], "Sklejka");
}

#[test]
fn req_15_090_run_material_test_prompt() {
    let mut s = server("prompt");
    let l = rpc(&mut s, "prompts/list", json!({}));
    assert!(l.to_string().contains("run_material_test"));
    entry(&mut s);
    let r = rpc(
        &mut s,
        "prompts/get",
        json!({"name": "run_material_test", "arguments": {"material": "Sklejka", "thickness": "3", "operation": "Grawer"}}),
    );
    let t = r["messages"][0]["content"]["text"].as_str().unwrap();
    for k in [
        "Sklejka",
        "Grawer",
        "create_material_test",
        "render_preview",
        "material.from_layer",
        "job.start",
        "potwierdz",
        // istniejący wpis dla tego materiału
        "Cięcie",
    ] {
        assert!(t.contains(k), "brak {k}: {t}");
    }
}
