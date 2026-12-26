use serde_json::json;
use sprite_core::{
    canvas::CanvasBuffer,
    codecs::{aseprite::encode_aseprite, png_atlas::{decode_png_canvas, encode_png_canvas}},
    color::Rgba,
    document::{ColorMode, Document},
};
use sprite_engine::{
    error::ErrorCode,
    export::{ExportFile, ExportOptions},
    ops::Op,
    session::{CreateSpec, ImportSpec, PaletteFileFormat, Session},
    EngineError,
};

fn ops(value: serde_json::Value) -> Vec<Op> {
    serde_json::from_value(value).expect("ops parse")
}

fn session(width: u32, height: u32) -> Session {
    let spec: CreateSpec =
        serde_json::from_value(json!({ "width": width, "height": height, "name": "hero" })).unwrap();
    Session::create(&spec).unwrap()
}

fn export(s: &Session, opts: serde_json::Value) -> Result<Vec<ExportFile>, EngineError> {
    let opts: ExportOptions = serde_json::from_value(opts).expect("export options parse");
    s.export(&opts)
}

fn import(bytes: &[u8], spec: serde_json::Value) -> Result<(Session, Vec<String>), EngineError> {
    let spec: ImportSpec = serde_json::from_value(spec).expect("import spec parse");
    Session::import(bytes, &spec)
}

/// Three frames of a moving dot plus a tag and frame durations.
fn animated() -> Session {
    let mut s = session(8, 6);
    s.apply(
        &ops(json!([
            { "op": "add_frame", "duration_ms": 50 },
            { "op": "add_frame", "duration_ms": 120 },
            { "op": "set_frame_duration", "frames": 0, "duration_ms": 80 },
            { "op": "pixels", "target": { "layer": "Layer 1", "frame": 0 }, "points": [[1, 1]], "color": "#ff0000" },
            { "op": "pixels", "target": { "layer": "Layer 1", "frame": 1 }, "points": [[3, 2]], "color": "#00ff00" },
            { "op": "pixels", "target": { "layer": "Layer 1", "frame": 2 }, "points": [[6, 4]], "color": "#0000ff" },
            { "op": "add_tag", "name": "walk", "from": 0, "to": 2 }
        ])),
        None,
    )
    .unwrap();
    s
}

fn composites(doc: &Document) -> Vec<CanvasBuffer> {
    (0..doc.frame_count()).map(|f| doc.composite_frame(f, false)).collect()
}

#[test]
fn export_aseprite_reimports_equal() {
    let s = animated();
    let files = export(&s, json!({ "format": "aseprite" })).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "hero.aseprite");
    let (back, warnings) = import(&files[0].bytes, json!({ "format": "aseprite", "filename": "hero.aseprite" })).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(back.summary(), s.summary());
    assert_eq!(composites(back.document()), composites(s.document()));
    // Auto-detection reads it too.
    let (auto, _) = import(&files[0].bytes, json!({ "filename": "x.aseprite" })).unwrap();
    assert_eq!(auto.summary().frames, 3);
}

#[test]
fn export_aseprite_rejects_partial_selections() {
    let s = animated();
    for opts in [
        json!({ "format": "aseprite", "frames": 1 }),
        json!({ "format": "aseprite", "scale": 2 }),
        json!({ "format": "aseprite", "layers": ["Layer 1"] }),
        json!({ "format": "png", "sheet": {} }),
        json!({ "format": "png", "scale": 0 }),
        json!({ "format": "png", "scale": 17 }),
    ] {
        let err = export(&s, opts.clone()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "{opts}");
    }
}

#[test]
fn export_gif_preserves_frame_delays() {
    let s = animated();
    let files = export(&s, json!({ "format": "gif" })).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "hero.gif");
    assert_eq!(files[0].mime, "image/gif");
    let (back, _) = import(&files[0].bytes, json!({ "format": "gif", "filename": "hero.gif" })).unwrap();
    let durations: Vec<u16> = back.document().frames().iter().map(|f| f.duration_ms).collect();
    assert_eq!(durations, vec![80, 50, 120]);
    // A frame list exports just those frames.
    let files = export(&s, json!({ "format": "gif", "frames": [0, 2] })).unwrap();
    let (back, _) = import(&files[0].bytes, json!({ "format": "gif" })).unwrap();
    let durations: Vec<u16> = back.document().frames().iter().map(|f| f.duration_ms).collect();
    assert_eq!(durations, vec![80, 120]);
}

