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
    assert!(description("apply_ops").contains("pixels_grid"));
    // Neither the example nor the create text steers toward one look.
    assert!(!description("create_sprite").contains("finish"));
    let ops_desc = description("apply_ops");
    let ex = ops_desc.lines().find(|l| l.starts_with("Example request")).expect("apply_ops example");
    assert!(!ex.contains("finish") && !ex.contains("shade") && !ex.contains("outline"), "{ex}");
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
    assert!(undone.lines().any(|l| l.starts_with("Palette: none set")), "{undone}");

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


#[test]
fn shared_legend_ops_path_adaptive_outline_and_both_previews() {
    let dir = temp_dir("ergonomics");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let id = extract_sprite_id(&call_tool(&mut store, 1, "create_sprite", json!({ "width": 16, "height": 16, "name": "erg" })));

    // Shared legend inherited by pixels_grid + per-op override + preview: "both" + adaptive outline
    let applied = call_tool(
        &mut store,
        2,
        "apply_ops",
        json!({
            "sprite_id": id,
            "legend": { "a": "#4d5388", "b": "#e5c166" },
            "preview": "both",
            "ops": [
                { "op": "pixels_grid", "target": { "layer": "Layer 1" }, "x": 4, "y": 4, "rows": ["aa", "ab"] },
                { "op": "pixels_grid", "target": { "layer": "Layer 1" }, "x": 7, "y": 4, "rows": ["c"], "legend": { "c": "#ff0000" } },
                { "op": "outline", "target": { "layer": "Layer 1" }, "style": "color" }
            ]
        }),
    );
    assert_ne!(applied["isError"], json!(true), "{applied}");
    let img_count = applied["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["type"] == "image")
        .count();
    assert_eq!(img_count, 2, "preview: \"both\" should return inspect and clean images");
    let applied_text = text_of(&applied);
    assert!(applied_text.contains("Lint:"), "expected compact Lint line: {applied_text}");

    // Side-by-side reference_path preview (never touches the sprite)
    let ref_png = dir.join("ref.png");
    let ref_canvas = {
        let mut c = sprite_core::canvas::CanvasBuffer::new(16, 16).unwrap();
        c.set_pixel(4, 4, Rgba::new(255, 0, 0, 255));
        sprite_core::codecs::png_atlas::encode_png_compact(&c).unwrap()
    };
    fs::write(&ref_png, ref_canvas).unwrap();
    let sbs = call_tool(
        &mut store,
        8,
        "render_preview",
        json!({ "sprite_id": id, "scale": 2, "style": "clean", "reference_path": ref_png.to_str().unwrap() }),
    );
    assert_ne!(sbs["isError"], json!(true), "{sbs}");
    assert!(text_of(&sbs).contains("side-by-side with reference"), "{sbs}");
    let (sbs_w, _sbs_h) = png_size(&sbs);
    assert!(sbs_w > 32, "side-by-side PNG should be wider than solo 32px preview, got {sbs_w}");

    // ops_path with {legend, ops}
    let ops_file = dir.join("batch.json");
    fs::write(
        &ops_file,
        serde_json::to_string(&json!({
            "legend": { "x": "#72e6f5" },
            "ops": [
                { "op": "pixels_grid", "target": { "layer": "Layer 1" }, "x": 2, "y": 2, "rows": ["xx"] }
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let from_file = call_tool(
        &mut store,
        3,
        "apply_ops",
        json!({ "sprite_id": id, "ops_path": ops_file.to_str().unwrap() }),
    );
    assert_ne!(from_file["isError"], json!(true), "{from_file}");

    // Mutually exclusive ops and ops_path rejected
    let both = call_tool(
        &mut store,
        4,
        "apply_ops",
        json!({ "sprite_id": id, "ops": [], "ops_path": ops_file.to_str().unwrap() }),
    );
    assert_eq!(both["isError"], json!(true));

    // Multiple missing legend chars reported together
    let bad_grid = call_tool(
        &mut store,
        5,
        "apply_ops",
        json!({
            "sprite_id": id,
            "legend": { "a": "#4d5388" },
            "ops": [
                { "op": "pixels_grid", "target": { "layer": "Layer 1" }, "x": 0, "y": 0, "rows": ["aq", "ayz"] }
            ]
        }),
    );
    assert_eq!(bad_grid["isError"], json!(true));
    let msg = bad_grid["content"][0]["text"].as_str().unwrap();
    assert!(msg.contains("'q'") && msg.contains("'y'") && msg.contains("'z'"), "{msg}");
    assert!(msg.contains("uneven row widths"), "{msg}");

    // Solid outline requires color
    let bad_outline = call_tool(
        &mut store,
        6,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops": [{ "op": "outline", "target": { "layer": "Layer 1" }, "style": "solid" }]
        }),
    );
    assert_eq!(bad_outline["isError"], json!(true));

    // Ribbon + shade with explicit ramps + outline across all visible unlocked layers
    let v2 = call_tool(
        &mut store,
        7,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops": [
                { "op": "add_layer", "name": "ribbon_layer" },
                { "op": "ribbon", "target": { "layer": "ribbon_layer" }, "nodes": [[2, 12, 2.0], [12, 12, 0.5]], "color": "#4d5388" },
                { "op": "shade", "target": { "layer": "ribbon_layer" }, "ramps": [["#27284a", "#383d6a", "#4d5388", "#6c70a8"]] },
                { "op": "outline", "style": "color" }
            ]
        }),
    );
    assert_ne!(v2["isError"], json!(true), "{v2}");

    let _ = fs::remove_dir_all(&dir);
}


#[test]
fn jsonc_ops_path_replace_cel_create_with_ops_and_compact_tools() {
    let dir = temp_dir("jsonc_create");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();

    // 1. tools/list stays compact enough to avoid CLI truncation.
    let listed = call(&mut store, 1, "tools/list", json!({}));
    let compact = serde_json::to_string(&listed["result"]).unwrap();
    let pretty = serde_json::to_string_pretty(&listed["result"]).unwrap();
    assert!(
        compact.len() < 20_500 && pretty.len() < 26_500,
        "tools/list should stay compact (got compact={}B, pretty={}B)",
        compact.len(),
        pretty.len()
    );

    // 2. Reference PNG for inline triptych preview on create_sprite.
    let ref_png = dir.join("ref.png");
    let ref_canvas = {
        let mut c = sprite_core::canvas::CanvasBuffer::new(16, 16).unwrap();
        c.set_pixel(3, 3, Rgba::new(0, 255, 0, 255));
        sprite_core::codecs::png_atlas::encode_png_compact(&c).unwrap()
    };
    fs::write(&ref_png, ref_canvas).unwrap();

    // 3. create_sprite with inline ops, legend, center_x, uneven-row warning, and triptych preview
    let created = call_tool(
        &mut store,
        2,
        "create_sprite",
        json!({
            "width": 16,
            "height": 16,
            "name": "oneshot",
            "legend": { "K": "#201d2e", "B": "#4b5685" },
            "ops": [
                { "op": "pixels_grid", "target": { "layer": "Layer 1" }, "center_x": 8, "y": 2, "rows": ["KBB", "BK"] }
            ],
            "preview": { "both": true, "reference_path": ref_png.to_str().unwrap() }
        }),
    );
    assert_ne!(created["isError"], json!(true), "{created}");
    let id = extract_sprite_id(&created);
    let images: Vec<&Value> = created["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["type"] == "image")
        .collect();
    assert_eq!(images.len(), 1, "expected 1 aligned triptych image");
    let text = text_of(&created);
    assert!(text.contains("Triptych [inspect | clean | reference (16x16)]"), "expected Triptych line: {text}");
    assert!(text.contains("Layer bounds (frame 0):"), "expected Layer bounds: {text}");
    assert!(text.contains("cx=8.0"), "expected centered cx=8.0 (rows width 3 => x=7..9): {text}");
    assert!(text.contains("uneven row widths"), "expected uneven row width note: {text}");
    assert!(text.contains("Lint:"), "expected Lint summary: {text}");
    let img_bytes = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        images[0]["data"].as_str().unwrap(),
    )
    .unwrap();
    let img_buf = sprite_core::codecs::png_atlas::decode_png_canvas(&img_bytes).unwrap();
    assert!(img_buf.width() > 2 * img_buf.height(), "triptych width {} should exceed 2*height {}", img_buf.width(), img_buf.height());

    // export strips matching trailing extension so "hero.png" does not become "hero.png.png"
    let exp = call_tool(
        &mut store,
        7,
        "export",
        json!({ "sprite_id": id, "format": "png", "filename": "hero.png", "scale": 2 }),
    );
    assert_ne!(exp["isError"], json!(true), "{exp}");
    let exp_text = text_of(&exp);
    assert!(exp_text.contains("hero.png") && !exp_text.contains("hero.png.png"), "{exp_text}");

    // inspect_reference returns neutral dimensions, bbox/aspect, normalized ratios, ramps, and swatches
    let ref_info = call_tool(
        &mut store,
        8,
        "inspect_reference",
        json!({ "path": ref_png.to_str().unwrap(), "sample_points": [[3, 3]], "grid_overlay": true }),
    );
    assert_ne!(ref_info["isError"], json!(true), "{ref_info}");
    let ref_text = text_of(&ref_info);
    assert!(
        ref_text.contains("16x16")
            && ref_text.contains("#00ff00")
            && ref_text.contains("content bbox")
            && ref_text.contains("nx=")
            && ref_text.contains("Color ramps (dark->light):")
            && ref_text.contains("Samples: (3,3)="),
        "{ref_text}"
    );
    let ref_imgs = ref_info["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["type"] == "image")
        .count();
    assert_eq!(ref_imgs, 1, "grid_overlay: true should return 1 PNG");

    // inspect_reference detects ~4x pixel stride on a 4x-upscaled synthetic pixel-art PNG
    let up4_png = dir.join("up4.png");
    let up4_buf = {
        let mut c = sprite_core::canvas::CanvasBuffer::new(48, 48).unwrap();
        let bg = Rgba::new(235, 235, 240, 255);
        for y in 0..48 {
            for x in 0..48 {
                c.set_pixel(x, y, bg);
            }
        }
        let colors = [
            Rgba::new(40, 50, 90, 255),
            Rgba::new(90, 120, 180, 255),
            Rgba::new(210, 160, 70, 255),
            Rgba::new(50, 160, 175, 255),
        ];
        for gy in 2..10 {
            for gx in 2..10 {
                let col = colors[((gx + gy * 3) as usize) % colors.len()];
                for dy in 0..4 {
                    for dx in 0..4 {
                        c.set_pixel(gx * 4 + dx, gy * 4 + dy, col);
                    }
                }
            }
        }
        sprite_core::codecs::png_atlas::encode_png_compact(&c).unwrap()
    };
    fs::write(&up4_png, up4_buf).unwrap();
    let stride_info = call_tool(
        &mut store,
        9,
        "inspect_reference",
        json!({ "path": up4_png.to_str().unwrap(), "sample_points": [[10, 10]] }),
    );
    assert_ne!(stride_info["isError"], json!(true), "{stride_info}");
    let st_text = text_of(&stride_info);
    assert!(st_text.contains("Estimated pixel grid: ~4."), "expected ~4x stride: {st_text}");
    assert!(st_text.contains("@("), "expected normalized @(nx,ny) centroids on color ramps: {st_text}");

    // sample_points accepts > 32 points (up to 128)
    let many_pts: Vec<[i32; 2]> = (0..40).map(|i| [i % 16, i / 16]).collect();
    let many_info = call_tool(
        &mut store,
        90,
        "inspect_reference",
        json!({ "path": up4_png.to_str().unwrap(), "sample_points": many_pts }),
    );
    assert_ne!(many_info["isError"], json!(true), "{many_info}");

    // Pinholes appear in the 1-line Lint summary with exact coordinates
    let pinhole_res = call_tool(
        &mut store,
        91,
        "create_sprite",
        json!({
            "width": 8,
            "height": 8,
            "name": "pinhole_check",
            "preview": true,
            "ops": [{
                "op": "pixels_grid",
                "target": { "layer": "Layer 1" },
                "x": 1,
                "y": 1,
                "rows": ["www", "w.w", "www"],
                "legend": { "w": "#ffffff" }
            }]
        }),
    );
    assert_ne!(pinhole_res["isError"], json!(true), "{pinhole_res}");
    let ph_text = text_of(&pinhole_res);
    assert!(ph_text.contains("1 pinhole [(2,2)]"), "expected pinhole in Lint summary: {ph_text}");

    // apply_ops supports optional atomic export post-step; invalid export fails without mutating sprite
    let before_hist = call_tool(&mut store, 910, "read_sprite", json!({ "sprite_id": id, "include": ["history"] }));
    let bad_exp = call_tool(
        &mut store,
        92,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops": [{ "op": "pixels", "target": { "layer": "Layer 1" }, "points": [[0, 0]], "color": "#ff0000" }],
            "export": { "format": "not_a_format" }
        }),
    );
    assert_eq!(bad_exp["isError"], json!(true), "expected invalid export error: {bad_exp}");
    let after_hist = call_tool(&mut store, 920, "read_sprite", json!({ "sprite_id": id, "include": ["history"] }));
    assert_eq!(text_of(&before_hist), text_of(&after_hist), "invalid export must not mutate sprite history");
    let combo_exp = call_tool(
        &mut store,
        93,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops": [{ "op": "pixels", "target": { "layer": "Layer 1" }, "points": [[0, 0]], "color": "#ff0000" }],
            "export": { "format": "png", "filename": "combo_out.png", "scale": 2 }
        }),
    );
    assert_ne!(combo_exp["isError"], json!(true), "{combo_exp}");
    let combo_text = text_of(&combo_exp);
    assert!(combo_text.contains("combo_out.png"), "expected combo export summary: {combo_text}");
    let rlink = combo_exp["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "resource_link" && c["name"] == "combo_out.png")
        .unwrap_or_else(|| panic!("expected resource_link for combo_out.png: {combo_exp}"));
    let uri = rlink["uri"].as_str().unwrap().strip_prefix("file://").unwrap();
    assert!(std::path::Path::new(uri).exists(), "exported file missing at {uri}");

    // create_sprite and apply_ops support inline ops_jsonc (comments + trailing commas + hex preserved)
    let before_jsonc = store.list_sprites().len();
    let bad_jsonc = call_tool(
        &mut store,
        10,
        "create_sprite",
        json!({
            "width": 8,
            "height": 8,
            "name": "bad_jsonc",
            "ops_jsonc": r##"{"ops": [{"op": "pixels_grid", "target": {"layer": "Layer 1"}, "y": 0, "rows": ["X"], "legend": {}}]}"##
        }),
    );
    assert_eq!(bad_jsonc["isError"], json!(true));
    assert_eq!(store.list_sprites().len(), before_jsonc, "failed create_sprite with ops_jsonc must roll back");

    let ok_jsonc = call_tool(
        &mut store,
        11,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops_jsonc": r##"{
                // inline comment
                "legend": { "C": "#72e6f5", # trailing comment
                },
                "ops": [
                    { "op": "pixels_grid", "target": { "layer": "Layer 1" }, "center_x": 8, "y": 0, "rows": ["CC",], },
                ],
            }"##
        }),
    );
    assert_ne!(ok_jsonc["isError"], json!(true), "{ok_jsonc}");

    // ops and ops_jsonc are mutually exclusive
    let both_err = call_tool(
        &mut store,
        12,
        "apply_ops",
        json!({ "sprite_id": id, "ops": [], "ops_jsonc": "[]" }),
    );
    assert_eq!(both_err["isError"], json!(true));

    // Full-request JSONC envelope for create_sprite (ops_path only) + rollback on op error
    let env_create_bad = dir.join("create_env_bad.jsonc");
    fs::write(
        &env_create_bad,
        r##"{
            // Full create request inside JSONC
            "width": 12,
            "height": 12,
            "name": "env_bad",
            "ops": [{ "op": "pixels_grid", "target": { "layer": "Layer 1" }, "x": 0, "y": 0, "rows": ["?"], "legend": {} }],
        }"##,
    ).unwrap();
    let before_env = store.list_sprites().len();
    let env_bad_res = call_tool(&mut store, 94, "create_sprite", json!({ "ops_path": env_create_bad.to_str().unwrap() }));
    assert_eq!(env_bad_res["isError"], json!(true), "{env_bad_res}");
    assert_eq!(store.list_sprites().len(), before_env, "failed envelope create_sprite must roll back");

    let env_create_ok = dir.join("create_env_ok.jsonc");
    fs::write(
        &env_create_ok,
        r##"{
            "width": 12,
            "height": 12,
            "name": "env_ok",
            "legend": { "G": "#d4a84e" },
            "ops": [{ "op": "pixels_grid", "target": { "layer": "Layer 1" }, "x": 2, "y": 2, "rows": ["GG",], }],
            "preview": true,
        }"##,
    ).unwrap();
    let env_ok_res = call_tool(&mut store, 95, "create_sprite", json!({ "ops_path": env_create_ok.to_str().unwrap() }));
    assert_ne!(env_ok_res["isError"], json!(true), "{env_ok_res}");
    let env_id = extract_sprite_id(&env_ok_res);

    // Full-request JSONC envelope for apply_ops (ops_path only) including sprite_id, label, legend, preview, export
    let env_apply_ok = dir.join("apply_env_ok.jsonc");
    fs::write(
        &env_apply_ok,
        format!(
            r##"{{
                "sprite_id": "{env_id}",
                "label": "env_polish",
                "legend": {{ "C": "#55d8f0" }},
                "ops": [{{ "op": "pixels_grid", "target": {{ "layer": "Layer 1" }}, "x": 4, "y": 4, "rows": ["CC"] }}],
                "preview": true,
                "export": {{ "format": "png", "filename": "env_export.png", "scale": 2 }},
            }}"##
        ),
    ).unwrap();
    let env_apply_res = call_tool(&mut store, 96, "apply_ops", json!({ "ops_path": env_apply_ok.to_str().unwrap() }));
    assert_ne!(env_apply_res["isError"], json!(true), "{env_apply_res}");
    assert!(text_of(&env_apply_res).contains("env_export.png"), "{env_apply_res}");

    // Unknown field inside apply_ops JSONC envelope is rejected
    let env_apply_unknown = dir.join("apply_env_unknown.jsonc");
    fs::write(
        &env_apply_unknown,
        format!(r#"{{"sprite_id": "{env_id}", "bogus_key": 1, "ops": []}}"#),
    ).unwrap();
    let env_unknown_res = call_tool(&mut store, 97, "apply_ops", json!({ "ops_path": env_apply_unknown.to_str().unwrap() }));
    assert_eq!(env_unknown_res["isError"], json!(true), "{env_unknown_res}");

    // Hue-balanced inspect_reference preserves small-area accent hues (yellow + cyan) inside dominant blue
    let accent_png = dir.join("accent_ref.png");
    let accent_buf = {
        let mut c = sprite_core::canvas::CanvasBuffer::new(32, 32).unwrap();
        for y in 0..32 {
            for x in 0..32 {
                c.set_pixel(x, y, Rgba::new(255, 255, 255, 255));
            }
        }
        // Large blue mass (20x20 = 400 px) with many shades
        for y in 4..24 {
            for x in 4..24 {
                let shade = ((x - 4) / 2) as u8 * 8;
                c.set_pixel(x, y, Rgba::new(40 + shade / 2, 50 + shade / 2, 120 + shade, 255));
            }
        }
        // Small 3x3 gold accent (9 px) and 3x3 bright cyan accent (9 px)
        for y in 6..9 {
            for x in 6..9 {
                c.set_pixel(x, y, Rgba::new(235, 195, 70, 255));
            }
            for x in 18..21 {
                c.set_pixel(x, y, Rgba::new(80, 225, 245, 255));
            }
        }
        sprite_core::codecs::png_atlas::encode_png_compact(&c).unwrap()
    };
    fs::write(&accent_png, accent_buf).unwrap();
    let accent_info = call_tool(&mut store, 98, "inspect_reference", json!({ "path": accent_png.to_str().unwrap() }));
    assert_ne!(accent_info["isError"], json!(true), "{accent_info}");
    let ac_text = text_of(&accent_info);
    assert!(ac_text.contains("yellow/gold:"), "expected yellow/gold accent ramp preserved: {ac_text}");
    assert!(ac_text.contains("cyan/teal:"), "expected cyan/teal accent ramp preserved: {ac_text}");

    // 4. create_sprite rolls back if initial ops fails.
    let before_count = store.list_sprites().len();
    let failed = call_tool(
        &mut store,
        3,
        "create_sprite",
        json!({
            "width": 8,
            "height": 8,
            "name": "should_rollback",
            "ops": [{ "op": "pixels_grid", "target": { "layer": "Layer 1" }, "x": 0, "y": 0, "rows": ["Z"], "legend": {} }]
        }),
    );
    assert_eq!(failed["isError"], json!(true), "{failed}");
    assert_eq!(store.list_sprites().len(), before_count, "failed create_sprite with ops must roll back");

    // 5. ops_path JSONC (//, #, /* */, trailing commas, hex inside strings preserved) + replace_cel
    let jsonc_path = dir.join("draw.jsonc");
    fs::write(
        &jsonc_path,
        r##"{
            // Line comment with trailing comma below
            "legend": {
                "K": "#201d2e", # hex color inside string must survive
                "G": "#c29648",
            },
            /* Block comment
               across multiple lines */
            "ops": [
                {
                    "op": "pixels_grid",
                    "target": { "layer": "Layer 1" },
                    "mode": "replace_cel",
                    "x": 10,
                    "y": 10,
                    "rows": [
                        "KG", // inline comment
                        "GK",
                    ],
                },
            ],
        }"##,
    )
    .unwrap();
    let jsonc_res = call_tool(
        &mut store,
        4,
        "apply_ops",
        json!({ "sprite_id": id, "ops_path": jsonc_path.to_str().unwrap() }),
    );
    assert_ne!(jsonc_res["isError"], json!(true), "{jsonc_res}");
    assert!(
        !text_of(&jsonc_res).contains("existing pixels were drawn over"),
        "replace_cel must not emit overwrite warning: {}",
        text_of(&jsonc_res)
    );
    // Unquoted JS/JSON5 object keys in ops_jsonc are accepted cleanly.
    let unquoted_res = call_tool(
        &mut store,
        44,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops_jsonc": r##"{ ops: [ { op: "pixels", target: { layer: "Layer 1" }, points: [[0, 0]], color: "#ffffff" }, ], }"##
        }),
    );
    assert_ne!(unquoted_res["isError"], json!(true), "{unquoted_res}");

    // read_sprite pixels with composite: true omits target.layer cleanly
    let comp_read = call_tool(
        &mut store,
        45,
        "read_sprite",
        json!({ "sprite_id": id, "include": ["pixels"], "pixels": { "composite": true } }),
    );
    assert_ne!(comp_read["isError"], json!(true), "{comp_read}");

    // Lint annotates isolated pixels with @layer owner
    let iso_res = call_tool(
        &mut store,
        46,
        "create_sprite",
        json!({
            "width": 8,
            "height": 8,
            "name": "iso_layer_check",
            "preview": true,
            "ops": [{ "op": "pixels", "target": { "layer": "Layer 1" }, "points": [[4, 4]], "color": "#ffffff" }]
        }),
    );
    assert_ne!(iso_res["isError"], json!(true), "{iso_res}");
    assert!(
        text_of(&iso_res).contains("(4,4)@Layer 1"),
        "expected @Layer 1 owner in Lint summary: {}",
        text_of(&iso_res)
    );

    // Highest-chroma accent survives inside a muted same-hue square
    let chroma_png = dir.join("chroma_ref.png");
    let chroma_buf = {
        let mut c = sprite_core::canvas::CanvasBuffer::new(32, 32).unwrap();
        for y in 0..32 {
            for x in 0..32 {
                c.set_pixel(x, y, Rgba::new(255, 255, 255, 255));
            }
        }
        // Muted warm brown square (16x16 = 256 px) sharing red/orange hue group
        for y in 8..24 {
            for x in 8..24 {
                let d = ((x - 8) / 4) as u8 * 10;
                c.set_pixel(x, y, Rgba::new(110 + d, 75 + d / 2, 55 + d / 2, 255));
            }
        }
        // Small 3x3 vivid crimson accent (9 px)
        for y in 10..13 {
            for x in 18..21 {
                c.set_pixel(x, y, Rgba::new(230, 38, 48, 255));
            }
        }
        sprite_core::codecs::png_atlas::encode_png_compact(&c).unwrap()
    };
    fs::write(&chroma_png, chroma_buf).unwrap();
    let ch_res = call_tool(&mut store, 47, "inspect_reference", json!({ "path": chroma_png.to_str().unwrap() }));
    assert_ne!(ch_res["isError"], json!(true), "{ch_res}");
    let ch_txt = text_of(&ch_res);
    assert!(ch_txt.contains("red/crimson:") && ch_txt.contains("#e62630"), "expected vivid crimson accent preserved in red/crimson ramp: {ch_txt}");

    // Double-quoted legend keys normalize cleanly, flip_x mirrors rows horizontally, and legend persists per sprite
    let persist_res = call_tool(
        &mut store,
        48,
        "create_sprite",
        json!({
            "width": 8,
            "height": 8,
            "name": "legend_flip_check",
            "legend": { "\".\"": "transparent", "\"0\"": "#ff0000" },
            "ops": [{
                "op": "pixels_grid",
                "target": { "layer": "Layer 1" },
                "x": 1,
                "y": 1,
                "flip_x": true,
                "rows": ["0.."]
            }]
        }),
    );
    assert_ne!(persist_res["isError"], json!(true), "{persist_res}");
    let pid = extract_sprite_id(&persist_res);
    let p_read = call_tool(
        &mut store,
        49,
        "read_sprite",
        json!({
            "sprite_id": pid,
            "include": ["pixels"],
            "pixels": { "composite": true, "region": { "x": 1, "y": 1, "w": 3, "h": 1 } }
        }),
    );
    let p_json: Value = serde_json::from_str(&text_of(&p_read)).unwrap();
    assert_eq!(p_json["pixels"]["rows"], json!(["..a"]), "flip_x should mirror row horizontally: {p_json}");

    let follow_res = call_tool(
        &mut store,
        50,
        "apply_ops",
        json!({
            "sprite_id": pid,
            "ops": [{
                "op": "pixels_grid",
                "target": { "layer": "Layer 1" },
                "x": 1,
                "y": 2,
                "rows": ["0"]
            }]
        }),
    );
    assert_ne!(follow_res["isError"], json!(true), "follow-up apply_ops should reuse cached sprite legend: {follow_res}");
    // Verify old pixels at (2, 2) were cleared by replace_cel and new pixels exist at (10, 10) with exact hex color.
    let read_old = call_tool(
        &mut store,
        5,
        "read_sprite",
        json!({
            "sprite_id": id,
            "include": ["pixels"],
            "pixels": { "target": { "layer": "Layer 1", "frame": 0 }, "region": { "x": 2, "y": 2, "w": 2, "h": 2 } }
        }),
    );
    let old_json: Value = serde_json::from_str(&text_of(&read_old)).unwrap();
    assert_eq!(old_json["pixels"]["rows"], json!(["..", ".."]), "replace_cel must clear old cel pixels");
    let read_new = call_tool(
        &mut store,
        6,
        "read_sprite",
        json!({
            "sprite_id": id,
            "include": ["pixels"],
            "pixels": { "target": { "layer": "Layer 1", "frame": 0 }, "region": { "x": 10, "y": 10, "w": 2, "h": 2 } }
        }),
    );
    let new_json: Value = serde_json::from_str(&text_of(&read_new)).unwrap();
    let legend_vals: Vec<&str> = new_json["pixels"]["legend"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(Value::as_str)
        .collect();
    assert!(legend_vals.contains(&"#201d2e"), "hex color must be preserved in JSONC: {new_json}");
    assert!(legend_vals.contains(&"#c29648"), "hex color must be preserved in JSONC: {new_json}");

    let _ = fs::remove_dir_all(&dir);
}


