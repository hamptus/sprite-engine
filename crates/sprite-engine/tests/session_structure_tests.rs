use serde_json::json;
use sprite_core::{
    canvas::CanvasBuffer,
    color::Rgba,
    document::{CelData, ColorMode, Document, RawChunk},
};
use sprite_engine::{
    error::ErrorCode,
    ops::Op,
    read::ReadRequest,
    export::ExportOptions,
    render::PreviewOptions,
    session::{CreateSpec, CreatedRef, ImportSpec, Session, UndoRecord},
};
use std::path::Path;

fn ops(value: serde_json::Value) -> Vec<Op> {
    serde_json::from_value(value).expect("ops parse")
}

fn spec(width: u32, height: u32) -> CreateSpec {
    serde_json::from_value(json!({ "width": width, "height": height })).unwrap()
}

fn session(width: u32, height: u32) -> Session {
    Session::create(&spec(width, height)).unwrap()
}

/// Deterministic noise so compressed pixel data stays near its raw size.
fn noise_buffer(width: u32, height: u32, seed: u64) -> CanvasBuffer {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    for byte in pixels.iter_mut() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = (state >> 24) as u8;
    }
    CanvasBuffer::from_rgba_vec(width, height, pixels).unwrap()
}

#[test]
fn create_validates_and_summarizes() {
    let s = Session::create(
        &serde_json::from_value(json!({
            "width": 32, "height": 24, "color_mode": "rgba", "palette": "pico-8", "name": "hero"
        }))
        .unwrap(),
    )
    .unwrap();
    let sum = s.summary();
    assert_eq!((sum.width, sum.height, sum.frames), (32, 24, 1));
    assert_eq!(sum.palette_size, 16);
    assert_eq!(sum.layers.len(), 1);
    assert_eq!(sum.layers[0].name, "Layer 1");
    assert_eq!(sum.cel_bytes, 0);
    let as_json = serde_json::to_value(&sum).unwrap();
    assert_eq!(as_json["color_mode"], "rgba");
    assert_eq!(as_json["layers"][0]["kind"], "image");
    assert_eq!(as_json["layers"][0]["blend_mode"], "normal");

    for bad in [json!({ "width": 0, "height": 8 }), json!({ "width": 1025, "height": 8 })] {
        let err = Session::create(&serde_json::from_value(bad).unwrap()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "{err:?}");
    }
    let err = Session::create(
        &serde_json::from_value(json!({ "width": 8, "height": 8, "palette": "nope" })).unwrap(),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
    assert!(err.message.contains("pico-8"), "{}", err.message);

    let bg = Session::create(
        &serde_json::from_value(json!({ "width": 4, "height": 4, "background": "#ff0000" })).unwrap(),
    )
    .unwrap();
    let layer = bg.document().layers()[0].id;
    let buf = bg.document().cel_image_buffer(layer, 0).unwrap().unwrap();
    assert_eq!(buf.get_pixel(3, 3), Rgba::new(255, 0, 0, 255));

    let indexed = Session::create(
        &serde_json::from_value(json!({ "width": 4, "height": 4, "color_mode": "indexed", "palette": ["#000", "#fff"] }))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(indexed.document().palette.get(0), Some(Rgba::TRANSPARENT));
    assert_eq!(indexed.summary().palette_size, 3);
}

#[test]
fn add_layer_by_name_then_reference_by_name() {
    let mut s = session(16, 16);
    let (result, _) = s
        .apply(
            &ops(json!([
                { "op": "add_layer", "name": "body" },
                { "op": "set_layer", "layer": "body", "opacity": 128, "blend_mode": "multiply" },
                { "op": "rename_layer", "layer": "body", "name": "torso" },
                { "op": "add_layer", "name": "parts", "kind": "group" },
                { "op": "move_layer", "layer": "torso", "parent": "parts", "index": 0 }
            ])),
            None,
        )
        .unwrap();
    assert_eq!(result.applied, 5);
    let torso = result.summary.layers.iter().find(|l| l.name == "torso").unwrap();
    let parts = result.summary.layers.iter().find(|l| l.name == "parts").unwrap();
    assert_eq!(torso.opacity, 128);
    assert_eq!(torso.parent, Some(parts.id));
    assert!(matches!(result.created[0], CreatedRef::Layer { id, .. } if id == torso.id));

    // Ids work as references too.
    s.apply(&ops(json!([{ "op": "delete_layer", "layer": torso.id }])), None).unwrap();
    assert!(s.summary().layers.iter().all(|l| l.name != "torso"));

    // Group opacity is rejected with a clear message.
    let err = s
        .apply(&ops(json!([{ "op": "set_layer", "layer": "parts", "opacity": 10 }])), None)
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
    assert!(err.message.contains("group"), "{}", err.message);
}

#[test]
fn ambiguous_layer_name_errors_with_listing() {
    let mut s = session(8, 8);
    let (r, _) = s
        .apply(
            &ops(json!([{ "op": "add_layer", "name": "body" }, { "op": "add_layer", "name": "body" }])),
            None,
        )
        .unwrap();
    let ids: Vec<u32> = r.summary.layers.iter().filter(|l| l.name == "body").map(|l| l.id).collect();
    assert_eq!(ids.len(), 2);
    let err = s
        .apply(&ops(json!([{ "op": "rename_layer", "layer": "body", "name": "x" }])), None)
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::LayerAmbiguous);
    assert_eq!(err.op_index, Some(0));
    let listed: Vec<u64> = err.details.as_ref().unwrap()["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_u64().unwrap())
        .collect();
    for id in ids {
        assert!(listed.contains(&(id as u64)));
    }
    let wire = serde_json::to_value(&err).unwrap();
    assert_eq!(wire["code"], "layer_ambiguous");
    assert_eq!(wire["op_index"], 0);
}

#[test]
fn missing_layer_errors_with_listing() {
    let mut s = session(8, 8);
    for reference in [json!("ghost"), json!(999)] {
        let err = s
            .apply(&ops(json!([{ "op": "delete_layer", "layer": reference }])), None)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::LayerNotFound);
        let layers = &err.details.as_ref().unwrap()["layers"];
        assert_eq!(layers[0]["name"], "Layer 1");
        assert_eq!(layers[0]["id"], 1);
    }
}

#[test]
fn batch_is_atomic() {
    let mut s = session(8, 8);
    let before = s.summary();
    let before_bytes = s.save().unwrap();
    let err = s
        .apply(
            &ops(json!([
                { "op": "add_layer", "name": "a" },
                { "op": "add_frame" },
                { "op": "set_frame_duration", "frames": 7, "duration_ms": 50 },
                { "op": "add_tag", "name": "walk", "from": 0, "to": 1 },
                { "op": "add_layer", "name": "b" }
            ])),
            Some("broken"),
        )
        .unwrap_err();
    assert_eq!(err.op_index, Some(2));
    assert_eq!(err.code, ErrorCode::FrameOutOfRange);
    assert_eq!(s.summary(), before);
    assert_eq!(s.save().unwrap(), before_bytes);
}

#[test]
fn batch_produces_one_record_that_reverts_exactly() {
    let mut s = session(16, 16);
    let pre = s.save().unwrap();
    let (_, record) = s
        .apply(
            &ops(json!([
                { "op": "add_layer", "name": "fx", "kind": { "tilemap": { "tile_width": 8, "tile_height": 8 } } },
                { "op": "add_frame", "duration_ms": 80 },
                { "op": "add_frame", "after": 0, "copy": true },
                { "op": "add_tag", "name": "run", "from": 0, "to": 2, "direction": "ping_pong", "color": "#00ff00" },
                { "op": "set_user_data", "object": { "kind": "tag", "name": "run" }, "text": "loop", "properties": { "speed": 2, "boss": true } },
                { "op": "link_cels", "layer": "Layer 1", "frames": [0, 1] },
                { "op": "set_cel", "target": { "layer": "Layer 1", "frame": 2 }, "opacity": 90, "x": 2, "y": -1 },
                { "op": "delete_frame", "frames": 1 },
                { "op": "duplicate_layer", "layer": "Layer 1" }
            ])),
            Some("mixed"),
        )
        .unwrap();
    assert_eq!(record.label, "mixed");
    let post = s.save().unwrap();
    assert_ne!(pre, post);

    let inverse = s.revert(&record).unwrap();
    assert_eq!(s.save().unwrap(), pre);
    s.revert(&inverse).unwrap();
    assert_eq!(s.save().unwrap(), post);
}

#[test]
fn record_holds_only_changed_cels() {
    let mut doc = Document::new("big", 256, 256, ColorMode::Rgba).unwrap();
    let layer = doc.layers()[0].id;
    for _ in 1..64 {
        doc.add_frame(100).unwrap();
    }
    for f in 0..64 {
        let buf = doc.ensure_editable_cel_buffer(layer, f).unwrap();
        *buf = noise_buffer(256, 256, f as u64 + 1);
    }
    let mut s = Session::from_document(doc).unwrap();
    let pre = s.document().clone();
    let record = s
        .apply_with("one pixel", |doc| {
            doc.set_cel_pixel(layer, 10, 5, 5, Rgba::new(1, 2, 3, 255))?;
            Ok(())
        })
        .unwrap();
    let bytes = record.to_bytes();
    eprintln!("one-pixel record on 64 frames of 256x256: {} bytes", bytes.len());
    assert!(bytes.len() < 300 * 1024, "record is {} bytes", bytes.len());
    // The other 63 cels are still shared with the live document.
    let reparsed = UndoRecord::from_bytes(&bytes).unwrap();
    s.revert(&reparsed).unwrap();
    assert!(s.document() == &pre);
}

#[test]
fn records_roundtrip_through_bytes() {
    let mut s = session(8, 8);
    let pre = s.save().unwrap();
    let (_, record) = s
        .apply(
            &ops(json!([
                { "op": "add_layer", "name": "g", "kind": "group" },
                { "op": "add_layer", "name": "child", "parent": "g" },
                { "op": "add_frame", "copy": true }
            ])),
            None,
        )
        .unwrap();
    assert_eq!(record.label, "add_layer + 2 more");
    let decoded = UndoRecord::from_bytes(&record.to_bytes()).unwrap();
    assert_eq!(decoded.label, record.label);
    assert_eq!(decoded.to_bytes(), record.to_bytes());
    s.revert(&decoded).unwrap();
    assert_eq!(s.save().unwrap(), pre);

    for junk in [&b""[..], b"garbage", &record.to_bytes()[..10]] {
        let err = UndoRecord::from_bytes(junk).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
    }
}

#[test]
fn revert_mismatched_record_errors() {
    let mut a = session(8, 8);
    let (_, record_a) = a.apply(&ops(json!([{ "op": "add_layer", "name": "x" }])), None).unwrap();
    // A different document.
    let mut b = session(12, 12);
    let b_bytes = b.save().unwrap();
    let err = b.revert(&record_a).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
    assert_eq!(b.save().unwrap(), b_bytes);
    // The same document after a later structural edit.
    a.apply(&ops(json!([{ "op": "add_frame" }])), None).unwrap();
    let err = a.revert(&record_a).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn sequence_of_records_unwinds_in_order() {
    let mut s = session(16, 16);
    let start = s.save().unwrap();
    let batches = [
        json!([{ "op": "add_layer", "name": "a" }]),
        json!([{ "op": "add_frame", "copy": true }, { "op": "set_frame_duration", "frames": "all", "duration_ms": 70 }]),
        json!([{ "op": "add_tag", "name": "t", "from": 0, "to": 1 }]),
        json!([{ "op": "move_layer", "layer": "a", "index": 0 }, { "op": "set_layer", "layer": "a", "visible": false, "locked": true }]),
        json!([{ "op": "flatten" }]),
    ];
    let mut records = Vec::new();
    for b in batches {
        records.push(s.apply(&ops(b), None).unwrap().1);
    }
    while let Some(r) = records.pop() {
        s.revert(&UndoRecord::from_bytes(&r.to_bytes()).unwrap()).unwrap();
    }
    assert_eq!(s.save().unwrap(), start);
}

#[test]
fn save_load_roundtrip_preserves_summary() {
    let mut s = session(20, 10);
    s.apply(
        &ops(json!([
            { "op": "add_layer", "name": "g", "kind": "group" },
            { "op": "add_frame" },
            { "op": "add_tag", "name": "idle", "from": 0, "to": 1, "direction": "reverse" }
        ])),
        None,
    )
    .unwrap();
    let loaded = Session::load(&s.save().unwrap()).unwrap();
    assert_eq!(loaded.summary(), s.summary());
    let err = Session::load(b"not a project").unwrap_err();
    assert_eq!(err.code, ErrorCode::DecodeFailed);
}

#[test]
fn frame_edits_shift_preserved_unknown_chunks() {
    let mut doc = Document::new("raw", 8, 8, ColorMode::Rgba).unwrap();
    doc.add_frame(100).unwrap();
    doc.add_frame(100).unwrap();
    for frame in 0..3 {
        doc.unknown_chunks.push(RawChunk { frame, chunk_type: 0x7777, data: vec![frame as u8] });
    }
    let mut s = Session::from_document(doc).unwrap();
    // Insert an empty frame after frame 0: chunks at 1 and 2 move to 2 and 3.
    s.apply(&ops(json!([{ "op": "add_frame", "after": 0 }])), None).unwrap();
    let frames: Vec<(usize, u8)> = s.document().unknown_chunks.iter().map(|c| (c.frame, c.data[0])).collect();
    assert_eq!(frames, vec![(0, 0), (2, 1), (3, 2)]);
    // Copy frame 0 into a new frame 1: every chunk from frame 1 on moves up one.
    s.apply(&ops(json!([{ "op": "add_frame", "after": 0, "copy": true }])), None).unwrap();
    let frames: Vec<(usize, u8)> = s.document().unknown_chunks.iter().map(|c| (c.frame, c.data[0])).collect();
    assert_eq!(frames, vec![(0, 0), (3, 1), (4, 2)]);
    // Deleting frame 3 drops its chunk and shifts the later one down.
    s.apply(&ops(json!([{ "op": "delete_frame", "frames": 3 }])), None).unwrap();
    let frames: Vec<(usize, u8)> = s.document().unknown_chunks.iter().map(|c| (c.frame, c.data[0])).collect();
    assert_eq!(frames, vec![(0, 0), (3, 2)]);
}

#[test]
fn add_frame_inserts_empty_frame_mid_sequence() {
    let mut doc = Document::new("mid", 4, 4, ColorMode::Rgba).unwrap();
    let layer = doc.layers()[0].id;
    doc.add_frame(100).unwrap();
    doc.set_cel_pixel(layer, 1, 0, 0, Rgba::WHITE).unwrap();
    doc.add_frame(100).unwrap();
    doc.link_cels(layer, &[1, 2]).unwrap();
    doc.add_frame_tag("t", 1, 2, Default::default(), Rgba::BLACK).unwrap();
    let mut s = Session::from_document(doc).unwrap();
    let (r, _) = s.apply(&ops(json!([{ "op": "add_frame", "after": 0, "duration_ms": 40 }])), None).unwrap();
    assert!(matches!(r.created[0], CreatedRef::Frame { index: 1 }));
    let d = s.document();
    assert_eq!(d.frame_count(), 4);
    assert_eq!(d.frames()[1].duration_ms, 40);
    assert!(matches!(d.layers()[0].cels[1].data, CelData::Empty));
    assert!(matches!(d.layers()[0].cels[3].data, CelData::Linked { source_frame: 2 }));
    assert_eq!((d.tags()[0].from, d.tags()[0].to), (2, 3));
}

#[test]
fn unknown_fields_and_bad_colors_are_rejected() {
    let parsed: Result<Vec<Op>, _> = serde_json::from_value(json!([{ "op": "add_frame", "duration": 10 }]));
    assert!(parsed.is_err());
    let parsed: Result<Vec<Op>, _> = serde_json::from_value(json!([{ "op": "set_frame_duration", "frames": "most", "duration_ms": 5 }]));
    assert!(parsed.is_err(), "only the keyword \"all\" is a frame selection string");
    let mut s = session(8, 8);
    for color in ["#12", "red", "#\u{20ac}\u{20ac}", "#gggggg"] {
        let err = s
            .apply(&ops(json!([{ "op": "add_tag", "name": "t", "from": 0, "to": 0, "color": color }])), None)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "{color}");
    }
    let err = s.apply(&[], None).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn ops_deserialize_from_documented_json() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/examples");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut s = match value.get("create") {
            Some(create) => Session::create(&serde_json::from_value(create.clone()).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e:?}", path.display())),
            None => session(32, 32),
        };
        if let Some(list) = value.get("ops") {
            let parsed: Vec<Op> = serde_json::from_value(list.clone())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            s.apply(&parsed, None).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
        }
        if let Some(preview) = value.get("preview") {
            let opts: PreviewOptions = serde_json::from_value(preview.clone())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            s.render(&opts).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
        }
        if let Some(request) = value.get("read") {
            let req: ReadRequest = serde_json::from_value(request.clone())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            s.read(&req).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
        }
        let mut exported = Vec::new();
        if let Some(export) = value.get("export") {
            let opts: ExportOptions = serde_json::from_value(export.clone())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            exported = s.export(&opts).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
            assert!(!exported.is_empty(), "{}", path.display());
        }
        if let Some(import) = value.get("import") {
            let spec: ImportSpec = serde_json::from_value(import.clone())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            // An import example reads the first file its export produced.
            let file = exported.first().unwrap_or_else(|| panic!("{}: import needs an export", path.display()));
            let (imported, _) = Session::import(&file.bytes, &spec).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
            assert_eq!(imported.summary().frames, s.summary().frames, "{}", path.display());
        }
        seen += 1;
    }
    assert!(seen >= 2, "expected example files in {}", dir.display());
}