#[test]
fn export_png_scale_4() {
    let s = animated();
    let files = export(&s, json!({ "format": "png", "frames": 1, "scale": 4 })).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "hero.png");
    assert_eq!(files[0].mime, "image/png");
    let png = decode_png_canvas(&files[0].bytes).unwrap();
    assert_eq!((png.width(), png.height()), (32, 24));
    for (x, y) in [(12, 8), (15, 11)] {
        assert_eq!(png.get_pixel(x, y), Rgba::new(0, 255, 0, 255), "({x}, {y})");
    }
    assert_eq!(png.get_pixel(11, 8).a, 0);
    assert_eq!(png.get_pixel(16, 8).a, 0);

    // Several frames and no sheet: one file per frame, named by frame index.
    let files = export(&s, json!({ "format": "png", "frames": "all", "filename": "walk" })).unwrap();
    let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, vec!["walk0.png", "walk1.png", "walk2.png"]);
    let frame2 = decode_png_canvas(&files[2].bytes).unwrap();
    assert_eq!(frame2.get_pixel(6, 4), Rgba::new(0, 0, 255, 255));

    // The scaled output must stay within the export buffer cap.
    let big = session(1024, 8);
    let err = export(&big, json!({ "format": "png", "scale": 4 })).unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded);
}

#[test]
fn export_png_layers_render_only_those_layers() {
    let mut s = animated();
    s.apply(
        &ops(json!([
            { "op": "add_layer", "name": "top" },
            { "op": "pixels", "target": { "layer": "top", "frame": 0 }, "points": [[0, 0]], "color": "#ffffff" },
            { "op": "set_layer", "layer": "Layer 1", "visible": false }
        ])),
        None,
    )
    .unwrap();
    let files = export(&s, json!({ "format": "png", "frames": 0 })).unwrap();
    let all = decode_png_canvas(&files[0].bytes).unwrap();
    assert_eq!(all.get_pixel(1, 1).a, 0, "hidden layer is not rendered");
    assert_eq!(all.get_pixel(0, 0).a, 255);
    let files = export(&s, json!({ "format": "png", "frames": 0, "layers": ["Layer 1"] })).unwrap();
    let only = decode_png_canvas(&files[0].bytes).unwrap();
    assert_eq!(only.get_pixel(1, 1), Rgba::new(255, 0, 0, 255), "a listed layer renders even if hidden");
    assert_eq!(only.get_pixel(0, 0).a, 0);
    let err = export(&s, json!({ "format": "png", "layers": ["nope"] })).unwrap_err();
    assert_eq!(err.code, ErrorCode::LayerNotFound);
}

#[test]
fn export_svg_has_crisp_edges_attribute() {
    let s = animated();
    let files = export(&s, json!({ "format": "svg", "frames": 0, "scale": 3 })).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "hero.svg");
    assert_eq!(files[0].mime, "image/svg+xml");
    let text = String::from_utf8(files[0].bytes.clone()).unwrap();
    assert!(text.contains("shape-rendering=\"crispEdges\""), "{text}");
    assert!(text.contains("width=\"24\" height=\"18\""), "{text}");
    assert!(text.contains("<rect x=\"1\" y=\"1\""), "{text}");
}

#[test]
fn export_sheet_returns_png_and_json() {
    let s = animated();
    let files = export(
        &s,
        json!({
            "format": "sheet",
            "frames": { "tag": "walk" },
            "sheet": { "layout": { "rows": { "columns": 2 } }, "border_padding": 1, "shape_padding": 1, "json": "array" }
        }),
    )
    .unwrap();
    let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, vec!["hero.png", "hero.json"]);
    assert_eq!(files[1].mime, "application/json");
    let png = decode_png_canvas(&files[0].bytes).unwrap();
    assert_eq!((png.width(), png.height()), (1 + 8 + 1 + 8 + 1, 1 + 6 + 1 + 6 + 1));
    let meta: serde_json::Value = serde_json::from_slice(&files[1].bytes).unwrap();
    assert_eq!(meta["meta"]["image"], "hero.png");
    let frames = meta["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0]["filename"], "hero #walk 0.aseprite");
    assert_eq!(frames[2]["frame"], json!({ "x": 1, "y": 8, "w": 8, "h": 6 }));
    assert_eq!(frames[1]["duration"], 50);
    assert_eq!(meta["meta"]["frameTags"][0]["name"], "walk");
    assert_eq!(png.get_pixel(1 + 8 + 1 + 3, 1 + 2), Rgba::new(0, 255, 0, 255));

    // Trimmed and named with a custom format.
    let files = export(
        &s,
        json!({ "format": "sheet", "sheet": { "trim": true, "filename_format": "{tag}_{frame}" } }),
    )
    .unwrap();
    let meta: serde_json::Value = serde_json::from_slice(&files[1].bytes).unwrap();
    let f = &meta["frames"]["walk_1"];
    assert_eq!(f["trimmed"], true);
    assert_eq!(f["spriteSourceSize"], json!({ "x": 3, "y": 2, "w": 1, "h": 1 }));
}

