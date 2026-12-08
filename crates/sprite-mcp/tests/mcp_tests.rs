use serde_json::{json, Value};
use sprite_core::codecs::aseprite::{decode_aseprite_with_warnings, encode_aseprite};
use sprite_core::color::Rgba;
use sprite_mcp::protocol::{handle_message, serve_stdio};
use sprite_mcp::store::{LocalStore, StoreConfig};
use sprite_mcp::tools::TOOL_NAMES;
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "sprite-mcp-test-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn call(store: &mut LocalStore, id: i64, method: &str, params: Value) -> Value {
    handle_message(
        store,
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }),
    )
    .expect("request with id must return a response")
}

fn call_tool(store: &mut LocalStore, id: i64, name: &str, arguments: Value) -> Value {
    let resp = call(
        store,
        id,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    );
    assert!(resp.get("error").is_none(), "unexpected JSON-RPC error: {resp}");
    resp["result"].clone()
}

fn extract_sprite_id(tool_result: &Value) -> String {
    assert_ne!(tool_result["isError"], json!(true), "tool failed: {tool_result}");
    let text = tool_result["content"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|c| c.get("text").and_then(Value::as_str))
        .unwrap();
    let start = text.find("spr_").expect("sprite_id in output");
    text[start..start + 26].to_owned()
}