#[test]
fn nice_to_haves_outline_skip_existing_targets_move_region_and_read_bounds() {
    let dir = temp_dir("nice_to_haves");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();

    // Create 16x16 sprite with 3 layers: a (filled 2x2 at 4..5,4..5), b (2x2 at 10..11,10..11), c (1px at 14,2)
    let created = call_tool(
        &mut store,
        1,
        "create_sprite",
        json!({
            "width": 16,
            "height": 16,
            "name": "nth",
            "ops": [
                { "op": "rename_layer", "layer": "Layer 1", "name": "a" },
                { "op": "add_layer", "name": "b" },
                { "op": "add_layer", "name": "c" },
                { "op": "rect", "target": { "layer": "a" }, "from": [4, 4], "to": [5, 5], "color": "#4488cc", "filled": true },
                { "op": "rect", "target": { "layer": "b" }, "from": [10, 10], "to": [11, 11], "color": "#cc8844", "filled": true },
                { "op": "pixels", "target": { "layer": "c" }, "points": [[14, 2]], "color": "#44cc88" }
            ]
        }),
    );
    assert_ne!(created["isError"], json!(true), "{created}");
    let id = extract_sprite_id(&created);

    // 1. outline rejects target + targets together and empty targets
    let both_err = call_tool(
        &mut store,
        2,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops": [{
                "op": "outline",
                "target": { "layer": "a" },
                "targets": [{ "layer": "b" }],
                "color": "#111122"
            }]
        }),
    );
    assert_eq!(both_err["isError"], json!(true), "{both_err}");
    let empty_err = call_tool(
        &mut store,
        3,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops": [{ "op": "outline", "targets": [], "color": "#111122" }]
        }),
    );
    assert_eq!(empty_err["isError"], json!(true), "{empty_err}");

    // 2. outline targets: [a, b] with skip_existing: true outlines a & b (leaving c untouched)
    let out1 = call_tool(
        &mut store,
        4,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops": [{
                "op": "outline",
                "targets": [{ "layer": "a" }, { "layer": "b" }],
                "style": "solid",
                "color": "#111122",
                "skip_existing": true
            }]
        }),
    );
    assert_ne!(out1["isError"], json!(true), "{out1}");
    // Re-running with skip_existing: true must NOT thicken a's outline beyond 3..6, 3..6
    let out2 = call_tool(
        &mut store,
        5,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops": [{
                "op": "outline",
                "target": { "layer": "a" },
                "style": "solid",
                "color": "#111122",
                "skip_existing": true
            }]
        }),
    );
    assert_ne!(out2["isError"], json!(true), "{out2}");

    // Verify read_sprite returns exact layer_bounds (a: 3,3,4,4; b: 9,9,4,4; c untouched: 14,2,1,1)
    let read1 = call_tool(&mut store, 6, "read_sprite", json!({ "sprite_id": id }));
    let r1: Value = serde_json::from_str(&text_of(&read1)).unwrap();
    let lb = r1["layer_bounds"].as_array().expect("expected layer_bounds in read_sprite structure");
    let find_bb = |name: &str| lb.iter().find(|e| e["layer"] == name).unwrap();
    assert_eq!(find_bb("a"), &json!({ "layer": "a", "x": 3, "y": 3, "w": 4, "h": 4 }));
    assert_eq!(find_bb("b"), &json!({ "layer": "b", "x": 9, "y": 9, "w": 4, "h": 4 }));
    assert_eq!(find_bb("c"), &json!({ "layer": "c", "x": 14, "y": 2, "w": 1, "h": 1 }));
    assert_eq!(find_bb("composite"), &json!({ "layer": "composite", "x": 3, "y": 2, "w": 12, "h": 11 }));

    // Adding a new fill pixel next to existing outline still gets outlined when skip_existing: true
    let add_and_out = call_tool(
        &mut store,
        7,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops": [
                { "op": "pixels", "target": { "layer": "a" }, "points": [[4, 2]], "color": "#4488cc" },
                { "op": "outline", "target": { "layer": "a" }, "style": "solid", "color": "#111122", "skip_existing": true }
            ]
        }),
    );
    assert_ne!(add_and_out["isError"], json!(true), "{add_and_out}");
    let read2 = call_tool(&mut store, 8, "read_sprite", json!({ "sprite_id": id }));
    let r2: Value = serde_json::from_str(&text_of(&read2)).unwrap();
    let a2 = r2["layer_bounds"].as_array().unwrap().iter().find(|e| e["layer"] == "a").unwrap();
    assert_eq!(a2, &json!({ "layer": "a", "x": 3, "y": 1, "w": 4, "h": 6 }));

    // 3. move with region shifts only pixels inside region and leaves active selection unchanged
    let mv = call_tool(
        &mut store,
        9,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops": [
                { "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 16, "h": 16 } } },
                { "op": "move", "target": { "layer": "c" }, "dx": -2, "dy": 1, "region": { "x": 13, "y": 1, "w": 3, "h": 3 } },
                // Moving a region that misses layer c leaves c untouched
                { "op": "move", "target": { "layer": "c" }, "dx": -5, "dy": 0, "region": { "x": 0, "y": 0, "w": 4, "h": 4 } }
            ]
        }),
    );
    assert_ne!(mv["isError"], json!(true), "{mv}");
    let read3 = call_tool(&mut store, 10, "read_sprite", json!({ "sprite_id": id }));
    let r3: Value = serde_json::from_str(&text_of(&read3)).unwrap();
    let c3 = r3["layer_bounds"].as_array().unwrap().iter().find(|e| e["layer"] == "c").unwrap();
    assert_eq!(c3, &json!({ "layer": "c", "x": 12, "y": 3, "w": 1, "h": 1 }));
    // Active selection stayed intact (still covers whole 16x16 canvas)
    assert!(r3["summary"]["selection"].is_object(), "expected selection intact: {}", r3["summary"]);
    assert_eq!(r3["summary"]["selection"], json!({ "x": 0, "y": 0, "width": 16, "height": 16, "pixels": 256 }));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn aci_v2_features_work_end_to_end() {
    let dir = temp_dir("aci_v2");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();

    // 1. JPEG reference sheet + cell slicing + target_size silhouette bands in inspect_reference
    let mut img = image::RgbImage::from_pixel(128, 64, image::Rgb([240, 240, 240]));
    // Cell (col=1, row=0) is x=64..128, y=0..64: draw a crimson-and-gold character shape inside it
    for y in 8..56 {
        let half_w = if y < 24 { 10 } else { 18 };
        for x in (96 - half_w)..(96 + half_w) {
            let col = if y < 24 { image::Rgb([235, 190, 50]) } else { image::Rgb([210, 42, 48]) };
            img.put_pixel(x, y, col);
        }
    }
    let jpg_path = dir.join("sheet.jpg");
    img.save_with_format(&jpg_path, image::ImageFormat::Jpeg).unwrap();

    let insp = call_tool(
        &mut store,
        1,
        "inspect_reference",
        json!({
            "path": jpg_path.to_str().unwrap(),
            "cell": { "cols": 2, "rows": 1, "col": 1, "row": 0 },
            "target_size": [64, 64],
            "grid_overlay": true
        }),
    );
    assert_ne!(insp["isError"], json!(true), "{insp}");
    let insp_txt = text_of(&insp);
    assert!(insp_txt.contains("Reference: 64x64"), "cell slice should yield 64x64: {insp_txt}");
    assert!(insp_txt.contains("Target 64x64 fit:"), "missing target fit: {insp_txt}");
    assert!(insp_txt.contains("Silhouette bands (64x64):"), "missing silhouette bands: {insp_txt}");

    // 2. describe tool (families/recipes, single op, family, query, unknown op suggestion)
    let d_all = call_tool(&mut store, 2, "describe", json!({}));
    assert_ne!(d_all["isError"], json!(true), "{d_all}");
    assert!(text_of(&d_all).contains("Built-in workflow recipes:"));

    let d_op = call_tool(&mut store, 3, "describe", json!({ "op": "pixels_grid" }));
    assert_ne!(d_op["isError"], json!(true), "{d_op}");
    assert!(text_of(&d_op).contains("Op: pixels_grid("));

    let d_q = call_tool(&mut store, 4, "describe", json!({ "query": "dither" }));
    assert_ne!(d_q["isError"], json!(true), "{d_q}");
    assert!(text_of(&d_q).contains("gradient("));

    // 3. Self-healing parse errors include exact op signature or "Did you mean"
    let created = call_tool(&mut store, 5, "create_sprite", json!({ "width": 16, "height": 16, "name": "aci_test" }));
    assert_ne!(created["isError"], json!(true), "{created}");
    let id = extract_sprite_id(&created);

    let bad_field = call_tool(
        &mut store,
        6,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops": [{ "op": "line", "target": { "layer": "Layer 1" }, "x0": 0, "y0": 0, "x1": 5, "y1": 5, "color": "#ff0000" }]
        }),
    );
    assert_eq!(bad_field["isError"], json!(true));
    let bad_field_txt = bad_field["content"][0]["text"].as_str().unwrap();
    assert!(bad_field_txt.contains("Signature: line("), "expected op signature in error: {bad_field_txt}");

    let bad_op = call_tool(
        &mut store,
        7,
        "apply_ops",
        json!({
            "sprite_id": id,
            "ops": [{ "op": "set_pixels", "target": { "layer": "Layer 1" }, "points": [[1, 1]], "color": "#ff0000" }]
        }),
    );
    assert_eq!(bad_op["isError"], json!(true));
    let bad_op_txt = bad_op["content"][0]["text"].as_str().unwrap();
    assert!(bad_op_txt.contains("Did you mean:"), "expected did-you-mean suggestion: {bad_op_txt}");

    // 4. dry_run simulates ops + triptych with JPEG reference_cell without mutating sprite or history
    let dr = call_tool(
        &mut store,
        8,
        "apply_ops",
        json!({
            "sprite_id": id,
            "dry_run": true,
            "label": "test rect",
            "ops": [{ "op": "rect", "target": { "layer": "Layer 1" }, "from": [2, 2], "to": [6, 6], "color": "#ff0000", "filled": true }],
            "preview": { "both": true, "reference_path": jpg_path.to_str().unwrap(), "reference_cell": { "cols": 2, "rows": 1, "col": 1, "row": 0 } }
        }),
    );
    assert_ne!(dr["isError"], json!(true), "{dr}");
    let dr_txt = text_of(&dr);
    assert!(dr_txt.contains("[DRY RUN — nothing saved]"), "{dr_txt}");
    assert!(dr_txt.contains("25 px"), "{dr_txt}");
    // Sprite must still be completely empty after dry_run!
    let check_empty = call_tool(&mut store, 9, "read_sprite", json!({ "sprite_id": id }));
    let ce_json: Value = serde_json::from_str(&text_of(&check_empty)).unwrap();
    assert_eq!(ce_json["layer_bounds"], json!([]), "dry_run must not mutate sprite: {ce_json}");

    // 5. Real apply_ops + multi-step undo/redo with History depth reporting
    let b1 = call_tool(
        &mut store,
        10,
        "apply_ops",
        json!({
            "sprite_id": id,
            "label": "step1",
            "ops": [{ "op": "pixels", "target": { "layer": "Layer 1" }, "points": [[1, 1]], "color": "#ff0000" }]
        }),
    );
    assert!(text_of(&b1).contains("History: undo=1, redo=0"), "{}", text_of(&b1));
    let b2 = call_tool(
        &mut store,
        11,
        "apply_ops",
        json!({
            "sprite_id": id,
            "label": "step2",
            "ops": [{ "op": "pixels", "target": { "layer": "Layer 1" }, "points": [[2, 2]], "color": "#00ff00" }]
        }),
    );
    assert!(text_of(&b2).contains("History: undo=2, redo=0"), "{}", text_of(&b2));

    let u2 = call_tool(&mut store, 12, "undo", json!({ "sprite_id": id, "steps": 2 }));
    assert_ne!(u2["isError"], json!(true), "{u2}");
    let u2_txt = text_of(&u2);
    assert!(u2_txt.contains("Undid 2 steps") && u2_txt.contains("History: undo=0, redo=2"), "{u2_txt}");

    let r2 = call_tool(&mut store, 13, "redo", json!({ "sprite_id": id, "steps": 2 }));
    assert_ne!(r2["isError"], json!(true), "{r2}");
    let r2_txt = text_of(&r2);
    assert!(r2_txt.contains("Redid 2 steps") && r2_txt.contains("History: undo=2, redo=0"), "{r2_txt}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn describe_finds_ops_tools_and_recipes_by_plain_words() {
    let dir = temp_dir("describe_search");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let mut search = |q: &str| text_of(&call_tool(&mut store, 1, "describe", json!({ "query": q })));
    for (query, first) in [
        ("circle", "[drawing] ellipse("),
        ("how do I draw a circle", "[drawing] ellipse("),
        ("mirror", "[transforms] flip("),
        ("rectangle", "[drawing] rect("),
        ("hitbox", "[whole sprite] add_slice("),
        ("walk cycle legs", "[recipe] Multi-frame animation"),
        ("undo", "[tool] undo"),
        ("export gif", "[tool] export"),
    ] {
        let found = search(query);
        assert!(found.starts_with(first), "{query}: {found}");
        assert!(found.lines().count() <= 10, "{query}: {found}");
    }
    let partly = search("circle zzyzx");
    assert!(partly.starts_with("[drawing] ellipse(") && partly.contains("No match for: zzyzx."), "{partly}");
    assert!(search("zzyzx").starts_with("Nothing matched"));

    // Looking up a tool, or an op by another name, leads to the right one.
    assert!(text_of(&call_tool(&mut store, 2, "describe", json!({ "op": "export" }))).starts_with("[tool] export"));
    let circle = call_tool(&mut store, 3, "describe", json!({ "op": "circle" }));
    assert!(circle["content"][0]["text"].as_str().unwrap().contains("Closest ops: ellipse"), "{circle}");
    let bad = call_tool(&mut store, 4, "create_sprite", json!({ "width": 8, "height": 8, "ops": [{ "op": "circle" }] }));
    let err: Value = serde_json::from_str(bad["content"][0]["text"].as_str().unwrap()).unwrap();
    let message = err["message"].as_str().unwrap();
    assert!(message.contains("Did you mean \"ellipse\"?") && message.contains("Did you mean:\n  - ellipse("), "{message}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_sprite_has_no_palette_until_one_is_chosen() {
    let dir = temp_dir("no_palette");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let created = call_tool(&mut store, 1, "create_sprite", json!({ "width": 16, "height": 16 }));
    let id = extract_sprite_id(&created);
    let text = text_of(&created);
    assert!(text.contains("no palette set") && text.contains("Palette: none set") && !text.contains("#be4a2f"), "{text}");

    // Any color goes, and shading adds nothing to a palette nobody chose.
    let drawn = text_of(&call_tool(&mut store, 2, "apply_ops", json!({ "sprite_id": id, "preview": true, "ops": [
        { "op": "rect", "layer": "Layer 1", "x": 3, "y": 3, "w": 9, "h": 9, "color": "#123456", "filled": true }, { "op": "finish" }] })));
    assert!(!drawn.contains("off-palette") && !drawn.contains("not in the palette"), "{drawn}");
    assert!(drawn.contains("no palette set"), "{drawn}");

    // It stays that way when another server opens the file.
    drop(store);
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let again = text_of(&call_tool(&mut store, 3, "apply_ops", json!({ "sprite_id": id, "ops": [{ "op": "pixels", "layer": 1, "points": [[0, 0]], "color": "#fedcba" }] })));
    assert!(again.contains("no palette set") && !again.contains("not in the palette"), "{again}");

    // A chosen palette is kept to as before.
    let chosen = text_of(&call_tool(&mut store, 4, "create_sprite", json!({ "width": 8, "height": 8, "palette": "pico-8", "ops": [{ "op": "pixels", "layer": 1, "points": [[0, 0]], "color": "#123456" }] })));
    assert!(chosen.contains("not in the palette (#123456)"), "{chosen}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_oversized_preview_is_reduced_and_says_so() {
    let dir = temp_dir("reduced_preview");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let id = extract_sprite_id(&call_tool(&mut store, 1, "create_sprite", json!({ "width": 200, "height": 100 })));
    let r = call_tool(&mut store, 2, "render_preview", json!({ "sprite_id": id, "scale": 16, "style": "clean" }));
    assert_ne!(r["isError"], json!(true), "{r}");
    assert_eq!(png_size(&r), (2000, 1000));
    assert!(text_of(&r).contains("Scale 16 is over the limit"), "{r}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_blank_sprite_can_be_labelled_previewed_and_exported() {
    let dir = temp_dir("blank_extras");
    let mut store = LocalStore::open(StoreConfig::new(dir.clone(), None)).unwrap();
    let images = |r: &Value| r["content"].as_array().unwrap().iter().filter(|c| c["type"] == "image").count();

    let labelled = call_tool(&mut store, 1, "create_sprite", json!({ "width": 8, "height": 8, "label": "blank canvas" }));
    assert!(text_of(&labelled).contains("Created sprite") && text_of(&labelled).contains("no step to name"), "{labelled}");

    let both = call_tool(&mut store, 2, "create_sprite", json!({ "width": 8, "height": 8, "ops": [], "preview": "both", "legend": { "a": "#ff0000" },
        "export": { "format": "sheet", "filename": "blank.png", "sheet": { "json": false, "extrude": 0 } } }));
    assert_eq!(images(&both), 2, "{both}");
    assert!(dir.join("exports/blank.png").exists() && !dir.join("exports/blank.png.png").exists());

    // The legend is remembered for later batches.
    let id = extract_sprite_id(&both);
    let grid = call_tool(&mut store, 3, "apply_ops", json!({ "sprite_id": id, "ops": [{ "op": "pixels_grid", "layer": 1, "x": 0, "y": 0, "rows": ["a"] }] }));
    assert!(text_of(&grid).contains("1 px"), "{grid}");

    // A request that cannot be met leaves no sprite behind.
    let before = text_of(&call_tool(&mut store, 4, "list_sprites", json!({})));
    let bad = call_tool(&mut store, 5, "create_sprite", json!({ "width": 8, "height": 8, "preview": { "frames": 7 } }));
    assert_eq!(bad["isError"], json!(true), "{bad}");
    assert_eq!(before.matches("sprite_id").count(), text_of(&call_tool(&mut store, 6, "list_sprites", json!({}))).matches("sprite_id").count());
    let _ = fs::remove_dir_all(&dir);
}