#[test]
fn export_sheet_over_the_buffer_cap_fails() {
    let mut s = session(1024, 4);
    s.apply(&ops(json!([{ "op": "add_frame" }, { "op": "add_frame" }])), None).unwrap();
    let err = export(&s, json!({ "format": "sheet" })).unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded);
    let err = export(&s, json!({ "format": "sheet", "sheet": { "layout": { "rows": { "columns": 0 } } } })).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn import_png_creates_single_frame() {
    let mut canvas = CanvasBuffer::new(5, 4).unwrap();
    canvas.set_pixel(2, 3, Rgba::new(10, 20, 30, 255));
    let png = encode_png_canvas(&canvas, 1).unwrap();
    let (s, warnings) = import(&png, json!({ "format": "png", "filename": "art/tree.png" })).unwrap();
    assert!(warnings.is_empty());
    let summary = s.summary();
    assert_eq!((summary.width, summary.height, summary.frames), (5, 4, 1));
    assert_eq!(s.document().name, "tree");
    assert_eq!(s.document().composite_frame(0, false).get_pixel(2, 3), Rgba::new(10, 20, 30, 255));
    let err = import(b"not a png", json!({ "format": "png" })).unwrap_err();
    assert_eq!(err.code, ErrorCode::DecodeFailed);
}

#[test]
fn import_sheet_grid_creates_frames() {
    let s = animated();
    let files = export(
        &s,
        json!({ "format": "sheet", "sheet": { "border_padding": 2, "shape_padding": 1 } }),
    )
    .unwrap();
    let (back, _) = import(
        &files[0].bytes,
        json!({
            "format": { "sheet": { "frame_width": 8, "frame_height": 6, "padding": 2, "spacing": 1 } },
            "filename": "hero.png"
        }),
    )
    .unwrap();
    assert_eq!(back.summary().frames, 3);
    assert_eq!(composites(back.document()), composites(s.document()));

    // Columns, rows, and max_frames limit the grid.
    let (two, _) = import(
        &files[0].bytes,
        json!({
            "format": { "sheet": { "frame_width": 8, "frame_height": 6, "padding": 2, "spacing": 1, "columns": 2 } }
        }),
    )
    .unwrap();
    assert_eq!(two.summary().frames, 2);
    let (one, _) = import(
        &files[0].bytes,
        json!({
            "format": { "sheet": { "frame_width": 8, "frame_height": 6, "padding": 2, "spacing": 1, "max_frames": 1 } }
        }),
    )
    .unwrap();
    assert_eq!(one.summary().frames, 1);
    let err = import(&files[0].bytes, json!({ "format": { "sheet": { "frame_width": 0, "frame_height": 6 } } })).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn import_gif_reads_delays() {
    let s = animated();
    let gif = &export(&s, json!({ "format": "gif" })).unwrap()[0].bytes;
    let (back, _) = import(gif, json!({ "format": "gif", "filename": "anim.gif" })).unwrap();
    let durations: Vec<u16> = back.document().frames().iter().map(|f| f.duration_ms).collect();
    assert_eq!(durations, vec![80, 50, 120]);
    assert_eq!(back.document().composite_frame(1, false).get_pixel(3, 2), Rgba::new(0, 255, 0, 255));
    let (auto, _) = import(gif, json!({ "format": "auto" })).unwrap();
    assert_eq!(auto.summary().frames, 3);
}

/// Inserts one chunk at the end of `frame` of an encoded `.aseprite` file.
fn insert_chunk(bytes: &[u8], frame: usize, chunk_type: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let u32_at = |b: &[u8], p: usize| u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]]);
    let mut pos = 128;
    for _ in 0..frame {
        pos += u32_at(&out, pos) as usize;
    }
    let frame_len = u32_at(&out, pos) as usize;
    let mut chunk = Vec::new();
    chunk.extend_from_slice(&((6 + payload.len()) as u32).to_le_bytes());
    chunk.extend_from_slice(&chunk_type.to_le_bytes());
    chunk.extend_from_slice(payload);
    out.splice(pos + frame_len..pos + frame_len, chunk.iter().copied());
    let new_frame_len = (frame_len + chunk.len()) as u32;
    out[pos..pos + 4].copy_from_slice(&new_frame_len.to_le_bytes());
    let old_count = u16::from_le_bytes([out[pos + 6], out[pos + 7]]) + 1;
    out[pos + 6..pos + 8].copy_from_slice(&old_count.to_le_bytes());
    let new_count = u32_at(&out, pos + 12) + 1;
    out[pos + 12..pos + 16].copy_from_slice(&new_count.to_le_bytes());
    let file_len = out.len() as u32;
    out[0..4].copy_from_slice(&file_len.to_le_bytes());
    out
}