#[test]
fn handshake_and_tools_list() {
    let dir = temp_dir("handshake");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();

    let init = call(
        &mut store,
        1,
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1.0" }
        }),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "sprite-engine");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");

    // Notification returns None
    assert!(handle_message(
        &mut store,
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
    )
    .is_none());

    let listed = call(&mut store, 2, "tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, TOOL_NAMES);
    for t in tools {
        assert!(t["description"].as_str().unwrap().len() > 20);
        assert_eq!(t["inputSchema"]["type"], "object");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn full_workflow_draw_preview_undo_redo_export_and_restart() {
    let dir = temp_dir("workflow");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();

    // 1. Create sprite
    let created = call_tool(
        &mut store,
        1,
        "create_sprite",
        json!({ "width": 16, "height": 16, "name": "hero", "palette": "pico-8" }),
    );
    let sprite_id = extract_sprite_id(&created);
    let ase_path = dir.join("hero.aseprite");
    assert!(ase_path.exists(), "hero.aseprite should be created on disk");

    // 2. Apply ops with inline preview
    let applied = call_tool(
        &mut store,
        2,
        "apply_ops",
        json!({
            "sprite_id": sprite_id,
            "label": "draw face",
            "ops": [
                { "op": "rect", "target": { "layer": "Layer 1", "frame": 0 }, "from": [2, 2], "to": [13, 13], "color": "#ffec27", "filled": true },
                { "op": "add_frame", "copy": true },
                { "op": "add_tag", "name": "idle", "from": 0, "to": 1 }
            ],
            "preview": { "frames": "all", "layout": "strip", "scale": 4, "frame_labels": false }
        }),
    );
    assert_ne!(applied["isError"], json!(true), "apply_ops failed: {applied}");
    let content = applied["content"].as_array().unwrap();
    assert!(content.iter().any(|c| c["type"] == "image" && c["mimeType"] == "image/png"));

    // 3. Read sprite (structure + pixels + history)
    let read = call_tool(
        &mut store,
        3,
        "read_sprite",
        json!({
            "sprite_id": sprite_id,
            "include": ["structure", "palette", "pixels", "history"],
            "pixels": { "target": { "layer": "Layer 1", "frame": 0 } }
        }),
    );
    let read_json: Value = serde_json::from_str(read["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(read_json["summary"]["frames"], 2);
    assert_eq!(read_json["history"]["labels"], json!(["draw face"]));
    assert_eq!(read_json["history"]["can_undo"], true);
    assert_eq!(read_json["history"]["can_redo"], false);

    // 4. Undo & Redo
    let undone = call_tool(&mut store, 4, "undo", json!({ "sprite_id": sprite_id }));
    assert!(undone["content"][0]["text"].as_str().unwrap().contains("Undid \"draw face\""));
    assert!(undone["content"][0]["text"].as_str().unwrap().contains("1 frame"));

    let redone = call_tool(&mut store, 5, "redo", json!({ "sprite_id": sprite_id }));
    assert!(redone["content"][0]["text"].as_str().unwrap().contains("Redid \"draw face\""));
    assert!(redone["content"][0]["text"].as_str().unwrap().contains("2 frames"));

    // 5. Export sheet + gif + aseprite
    let sheet = call_tool(
        &mut store,
        6,
        "export",
        json!({ "sprite_id": sprite_id, "format": "sheet", "sheet": { "layout": "horizontal", "json": "hash" } }),
    );
    assert_ne!(sheet["isError"], json!(true), "export failed: {sheet}");
    let links: Vec<&Value> = sheet["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["type"] == "resource_link")
        .collect();
    assert_eq!(links.len(), 2);
    for link in links {
        let uri = link["uri"].as_str().unwrap();
        let file_path = uri.strip_prefix("file://").unwrap();
        assert!(PathBuf::from(file_path).exists(), "exported file missing: {file_path}");
    }

    // 6. Restart store and confirm persistence
    drop(store);
    let mut store2 = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let list = call_tool(&mut store2, 7, "list_sprites", json!({}));
    let list_json: Value = serde_json::from_str(list["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(list_json["sprites"].as_array().unwrap().len(), 1);
    assert_eq!(list_json["sprites"][0]["sprite_id"], sprite_id);

    // 7. Delete sprite removes owned .aseprite file
    let deleted = call_tool(&mut store2, 8, "delete_sprite", json!({ "sprite_id": sprite_id }));
    assert_ne!(deleted["isError"], json!(true));
    assert!(!ase_path.exists(), "owned .aseprite file should be deleted");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn import_existing_aseprite_in_place_and_detect_external_edit() {
    let dir = temp_dir("inplace");
    let ext_dir = temp_dir("inplace-user");
    let user_file = ext_dir.join("external.aseprite");

    // Create a valid external .aseprite file
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let tmp = call_tool(
        &mut store,
        1,
        "create_sprite",
        json!({ "width": 8, "height": 8, "name": "seed" }),
    );
    let seed_id = extract_sprite_id(&tmp);
    fs::copy(dir.join("seed.aseprite"), &user_file).unwrap();
    call_tool(&mut store, 2, "delete_sprite", json!({ "sprite_id": seed_id }));

    // Import the external file by path (edited in-place)
    let imported = call_tool(
        &mut store,
        3,
        "import_file",
        json!({ "path": user_file.to_str().unwrap() }),
    );
    let id = extract_sprite_id(&imported);

    // Externally modify user_file on disk (draw a red pixel and write back)
    let raw = fs::read(&user_file).unwrap();
    let (mut doc, _) = decode_aseprite_with_warnings("external", &raw).unwrap();
    let layer_id = doc.layers()[0].id;
    doc.ensure_editable_cel_buffer(layer_id, 0)
        .unwrap()
        .set_pixel(0, 0, Rgba::new(255, 0, 0, 255));
    let modified = encode_aseprite(&doc).unwrap();
    fs::write(&user_file, &modified).unwrap();

    // Next read detects external edit and records it as an undoable step
    let read = call_tool(
        &mut store,
        4,
        "read_sprite",
        json!({
            "sprite_id": id,
            "include": ["pixels", "history"],
            "pixels": { "target": { "layer": "Layer 1", "frame": 0 } }
        }),
    );
    let read_json: Value = serde_json::from_str(read["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(read_json["history"]["labels"], json!(["external edit"]));
    assert_eq!(read_json["pixels"]["legend"]["a"], "#ff0000ff");

    // Delete sprite must NOT delete the user's external .aseprite file
    let del = call_tool(&mut store, 5, "delete_sprite", json!({ "sprite_id": id }));
    assert_ne!(del["isError"], json!(true));
    assert!(user_file.exists(), "user's external .aseprite file must not be deleted");

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&ext_dir);
}

#[test]
fn stdio_framing_and_error_reporting() {
    let dir = temp_dir("stdio");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();

    let input = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string(),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "undo", "arguments": { "sprite_id": "spr_does_not_exist_123456" } } }).to_string(),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "bogus_tool", "arguments": {} } }).to_string(),
    ]
    .join("\n")
        + "\n";

    let mut out = Vec::new();
    serve_stdio(&mut store, Cursor::new(input.as_bytes()), &mut out).unwrap();

    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // Notification produced no response, so 3 responses total
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[0]["result"], json!({}));

    assert_eq!(lines[1]["id"], 2);
    assert_eq!(lines[1]["result"]["isError"], true);
    let err_json: Value = serde_json::from_str(lines[1]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(err_json["code"], "sprite_not_found");

    assert_eq!(lines[2]["id"], 3);
    assert_eq!(lines[2]["error"]["code"], -32602);

    let _ = fs::remove_dir_all(&dir);
}
