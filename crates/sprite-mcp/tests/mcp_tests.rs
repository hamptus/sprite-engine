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
    assert_eq!(read_json["pixels"]["legend"]["a"], "#ff0000");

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

fn text_of(tool_result: &Value) -> String {
    assert_ne!(tool_result["isError"], json!(true), "tool failed: {tool_result}");
    tool_result["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn png_size(tool_result: &Value) -> (u32, u32) {
    use base64::Engine;
    let data = tool_result["content"][0]["data"].as_str().expect("image content first");
    let png = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
    let be = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
    (be(16), be(20))
}

#[test]
fn apply_ops_description_lists_every_op_with_its_form() {
    let dir = temp_dir("signatures");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let listed = call(&mut store, 1, "tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().unwrap();
    let description = |name: &str| {
        tools.iter().find(|t| t["name"] == name).unwrap()["description"].as_str().unwrap().to_owned()
    };
    let apply = description("apply_ops");

    // Every op in the engine schema is in a family, so none falls into "other".
    let schema = serde_json::to_value(sprite_engine::schema::engine_schema()).unwrap();
    let variants = schema["definitions"]["Op"]["oneOf"].as_array().unwrap();
    assert!(variants.len() >= 59);
    for variant in variants {
        let name = variant["properties"]["op"]["enum"][0].as_str().unwrap();
        assert!(apply.contains(&format!("{name}(")), "apply_ops does not describe {name}");
    }
    assert!(!apply.contains("- other:"), "an op is missing from OP_FAMILIES");

    // Signatures show the JSON a field takes, and shared fields are explained once.
    assert!(apply.contains(r#"direction?: "forward"|"reverse"|"ping_pong"|"ping_pong_reverse""#), "{apply}");
    assert!(apply.contains("Shared fields: "), "{apply}");
    assert!(apply.contains(r#""square"|"circle""#), "{apply}");
    assert!(apply.contains("text("));
    assert!(apply.contains("snap_to_palette("));

    assert!(description("import_file").contains("from_sprite_id"));
    assert!(description("render_preview").contains("\"clean\""));
    assert!(description("read_sprite").contains("\"lint\""));
    let init = call(&mut store, 2, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }));
    assert!(init["result"]["instructions"].as_str().unwrap().contains("This is a drawing tool, not a style"));
    // Some clients never show the instructions, so the method must also ride in the tool descriptions.
    assert!(description("apply_ops").contains("This is a drawing tool, not a style"));
    assert!(description("apply_ops").contains("By hand:"));
    assert!(description("create_sprite").contains("finish"));
    let ops_desc = description("apply_ops");
    let ex = ops_desc.lines().find(|l| l.starts_with("Example of the quick way, a 24x24 mushroom")).expect("apply_ops example");
    let mut example: Value = serde_json::from_str(&ex[ex.find('{').unwrap()..]).expect("example is JSON");
    let sprite = extract_sprite_id(&call_tool(&mut store, 3, "create_sprite", json!({ "width": 24, "height": 24 })));
    example["sprite_id"] = json!(sprite);
    let r = call_tool(&mut store, 4, "apply_ops", example);
    assert_ne!(r["isError"], json!(true), "the apply_ops example must apply: {r}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn results_carry_the_palette_and_feedback_a_model_needs() {
    let dir = temp_dir("feedback");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();

    let created = call_tool(
        &mut store,
        1,
        "create_sprite",
        json!({ "width": 16, "height": 16, "name": "gem", "palette": ["#101020", "#30a0f0", "#f0f0f0"], "palette_lock": true }),
    );
    let sprite_id = extract_sprite_id(&created);
    let created_text = text_of(&created);
    assert!(created_text.contains("Palette (locked: drawing snaps to these): 0 #101020, 1 #30a0f0, 2 #f0f0f0"), "{created_text}");

    // An off-palette color is snapped, and the result says what changed and where.
    let drawn = text_of(&call_tool(
        &mut store,
        2,
        "apply_ops",
        json!({ "sprite_id": sprite_id, "ops": [{ "op": "text", "target": { "layer": "Layer 1" }, "x": 1, "y": 1, "text": "Hi", "color": "#f01010" }] }),
    ));
    assert!(drawn.contains("Changed: Layer 1 frame 0: "), "{drawn}");
    assert!(drawn.contains(" px in [1, 1, "), "{drawn}");
    assert!(drawn.contains("palette lock recolored"), "{drawn}");
    assert!(!drawn.lines().any(|l| l.starts_with("Palette")), "{drawn}");

    // A palette change repeats the palette.
    let recolored = text_of(&call_tool(
        &mut store,
        3,
        "apply_ops",
        json!({ "sprite_id": sprite_id, "ops": [{ "op": "set_palette_color", "index": 1, "color": "#00ff00" }] }),
    ));
    assert!(recolored.lines().any(|l| l.starts_with("Palette (locked") && l.contains("1 #00ff00")), "{recolored}");

    // A bad field says what JSON it takes.
    let bad = call_tool(
        &mut store,
        4,
        "apply_ops",
        json!({ "sprite_id": sprite_id, "ops": [{ "op": "line", "target": { "layer": "Layer 1" }, "from": [0, 0], "to": [3, 3], "color": "#000000", "brush": 3 }] }),
    );
    assert_eq!(bad["isError"], json!(true));
    let err: Value = serde_json::from_str(bad["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(err["message"].as_str().unwrap().contains(r#""square" | "circle""#), "{err}");
    assert_eq!(err["op_index"], json!(0));

    // A clean preview is sized for looking at and has no rulers; an inspect preview has them.
    let clean = call_tool(&mut store, 5, "render_preview", json!({ "sprite_id": sprite_id, "style": "clean" }));
    assert_eq!(png_size(&clean), (256, 256));
    assert!(!text_of(&clean).contains("rulers"));
    let inspect = call_tool(&mut store, 6, "render_preview", json!({ "sprite_id": sprite_id }));
    assert!(text_of(&inspect).contains("The rulers on the top and left label sprite x and y."));

    let read = text_of(&call_tool(&mut store, 7, "read_sprite", json!({ "sprite_id": sprite_id, "include": ["lint"] })));
    let lint: Value = serde_json::from_str(&read).unwrap();
    assert!(lint["lint"].is_object(), "{read}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn import_adds_a_file_or_another_sprite_as_a_layer() {
    let dir = temp_dir("paste");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();

    let prop = extract_sprite_id(&call_tool(&mut store, 1, "create_sprite", json!({ "width": 4, "height": 4, "name": "coin" })));
    call_tool(
        &mut store,
        2,
        "apply_ops",
        json!({ "sprite_id": prop, "ops": [{ "op": "rect", "target": { "layer": "Layer 1" }, "from": [0, 0], "to": [3, 3], "color": "#ffcc00", "filled": true }] }),
    );
    let scene = extract_sprite_id(&call_tool(&mut store, 3, "create_sprite", json!({ "width": 16, "height": 16, "name": "scene" })));

    // Another sprite, by id.
    let pasted = text_of(&call_tool(
        &mut store,
        4,
        "import_file",
        json!({ "from_sprite_id": prop, "sprite_id": scene, "as_layer": { "name": "coin", "x": 6, "y": 5 } }),
    ));
    assert!(pasted.contains(&format!("Added layer \"coin\" (id 2) to sprite {scene} (one undo step).")), "{pasted}");
    assert!(pasted.contains("coin frame 0: 16 px in [6, 5, 4, 4]"), "{pasted}");

    // A file on disk: the coin's own .aseprite file.
    let from_file = text_of(&call_tool(
        &mut store,
        5,
        "import_file",
        json!({ "path": dir.join("coin.aseprite").to_str().unwrap(), "sprite_id": scene, "as_layer": { "name": "coin 2", "x": 0, "y": 0 } }),
    ));
    assert!(from_file.contains("Added layer \"coin 2\""), "{from_file}");
    assert!(from_file.contains("layers: Layer 1 (id 1), coin (id 2), coin 2 (id 3)"), "{from_file}");

    // Each paste is one undo step, and the file on disk follows. Undo shows the palette again.
    let undone = text_of(&call_tool(&mut store, 6, "undo", json!({ "sprite_id": scene })));
    assert!(!undone.contains("coin 2"), "{undone}");
    assert!(undone.lines().any(|l| l.starts_with("Palette: 0 #")), "{undone}");

    // An import can return a preview of the result.
    let previewed = call_tool(
        &mut store,
        7,
        "import_file",
        json!({ "from_sprite_id": prop, "sprite_id": scene, "as_layer": { "name": "coin 3", "x": 10, "y": 10 }, "preview": { "style": "clean" } }),
    );
    assert_eq!(png_size(&previewed), (256, 256));
    assert!(text_of(&previewed).contains("Preview: frame 0 as a 256x256 PNG"));
    call_tool(&mut store, 8, "undo", json!({ "sprite_id": scene }));
    let bytes = fs::read(dir.join("scene.aseprite")).unwrap();
    let (doc, _) = decode_aseprite_with_warnings("scene", &bytes).unwrap();
    assert_eq!(doc.layers().len(), 2);

    // Misuse is explained.
    for (args, needle) in [
        (json!({ "from_sprite_id": prop }), "give the sprite that receives it as sprite_id"),
        (json!({ "from_sprite_id": scene, "sprite_id": scene }), "same sprite"),
        (json!({ "path": "x.png", "as_layer": {} }), "as_layer places the source"),
        (json!({ "sprite_id": scene }), "exactly one source"),
    ] {
        let result = call_tool(&mut store, 9, "import_file", args);
        assert_eq!(result["isError"], json!(true));
        assert!(result["content"][0]["text"].as_str().unwrap().contains(needle), "{result}");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn two_servers_on_one_folder_keep_each_others_sprites() {
    let dir = temp_dir("shared");
    let mut a = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let mut b = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let one = extract_sprite_id(&call_tool(&mut a, 1, "create_sprite", json!({ "width": 8, "height": 8, "name": "one" })));
    let two = extract_sprite_id(&call_tool(&mut b, 2, "create_sprite", json!({ "width": 8, "height": 8, "name": "two" })));
    // A later write by the first server does not drop the second server's sprite.
    call_tool(&mut a, 3, "apply_ops", json!({ "sprite_id": one, "ops": [{ "op": "add_frame" }] }));

    // Each server sees and can edit the other's sprite.
    let listed = text_of(&call_tool(&mut a, 4, "list_sprites", json!({})));
    assert!(listed.contains(&one) && listed.contains(&two), "{listed}");
    let edited = call_tool(&mut a, 5, "apply_ops", json!({ "sprite_id": two, "ops": [{ "op": "add_frame" }] }));
    assert_ne!(edited["isError"], json!(true), "{edited}");

    // A sprite deleted by one server is gone for the other, which had it loaded, and stays gone.
    let deleted = call_tool(&mut b, 6, "delete_sprite", json!({ "sprite_id": one }));
    assert_ne!(deleted["isError"], json!(true), "{deleted}");
    let gone = call_tool(&mut a, 7, "apply_ops", json!({ "sprite_id": one, "ops": [{ "op": "add_frame" }] }));
    assert_eq!(gone["isError"], json!(true), "{gone}");
    assert!(!dir.join("one.aseprite").exists());
    call_tool(&mut a, 8, "apply_ops", json!({ "sprite_id": two, "ops": [{ "op": "add_frame" }] }));
    let mut c = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let listed = text_of(&call_tool(&mut c, 9, "list_sprites", json!({})));
    assert!(listed.contains(&two) && !listed.contains(&one), "{listed}");

    // One server's save does not put back the other's older listing data. "two" has 3 frames;
    // the first server cuts it to 1 while the fresh server only knows it from the index.
    // It has also read the sprite, which only moves its last-used time.
    call_tool(&mut c, 20, "read_sprite", json!({ "sprite_id": two }));
    call_tool(&mut a, 10, "apply_ops", json!({ "sprite_id": two, "ops": [{ "op": "delete_frame", "frames": [1, 2] }] }));
    call_tool(&mut c, 21, "render_preview", json!({ "sprite_id": two }));
    call_tool(&mut c, 11, "create_sprite", json!({ "width": 8, "height": 8, "name": "three" }));
    let index = fs::read_to_string(dir.join(".sprite-engine/index.json")).unwrap();
    let index: Value = serde_json::from_str(&index).unwrap();
    let entry = index["sprites"].as_array().unwrap().iter().find(|e| e["sprite_id"] == json!(two)).unwrap();
    assert_eq!(entry["frames"], json!(1), "{entry}");
    assert!(!dir.join(".sprite-engine/index.lock").exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_deleted_file_is_written_again_and_a_failed_write_changes_nothing() {
    let dir = temp_dir("recover");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let id = extract_sprite_id(&call_tool(&mut store, 1, "create_sprite", json!({ "width": 8, "height": 8, "name": "hero" })));
    let draw = json!({ "sprite_id": id, "ops": [{ "op": "rect", "target": { "layer": "Layer 1" }, "from": [0, 0], "to": [3, 3], "color": "#ff0000", "filled": true }] });
    call_tool(&mut store, 2, "apply_ops", draw.clone());
    let file = dir.join("hero.aseprite");

    // The file is deleted: the next call puts it back from the saved state.
    fs::remove_file(&file).unwrap();
    let read = call_tool(&mut store, 3, "read_sprite", json!({ "sprite_id": id }));
    assert_ne!(read["isError"], json!(true), "{read}");
    assert!(file.exists());
    // The same holds after a restart.
    fs::remove_file(&file).unwrap();
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let read = call_tool(&mut store, 4, "read_sprite", json!({ "sprite_id": id }));
    assert_ne!(read["isError"], json!(true), "{read}");
    let (doc, _) = decode_aseprite_with_warnings("hero", &fs::read(&file).unwrap()).unwrap();
    let layer = doc.layers()[0].id;
    assert_eq!(doc.cel_image_buffer(layer, 0).unwrap().unwrap().get_pixel(0, 0), Rgba::new(255, 0, 0, 255));

    // The file cannot be written (a folder stands in its place): the edit is not kept.
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    fs::write(file.join("keep"), b"x").unwrap();
    let failed = call_tool(&mut store, 5, "apply_ops", json!({ "sprite_id": id, "ops": [{ "op": "add_frame" }] }));
    assert_eq!(failed["isError"], json!(true), "{failed}");
    fs::remove_dir_all(&file).unwrap();
    let summary = text_of(&call_tool(&mut store, 6, "apply_ops", json!({ "sprite_id": id, "ops": [{ "op": "add_frame" }] })));
    assert!(summary.contains("2 frames") || summary.contains("frames: 2"), "{summary}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn opening_the_same_file_twice_gives_the_same_sprite() {
    let dir = temp_dir("twice");
    let user = temp_dir("twice-user");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let seed = extract_sprite_id(&call_tool(&mut store, 1, "create_sprite", json!({ "width": 8, "height": 8, "name": "seed" })));
    let file = user.join("art.aseprite");
    fs::copy(dir.join("seed.aseprite"), &file).unwrap();
    call_tool(&mut store, 2, "delete_sprite", json!({ "sprite_id": seed }));
    let first = call_tool(&mut store, 3, "import_file", json!({ "path": file.to_str().unwrap() }));
    let second = call_tool(&mut store, 4, "import_file", json!({ "path": file.to_str().unwrap() }));
    assert_eq!(extract_sprite_id(&first), extract_sprite_id(&second));
    assert!(text_of(&second).contains("already open"), "{second}");
    // Another spelling of the same path is still the same file.
    let other = user.join(".").join("art.aseprite");
    let third = call_tool(&mut store, 5, "import_file", json!({ "path": other.to_str().unwrap() }));
    assert_eq!(extract_sprite_id(&first), extract_sprite_id(&third));

    // An export that replaces a different file of the same name says so.
    let id = extract_sprite_id(&first);
    call_tool(&mut store, 6, "export", json!({ "sprite_id": id, "format": "png", "scale": 2 }));
    let sheet = text_of(&call_tool(&mut store, 7, "export", json!({ "sprite_id": id, "format": "sheet" })));
    assert!(sheet.contains("replaced the earlier file"), "{sheet}");
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&user);
}

#[test]
fn an_unreadable_index_is_set_aside() {
    let dir = temp_dir("badindex");
    fs::create_dir_all(dir.join(".sprite-engine")).unwrap();
    fs::write(dir.join(".sprite-engine/index.json"), b"{ not json").unwrap();
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let created = call_tool(&mut store, 1, "create_sprite", json!({ "width": 8, "height": 8, "name": "fresh" }));
    assert_ne!(created["isError"], json!(true), "{created}");
    let kept = fs::read_dir(dir.join(".sprite-engine")).unwrap().filter_map(Result::ok).any(|e| e.file_name().to_string_lossy().contains("unreadable"));
    assert!(kept);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn common_slips_in_arguments_are_taken_as_meant() {
    let dir = temp_dir("slips");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let id = extract_sprite_id(&call_tool(&mut store, 1, "create_sprite", json!({ "width": 8, "height": 8, "name": "slip" })));
    let drawn = call_tool(&mut store, 2, "apply_ops", json!({ "sprite_id": id, "preview": "true", "ops": [{ "op": "add_frame" }, { "op": "text", "target": { "layer": "Layer 1" }, "x": 0, "y": 0, "text": "true", "color": "#ffffff" }] }));
    assert_ne!(drawn["isError"], json!(true), "{drawn}");
    assert!(png_size(&drawn).0 > 0);
    let exported = call_tool(&mut store, 3, "export", json!({ "sprite_id": id, "format": "png", "frames": "\"all\"" }));
    assert_ne!(exported["isError"], json!(true), "{exported}");
    let _ = fs::remove_dir_all(&dir);
}