#[test]
fn import_aseprite_returns_warnings() {
    let mut doc = Document::new("w", 8, 8, ColorMode::Rgba).unwrap();
    doc.add_frame(100).unwrap();
    // A user data chunk at the start of frame 1 follows no object, which the decoder reports.
    let bytes = insert_chunk(&encode_aseprite(&doc).unwrap(), 1, 0x2020, &[1, 0, 0, 0, 1, 0, b'x']);
    let (s, warnings) = import(&bytes, json!({ "format": "aseprite", "filename": "w.aseprite" })).unwrap();
    assert_eq!(s.summary().frames, 2);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].to_lowercase().contains("user data"), "{warnings:?}");
    let err = import(b"garbage", json!({ "format": "aseprite" })).unwrap_err();
    assert_eq!(err.code, ErrorCode::DecodeFailed);
    let err = import(b"garbage", json!({ "format": "auto" })).unwrap_err();
    assert_eq!(err.code, ErrorCode::DecodeFailed);
}

#[test]
fn import_over_caps_errors_limit_exceeded() {
    // Wider than 1024 px.
    let wide = encode_png_canvas(&CanvasBuffer::new(1025, 2).unwrap(), 1).unwrap();
    for format in [json!("png"), json!("auto")] {
        let err = import(&wide, json!({ "format": format })).unwrap_err();
        assert_eq!(err.code, ErrorCode::LimitExceeded, "{format}: {err:?}");
    }
    // A frame larger than 1024 px.
    let err = import(&wide, json!({ "format": { "sheet": { "frame_width": 1025, "frame_height": 2 } } })).unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded, "{err:?}");
    // More than 512 frames.
    let strip = encode_png_canvas(&CanvasBuffer::new(1026, 1).unwrap(), 1).unwrap();
    let err = import(&strip, json!({ "format": { "sheet": { "frame_width": 2, "frame_height": 1 } } })).unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded, "{err:?}");
    // max_frames keeps such a sheet under the cap.
    let (s, _) = import(&strip, json!({ "format": { "sheet": { "frame_width": 2, "frame_height": 1, "max_frames": 512 } } })).unwrap();
    assert_eq!(s.summary().frames, 512);
}

#[test]
fn apply_palette_file_replaces_palette_as_one_step() {
    let mut s = animated();
    let before = s.document().palette.clone();
    let gpl = b"GIMP Palette\nName: test\n#\n255 0 0\tred\n0 128 255\tblue\n";
    let (result, record) = s.apply_palette_file(gpl, PaletteFileFormat::Gpl).unwrap();
    assert_eq!(result.summary.palette_size, 2);
    assert_eq!(s.document().palette.get(1), Some(Rgba::new(0, 128, 255, 255)));
    s.revert(&record).unwrap();
    assert_eq!(s.document().palette, before);

    let (result, _) = s.apply_palette_file(b"JASC-PAL\n0100\n1\n1 2 3\n", PaletteFileFormat::Pal).unwrap();
    assert_eq!(result.summary.palette_size, 1);
    let (result, _) = s.apply_palette_file(b"ff0000\n#00ff00\n", PaletteFileFormat::Hex).unwrap();
    assert_eq!(result.summary.palette_size, 2);
    for (bytes, format) in [
        (&b"\xff\xfe"[..], PaletteFileFormat::Hex),
        ("\u{e9}\u{e9}\u{e9}".as_bytes(), PaletteFileFormat::Hex),
        (&b"not a gpl"[..], PaletteFileFormat::Gpl),
    ] {
        let err = s.apply_palette_file(bytes, format).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "{bytes:?}");
    }
    let format: PaletteFileFormat = serde_json::from_value(json!("pal")).unwrap();
    assert_eq!(format, PaletteFileFormat::Pal);
}