#[test]
fn invalid_structure_edits_fail_cleanly() {
    let mut s = session(8, 8);
    s.apply(
        &ops(json!([
            { "op": "add_layer", "name": "outer", "kind": "group" },
            { "op": "add_layer", "name": "inner", "kind": "group", "parent": "outer" },
            { "op": "add_layer", "name": "leaf", "parent": "inner" }
        ])),
        None,
    )
    .unwrap();
    let cases = [
        (json!({ "op": "move_layer", "layer": "outer", "parent": "inner", "index": 0 }), ErrorCode::InvalidInput),
        (json!({ "op": "move_layer", "layer": "outer", "parent": "outer", "index": 0 }), ErrorCode::InvalidInput),
        (json!({ "op": "move_layer", "layer": "leaf", "parent": "Layer 1", "index": 0 }), ErrorCode::IncompatibleLayer),
        (json!({ "op": "move_layer", "layer": "leaf", "parent": "outer", "to_root": true, "index": 0 }), ErrorCode::InvalidInput),
        (json!({ "op": "merge_down", "layer": "leaf" }), ErrorCode::InvalidInput),
        (json!({ "op": "duplicate_layer", "layer": "outer" }), ErrorCode::IncompatibleLayer),
        (json!({ "op": "clear_cel", "target": { "layer": "outer" } }), ErrorCode::IncompatibleLayer),
        (json!({ "op": "delete_frame", "frames": "all" }), ErrorCode::InvalidInput),
        (json!({ "op": "remove_tag", "name": "nope" }), ErrorCode::TagNotFound),
        (json!({ "op": "set_layer", "layer": "inner", "blend_mode": "screen" }), ErrorCode::InvalidInput),
        (json!({ "op": "add_layer", "name": "t", "kind": { "tilemap": { "tile_width": 0, "tile_height": 8 } } }), ErrorCode::InvalidInput),
        (json!({ "op": "set_user_data", "object": { "kind": "layer", "layer": "leaf" }, "properties": { "x": null } }), ErrorCode::InvalidInput),
        (json!({ "op": "link_cels", "layer": "leaf", "frames": [0] }), ErrorCode::InvalidInput),
    ];
    let before = s.save().unwrap();
    for (op, code) in cases {
        let err = s.apply(&ops(json!([op.clone()])), None).unwrap_err();
        assert_eq!(err.code, code, "{op}: {err:?}");
        assert_eq!(err.op_index, Some(0));
    }
    assert_eq!(s.save().unwrap(), before);

    // Moving to the root and back works, and keeps the tree valid.
    s.apply(&ops(json!([{ "op": "move_layer", "layer": "leaf", "to_root": true, "index": 0 }])), None).unwrap();
    let leaf = s.summary().layers.into_iter().find(|l| l.name == "leaf").unwrap();
    assert_eq!(leaf.parent, None);
    assert_eq!(s.document().layers()[0].name, "leaf");
}

#[test]
fn corrupted_records_never_panic() {
    let mut s = session(8, 8);
    let (_, record) = s
        .apply(&ops(json!([{ "op": "add_layer", "name": "a" }, { "op": "add_frame", "copy": true }])), None)
        .unwrap();
    let good = record.to_bytes();
    let mut state = 0x1234_5678u32;
    for _ in 0..300 {
        let mut bytes = good.clone();
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let pos = state as usize % bytes.len();
        bytes[pos] ^= (state >> 8) as u8 | 1;
        if let Ok(r) = UndoRecord::from_bytes(&bytes) {
            let mut copy = s.clone();
            let _ = copy.revert(&r);
        }
    }
    s.revert(&UndoRecord::from_bytes(&good).unwrap()).unwrap();
}