/// A 1024x1024 sprite with `frames` frames that all link one noisy cel.
fn noisy(frames: usize) -> Session {
    let mut doc = Document::new("noise", 1024, 1024, ColorMode::Rgba).unwrap();
    let layer = doc.layers()[0].id;
    let mut canvas = CanvasBuffer::new(1024, 1024).unwrap();
    let mut seed = 0x2545_f491_u32;
    for px in canvas.raw_rgba_mut().chunks_exact_mut(4) {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        px.copy_from_slice(&seed.to_le_bytes());
        px[3] = 255;
    }
    doc.set_cel_image(layer, 0, std::sync::Arc::new(canvas)).unwrap();
    for _ in 1..frames {
        doc.add_frame(100).unwrap();
    }
    let all: Vec<usize> = (0..frames).collect();
    doc.link_cels(layer, &all).unwrap();
    Session::from_document(doc).unwrap()
}

#[test]
fn svg_of_large_empty_frames_stays_small() {
    let mut s = session(1024, 1024);
    s.apply(&ops(json!([{ "op": "add_frame" }, { "op": "add_frame" }, { "op": "add_frame" }, { "op": "add_frame" }, { "op": "add_frame" }, { "op": "add_frame" }, { "op": "add_frame" }])), None).unwrap();
    let files = export(&s, json!({ "format": "svg" })).unwrap();
    assert_eq!(files.len(), 8);
    for f in &files {
        assert!(f.bytes.capacity() < 4096, "{} holds {} bytes", f.name, f.bytes.capacity());
    }
}

#[test]
fn noisy_exports_over_the_byte_budget_fail() {
    let s = noisy(512);
    let err = export(&s, json!({ "format": "png" })).unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded, "{err:?}");
    assert_eq!(err.details.as_ref().unwrap()["what"], "export bytes");
    assert!(err.message.contains("fewer frames"), "{}", err.message);
    let err = export(&s, json!({ "format": "gif" })).unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded, "{err:?}");
    // Within the budget the same sprite still exports.
    let files = export(&s, json!({ "format": "png", "frames": [0, 1] })).unwrap();
    assert_eq!(files.len(), 2);
}

#[test]
fn long_filename_formats_are_rejected() {
    let mut s = animated();
    let long = "x".repeat(257);
    let err = export(&s, json!({ "format": "sheet", "sheet": { "filename_format": long } })).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput, "{err:?}");
    let ok = "x".repeat(256);
    export(&s, json!({ "format": "sheet", "sheet": { "filename_format": format!("{ok}{{frame}}") .chars().take(256).collect::<String>() } })).unwrap();
    // A short format can still expand past the 1024-byte name cap.
    let name = "\u{e9}".repeat(256);
    s.apply(&ops(json!([{ "op": "rename_layer", "layer": "Layer 1", "name": name }])), None).unwrap();
    let err = export(
        &s,
        json!({ "format": "sheet", "layers": [name], "sheet": { "filename_format": "{layer}{layer}{layer}" } }),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput, "{err:?}");
}

#[test]
fn names_are_capped_at_256_characters() {
    let mut s = animated();
    let ok = "n".repeat(256);
    let long = "n".repeat(257);
    s.apply(&ops(json!([{ "op": "add_layer", "name": ok }])), None).unwrap();
    for op in [
        json!({ "op": "add_layer", "name": long }),
        json!({ "op": "rename_layer", "layer": "Layer 1", "name": long }),
        json!({ "op": "add_tag", "name": long, "from": 0, "to": 0 }),
        json!({ "op": "add_slice", "name": long, "bounds": { "x": 0, "y": 0, "w": 1, "h": 1 } }),
        json!({ "op": "set_user_data", "object": { "kind": "sprite" }, "text": long }),
    ] {
        let err = s.apply(&ops(json!([op.clone()])), None).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "{op}");
    }
    let spec: CreateSpec = serde_json::from_value(json!({ "width": 4, "height": 4, "name": long })).unwrap();
    assert_eq!(Session::create(&spec).unwrap_err().code, ErrorCode::InvalidInput);

    // Imports shorten long names with a warning instead of failing.
    let mut doc = Document::new("w".repeat(300), 4, 4, ColorMode::Rgba).unwrap();
    let layer = doc.layers()[0].id;
    doc.rename_layer(layer, "L".repeat(300)).unwrap();
    let bytes = encode_aseprite(&doc).unwrap();
    let (imported, warnings) = import(&bytes, json!({ "format": "aseprite" })).unwrap();
    assert_eq!(imported.document().layers()[0].name.chars().count(), 256);
    assert!(warnings.iter().any(|w| w.contains("Layer name")), "{warnings:?}");
}

#[test]
fn huge_sheet_paddings_fail_cleanly() {
    let s = animated();
    for layout in [json!("packed"), json!("horizontal"), json!({ "rows": { "columns": 2 } })] {
        let err = export(&s, json!({ "format": "sheet", "sheet": { "layout": layout, "shape_padding": 4_000_000_000u32 } })).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "{layout}");
        let err = export(&s, json!({ "format": "sheet", "sheet": { "layout": layout, "shape_padding": 2048, "border_padding": 2048, "inner_padding": 2048 } })).unwrap_err();
        assert_eq!(err.code, ErrorCode::LimitExceeded, "{layout}");
    }
}

#[test]
fn far_slice_coordinates_scale_without_overflow() {
    use sprite_core::document::{Slice, SliceKey};
    let mut doc = Document::new("far", 2, 2, ColorMode::Rgba).unwrap();
    let key = SliceKey { x: i32::MAX - 1, y: i32::MIN + 1, width: u32::MAX / 2, height: 1, center: Some((i32::MAX, 0, u32::MAX, 1)), pivot: Some((i32::MIN, i32::MAX)) };
    doc.add_slice(Slice { id: 0, name: "far".into(), color: Rgba::TRANSPARENT, key, key_frame: 0, later_keys: Vec::new(), user_data: Default::default() }).unwrap();
    let s = Session::from_document(doc).unwrap();
    let files = export(&s, json!({ "format": "sheet", "scale": 16 })).unwrap();
    let meta: serde_json::Value = serde_json::from_slice(&files[1].bytes).unwrap();
    assert_eq!(meta["meta"]["slices"][0]["keys"][0]["bounds"]["x"], (i32::MAX as i64 - 1) * 16);
}

#[test]
fn export_job_makes_the_same_files_one_at_a_time() {
    let s = animated();
    for format in ["png", "svg", "gif", "sheet", "aseprite"] {
        let opts: ExportOptions = serde_json::from_value(json!({ "format": format })).unwrap();
        let all = s.export(&opts).unwrap();
        let mut job = s.export_job(&opts).unwrap();
        let mut one_by_one = Vec::new();
        while let Some(file) = job.next_file().unwrap() {
            one_by_one.push(file);
        }
        assert_eq!(one_by_one, all, "{format}");
        // A finished job stays finished.
        assert!(job.next_file().unwrap().is_none());
    }
}

#[test]
fn export_job_keeps_its_own_view_of_the_sprite() {
    let mut s = animated();
    let opts: ExportOptions = serde_json::from_value(json!({ "format": "png" })).unwrap();
    let before = s.export(&opts).unwrap();
    let mut job = s.export_job(&opts).unwrap();
    let first = job.next_file().unwrap().unwrap();
    s.apply(&ops(json!([{ "op": "clear", "target": { "layer": "Layer 1", "frame": 1 } }])), None).unwrap();
    let mut rest = vec![first];
    while let Some(file) = job.next_file().unwrap() {
        rest.push(file);
    }
    assert_eq!(rest, before);
}

#[test]
fn export_job_over_budget_fails_then_stops() {
    let s = noisy(8);
    let opts: ExportOptions = serde_json::from_value(json!({ "format": "svg" })).unwrap();
    let mut job = s.export_job(&opts).unwrap();
    let err = loop {
        match job.next_file() {
            Ok(Some(_)) => continue,
            Ok(None) => panic!("the export should pass the budget"),
            Err(e) => break e,
        }
    };
    assert_eq!(err.code, ErrorCode::LimitExceeded);
    assert!(job.next_file().unwrap().is_none());
}

#[test]
fn import_refuses_projects_and_json() {
    let project = session(4, 4).save().unwrap();
    assert!(project.starts_with(b"SPST\x01"));
    let uncompressed = br#"{"name":"x"}"#.to_vec();
    for bytes in [project.clone(), uncompressed] {
        let err = import(&bytes, json!({ "format": "auto" })).expect_err("refused");
        assert_eq!(err.code, ErrorCode::InvalidInput, "{err:?}");
        assert!(err.message.contains("Supported formats"), "{}", err.message);
        assert_eq!(err.details.as_ref().unwrap()["supported"][0], "aseprite");
        // Explicit formats never load a project: their decoders reject it.
        for format in ["aseprite", "png", "gif"] {
            let err = import(&bytes, json!({ "format": format })).expect_err("refused");
            assert_eq!(err.code, ErrorCode::DecodeFailed, "{format}: {err:?}");
        }
    }
    // Loading a saved project, the storage path, still works.
    assert!(Session::load(&project).is_ok());
}

#[test]
fn aseprite_whose_size_starts_with_a_brace_imports() {
    // An .aseprite file starts with its little-endian u32 size; a size whose low byte is 0x7B
    // makes the file start with "{". Grow a layer name until the file has such a size.
    let mut found = None;
    for len in 1..600 {
        let mut doc = Document::new("brace", 4, 4, ColorMode::Rgba).unwrap();
        let id = doc.layers()[0].id;
        doc.layer_mut(id).unwrap().name = "n".repeat(len);
        let bytes = encode_aseprite(&doc).unwrap();
        if bytes[0] == b'{' {
            found = Some(bytes);
            break;
        }
    }
    let bytes = found.expect("an .aseprite file starting with '{'");
    for format in ["auto", "aseprite"] {
        let (s, _) = import(&bytes, json!({ "format": format })).unwrap_or_else(|e| panic!("{format}: {e:?}"));
        assert_eq!(s.summary().width, 4);
    }
}

#[test]
fn streamed_svg_pieces_join_to_the_whole_file() {
    use sprite_engine::export::{FileBody, SVG_PIECE_BYTES};
    let s = noisy(2);
    let opts: ExportOptions = serde_json::from_value(json!({ "format": "svg", "frames": [0] })).unwrap();
    let whole = s.export(&opts).unwrap().remove(0);
    let mut job = s.export_job(&opts).unwrap();
    let file = job.next_streamed().unwrap().unwrap();
    assert_eq!(file.size, whole.bytes.len() as u64);
    let FileBody::Svg(mut pieces) = file.body else { panic!("an SVG streams in pieces") };
    let mut joined = Vec::new();
    let mut count = 0;
    while let Some(piece) = pieces.next_piece(SVG_PIECE_BYTES) {
        // A piece passes the target by at most one row of rectangles.
        assert!(piece.len() < SVG_PIECE_BYTES + 1024 * 80, "{}", piece.len());
        joined.extend_from_slice(piece.as_bytes());
        count += 1;
    }
    assert!(count > 10, "{count} pieces");
    assert_eq!(joined, whole.bytes);
    assert!(pieces.next_piece(SVG_PIECE_BYTES).is_none());
}

#[test]
fn a_sheet_can_leave_out_its_json_and_takes_switches_as_numbers() {
    let s = session(4, 4);
    let names = |sheet: serde_json::Value| -> Vec<String> {
        let files = export(&s, json!({ "format": "sheet", "filename": "hero", "sheet": sheet })).unwrap();
        files.into_iter().map(|f| f.name).collect()
    };
    for json in [json!(false), json!("none")] {
        assert_eq!(names(json!({ "json": json, "extrude": 0, "trim": 1 })), ["hero.png"]);
    }
    for json in [json!(true), json!("hash"), json!("array")] {
        assert_eq!(names(json!({ "json": json })), ["hero.png", "hero.json"]);
    }
    for bad in [json!({ "json": "xml" }), json!({ "json": 3 }), json!({ "extrude": 2 }), json!({ "trim": "yes" })] {
        assert!(sprite_engine::schema::parse_input::<sprite_engine::export::ExportOptions>(&json!({ "format": "sheet", "sheet": bad }).to_string()).is_err(), "{bad}");
    }
}
