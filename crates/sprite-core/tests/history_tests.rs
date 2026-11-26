use std::sync::Arc;

use sprite_core::{
    canvas::CanvasBuffer,
    color::Rgba,
    document::{CelData, ColorMode, Document, LayerId},
    error::{SpriteError, MAX_CEL_BYTES, MAX_FRAMES, MAX_HISTORY_BYTES, MAX_LAYERS},
    history::HistoryStack,
    tilemap::TileRef,
};

const MB: u64 = 1024 * 1024;

/// Draws one pixel on every frame of `layer`, so each cel holds a real buffer.
fn draw_every_frame(doc: &mut Document, layer: LayerId) {
    for frame in 0..doc.frame_count() {
        doc.set_cel_pixel(layer, frame, 0, 0, Rgba::new(1, 2, 3, 255)).unwrap();
    }
}

fn cel_arc(doc: &Document, layer: LayerId, frame: usize) -> &Arc<CanvasBuffer> {
    match &doc.cel(layer, frame).expect("cel exists").data {
        CelData::Image(buf) => buf,
        other => panic!("expected an image cel, got {other:?}"),
    }
}

fn red() -> Rgba {
    Rgba::new(255, 0, 0, 255)
}

#[test]
fn clone_shares_pixels() {
    let mut doc = Document::new("Big", 1024, 1024, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    doc.set_cel_pixel(layer, 0, 0, 0, red()).unwrap();
    let copy = doc.clone();
    assert!(Arc::ptr_eq(cel_arc(&doc, layer, 0), cel_arc(&copy, layer, 0)));

    // Editing the clone copies only that cel and leaves the original untouched.
    let mut edited = doc.clone();
    edited.set_cel_pixel(layer, 0, 3, 4, red()).unwrap();
    assert!(!Arc::ptr_eq(cel_arc(&doc, layer, 0), cel_arc(&edited, layer, 0)));
    assert_eq!(doc.cel_image_buffer(layer, 0).unwrap().unwrap().get_pixel(3, 4), Rgba::TRANSPARENT);
    assert_eq!(edited.cel_image_buffer(layer, 0).unwrap().unwrap().get_pixel(3, 4), red());
}

#[test]
fn clone_shares_tileset_tiles() {
    let mut doc = Document::new("Tiles", 64, 64, ColorMode::Rgba).unwrap();
    let (_, tileset_id) = doc.add_tilemap_layer("Map", 16, 16, None).unwrap();
    doc.add_tile_to_tileset(tileset_id, CanvasBuffer::new(16, 16).unwrap()).unwrap();
    let copy = doc.clone();
    let a = &doc.tileset(tileset_id).unwrap().tiles;
    let b = &copy.tileset(tileset_id).unwrap().tiles;
    assert_eq!(a.len(), 2);
    for (x, y) in a.iter().zip(b.iter()) {
        assert!(Arc::ptr_eq(x, y));
    }
}

#[test]
fn history_stores_only_changed_cels() {
    let mut doc = Document::new("Anim", 256, 256, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    for _ in 1..64 {
        doc.add_frame(100).unwrap();
    }
    assert_eq!(doc.frame_count(), 64);
    let cel_bytes = 256 * 256 * 4u64;
    assert_eq!(doc.cel_pixel_bytes(), 0);
    draw_every_frame(&mut doc, layer);
    assert_eq!(doc.cel_pixel_bytes(), 64 * cel_bytes);

    let mut history = HistoryStack::default();
    history.record("Open", &doc);
    for i in 0..100 {
        doc.set_cel_pixel(layer, 0, 1 + i % 255, i / 255, red()).unwrap();
        history.record(format!("Edit {i}"), &doc);
    }
    let retained = history.retained_bytes();
    assert!(retained <= 100 * cel_bytes, "retained {retained}");
    assert!(retained <= MAX_HISTORY_BYTES, "retained {retained}");
    assert!(retained > 0);
    // 100 full copies of the document would be 100 * 16 MB.
    assert!(retained < 100 * doc.cel_pixel_bytes() / 10);
    // Each older state retains one 256 KB cel version, so the 16 MB default budget keeps 64 of them.
    assert_eq!(history.entries_meta().len(), 65);
}

#[test]
fn history_drops_oldest_over_byte_budget() {
    let mut doc = Document::new("Anim", 256, 256, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    for _ in 1..16 {
        doc.add_frame(100).unwrap();
    }
    draw_every_frame(&mut doc, layer);
    let mut history = HistoryStack::new(100, MB);
    history.record("Open", &doc);
    for frame in 0..10 {
        doc.set_cel_pixel(layer, frame, 0, 0, red()).unwrap();
        history.record(format!("Edit {frame}"), &doc);
        assert!(history.retained_bytes() <= MB, "retained {} after edit {frame}", history.retained_bytes());
    }
    let labels: Vec<String> = history.entries_meta().into_iter().map(|m| m.label).collect();
    assert!(!labels.contains(&"Open".to_string()), "{labels:?}");
    assert!(!labels.contains(&"Edit 0".to_string()), "{labels:?}");
    assert_eq!(labels.last().map(String::as_str), Some("Edit 9"));
    // Each 256x256 cel version is 256 KB, so a 1 MB budget holds exactly four older versions.
    assert_eq!(labels.len(), 5, "{labels:?}");
    assert_eq!(history.retained_bytes(), MB);
}

#[test]
fn history_drops_oldest_over_step_limit() {
    let mut doc = Document::new("Small", 8, 8, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    let mut history = HistoryStack::new(100, 32 * MB);
    history.record("Open", &doc);
    for i in 0..150 {
        doc.set_cel_pixel(layer, 0, i % 8, (i / 8) % 8, Rgba::new(i as u8, 1, 2, 255)).unwrap();
        history.record(format!("Edit {i}"), &doc);
    }
    let meta = history.entries_meta();
    assert_eq!(meta.len(), 101);
    assert_eq!(meta[0].label, "Edit 49");
    let mut undos = 0;
    while history.undo().is_some() {
        undos += 1;
    }
    assert_eq!(undos, 100);
}

#[test]
fn undo_redo_restore_exact_document() {
    let mut doc = Document::new("Anim", 32, 32, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    let mut history = HistoryStack::new(100, 32 * MB);
    history.record("Open", &doc);
    let v0 = doc.clone();

    doc.set_cel_pixel(layer, 0, 1, 1, red()).unwrap();
    history.record("Pixel", &doc);
    let v1 = doc.clone();

    doc.add_frame(50).unwrap();
    doc.set_cel_pixel(layer, 1, 2, 2, red()).unwrap();
    history.record("Frame", &doc);
    let v2 = doc.clone();

    assert_eq!(history.undo().as_ref(), Some(&v1));
    assert_eq!(history.undo().as_ref(), Some(&v0));
    assert!(history.undo().is_none());
    assert_eq!(history.redo().as_ref(), Some(&v1));
    assert_eq!(history.redo().as_ref(), Some(&v2));
    assert!(history.redo().is_none());

    // Undone states stay intact after the live document is edited further.
    let mut restored = history.undo().unwrap();
    assert_eq!(restored, v1);
    restored.set_cel_pixel(layer, 0, 5, 5, red()).unwrap();
    assert_eq!(history.redo().as_ref(), Some(&v2));
    assert_eq!(history.undo().as_ref(), Some(&v1));
    // v2 holds frame 1's buffer, which v1 does not share; v0's frame 0 was still empty.
    assert_eq!(history.retained_bytes(), 32 * 32 * 4);
}

#[test]
fn create_wider_than_1024_fails() {
    assert!(matches!(
        Document::new("Wide", 1025, 16, ColorMode::Rgba),
        Err(SpriteError::InvalidDimensions { width: 1025, height: 16 })
    ));
    assert!(Document::new("Max", 1024, 1024, ColorMode::Rgba).is_ok());
}

#[test]
fn frame_cap_is_enforced() {
    let mut doc = Document::new("Frames", 1, 1, ColorMode::Rgba).unwrap();
    while doc.frame_count() < MAX_FRAMES {
        doc.add_frame(10).unwrap();
    }
    assert_eq!(MAX_FRAMES, 512);
    let err = doc.add_frame(10).unwrap_err();
    assert!(
        matches!(err, SpriteError::LimitExceeded { what: "frames", limit: 512, requested: 513 }),
        "{err:?}"
    );
    let err = doc.duplicate_frame(0).unwrap_err();
    assert!(matches!(err, SpriteError::LimitExceeded { what: "frames", .. }), "{err:?}");
    assert_eq!(doc.frame_count(), 512);
}

#[test]
fn layer_cap_is_enforced() {
    let mut doc = Document::new("Layers", 1, 1, ColorMode::Rgba).unwrap();
    let first = doc.active_layer_id;
    while doc.layers().len() < MAX_LAYERS {
        doc.add_group_layer("G", None).unwrap();
    }
    assert_eq!(MAX_LAYERS, 256);
    let err = doc.add_image_layer("One too many", None).unwrap_err();
    assert!(
        matches!(err, SpriteError::LimitExceeded { what: "layers", limit: 256, requested: 257 }),
        "{err:?}"
    );
    assert!(matches!(doc.add_group_layer("G", None), Err(SpriteError::LimitExceeded { what: "layers", .. })));
    assert!(matches!(doc.add_tilemap_layer("T", 8, 8, None), Err(SpriteError::LimitExceeded { what: "layers", .. })));
    assert!(matches!(doc.duplicate_layer(first), Err(SpriteError::LimitExceeded { what: "layers", .. })));
    assert_eq!(doc.layers().len(), 256);
}

#[test]
fn cel_byte_cap_is_enforced_on_add_frame() {
    assert_eq!(MAX_CEL_BYTES, 32 * 1024 * 1024);
    let mut doc = Document::new("Big", 1024, 1024, ColorMode::Rgba).unwrap();
    // A 1x1-tile map over 1024x1024 holds 1M tile references (8 MB) per frame, plus one 4-byte tile.
    doc.add_tilemap_layer("Map", 1, 1, None).unwrap();
    let grid_bytes = 1024 * 1024 * std::mem::size_of::<TileRef>() as u64;
    assert_eq!(grid_bytes, 8 * MB);
    assert_eq!(doc.cel_pixel_bytes(), grid_bytes + 4);
    doc.add_frame(100).unwrap();
    doc.add_frame(100).unwrap();
    let err = doc.add_frame(100).unwrap_err();
    assert!(
        matches!(err, SpriteError::LimitExceeded { what: "cel pixel bytes", limit, requested }
            if limit == MAX_CEL_BYTES && requested == 4 * grid_bytes + 4),
        "{err:?}"
    );
    assert!(matches!(doc.duplicate_frame(0), Err(SpriteError::LimitExceeded { what: "cel pixel bytes", .. })));
    assert_eq!(doc.frame_count(), 3);

    // Blank image cels cost nothing until drawn on; drawing past the cap is refused.
    let mut doc = Document::new("Big", 1024, 1024, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    for _ in 1..9 {
        doc.add_frame(100).unwrap();
    }
    for frame in 0..8 {
        doc.set_cel_pixel(layer, frame, 0, 0, red()).unwrap();
    }
    assert_eq!(doc.cel_pixel_bytes(), MAX_CEL_BYTES);
    let err = doc.set_cel_pixel(layer, 8, 0, 0, red()).unwrap_err();
    assert!(matches!(err, SpriteError::LimitExceeded { what: "cel pixel bytes", .. }), "{err:?}");
    assert!(matches!(doc.duplicate_frame(0), Err(SpriteError::LimitExceeded { what: "cel pixel bytes", .. })));
    let second = doc.add_image_layer("L", None).unwrap();
    assert!(matches!(
        doc.set_cel_pixel(second, 0, 0, 0, red()),
        Err(SpriteError::LimitExceeded { what: "cel pixel bytes", .. })
    ));
}

#[test]
fn blank_cels_hold_no_pixels() {
    let mut doc = Document::new("Sparse", 1024, 1024, ColorMode::Rgba).unwrap();
    let base = doc.active_layer_id;
    let mut layers = vec![base];
    for i in 0..3 {
        layers.push(doc.add_image_layer(format!("L{i}"), None).unwrap());
    }
    for _ in 0..3 {
        doc.add_frame(100).unwrap();
    }
    assert_eq!(doc.cel_pixel_bytes(), 0);
    assert!(matches!(doc.cel(layers[2], 3).unwrap().data, CelData::Empty));
    doc.set_cel_pixel(layers[1], 2, 5, 5, red()).unwrap();
    doc.set_cel_pixel(layers[3], 0, 6, 6, red()).unwrap();
    assert_eq!(doc.cel_pixel_bytes(), 2 * 4 * MB);
    assert_eq!(doc.composite_frame(2, false).get_pixel(5, 5), red());
    doc.clear_cel(layers[1], 2).unwrap();
    assert_eq!(doc.cel_pixel_bytes(), 4 * MB);
}

#[test]
fn sparse_aseprite_file_imports() {
    use sprite_core::codecs::aseprite::{decode_aseprite, encode_aseprite};
    let mut doc = Document::new("Sparse", 1024, 1024, ColorMode::Rgba).unwrap();
    let base = doc.active_layer_id;
    let top = doc.add_image_layer("Top", None).unwrap();
    for _ in 1..MAX_FRAMES {
        doc.add_frame(100).unwrap();
    }
    doc.set_cel_pixel(base, 0, 1, 1, red()).unwrap();
    doc.set_cel_pixel(top, 511, 2, 2, red()).unwrap();
    let decoded = decode_aseprite("sparse", &encode_aseprite(&doc).unwrap()).unwrap();
    assert_eq!(decoded.frame_count(), 512);
    assert_eq!(decoded.cel_pixel_bytes(), 2 * 4 * MB);
    assert_eq!(decoded.composite_frame(511, false).get_pixel(2, 2), red());
    assert_eq!(decoded.composite_frame(0, false).get_pixel(1, 1), red());
}

#[test]
fn tilemap_grids_are_shared_and_budgeted() {
    let mut doc = Document::new("Map", 256, 256, ColorMode::Rgba).unwrap();
    let (map, _) = doc.add_tilemap_layer("Map", 4, 4, None).unwrap();
    for _ in 1..8 {
        doc.add_frame(100).unwrap();
    }
    let grid_bytes = 64 * 64 * std::mem::size_of::<TileRef>() as u64;
    assert_eq!(doc.cel_pixel_bytes(), 8 * grid_bytes + 4 * 4 * 4);

    let copy = doc.clone();
    for frame in 0..8 {
        match (&doc.cel(map, frame).unwrap().data, &copy.cel(map, frame).unwrap().data) {
            (CelData::Tilemap(a), CelData::Tilemap(b)) => assert!(Arc::ptr_eq(a, b)),
            other => panic!("expected tilemap cels, got {other:?}"),
        }
    }

    let mut history = HistoryStack::default();
    history.record("Open", &doc);
    for i in 0..10 {
        doc.set_tilemap_cell(map, 3, i, 0, TileRef::new(0)).unwrap();
        doc.set_tilemap_cell(map, 3, i, 1, TileRef::new(1)).unwrap();
        history.record(format!("Tile {i}"), &doc);
    }
    // Ten older states, each retaining only its own version of frame 3's grid.
    assert_eq!(history.retained_bytes(), 10 * grid_bytes);
    let undone = history.undo().unwrap();
    assert_eq!(history.retained_bytes(), 10 * grid_bytes);
    assert_ne!(undone, doc);
}

#[test]
fn png_wider_than_buffer_cap_is_rejected() {
    use sprite_core::codecs::png_atlas::decode_png_canvas;
    let mut bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut bytes, 2049, 1);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&vec![0u8; 2049 * 4]).unwrap();
    }
    assert_eq!(
        decode_png_canvas(&bytes).unwrap_err(),
        SpriteError::LimitExceeded { what: "buffer dimension", limit: 2048, requested: 2049 }
    );
}

#[test]
fn png_grayscale_and_rgb_expand_in_place() {
    use sprite_core::codecs::png_atlas::decode_png_canvas;
    for (color, data, expected) in [
        (png::ColorType::Rgb, vec![10u8, 20, 30, 40, 50, 60], [[10u8, 20, 30, 255], [40, 50, 60, 255]]),
        (png::ColorType::Grayscale, vec![7u8, 9], [[7, 7, 7, 255], [9, 9, 9, 255]]),
        (png::ColorType::GrayscaleAlpha, vec![7u8, 1, 9, 2], [[7, 7, 7, 1], [9, 9, 9, 2]]),
    ] {
        let mut bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut bytes, 2, 1);
            enc.set_color(color);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&data).unwrap();
        }
        let canvas = decode_png_canvas(&bytes).unwrap();
        assert_eq!(canvas.raw_rgba(), expected.concat().as_slice(), "{color:?}");
    }
}

#[test]
fn gif_export_streams_many_frames() {
    use sprite_core::codecs::gif_codec::{decode_gif, encode_gif, GifExportOptions};
    let mut doc = Document::new("Gif", 64, 64, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    for _ in 1..MAX_FRAMES {
        doc.add_frame(20).unwrap();
    }
    for frame in 0..MAX_FRAMES {
        doc.set_cel_pixel(layer, frame, (frame % 64) as i32, (frame / 64) as i32, red()).unwrap();
    }
    let opts = GifExportOptions { scale: 2, repeat_infinite: true, tag_id: None };
    let bytes = encode_gif(&doc, &opts).unwrap();
    let back = decode_gif("gif", &bytes).unwrap();
    assert_eq!(back.frame_count(), MAX_FRAMES);
    assert_eq!((back.width(), back.height()), (128, 128));
    let frame = 70usize;
    let (x, y) = ((frame % 64) as i32, (frame / 64) as i32);
    let px = back.composite_frame(frame, false).get_pixel(2 * x + 1, 2 * y + 1);
    assert_eq!(px, red());
}

#[test]
fn history_default_budget_is_16_mb() {
    assert_eq!(MAX_HISTORY_BYTES, 16 * 1024 * 1024);
}

#[test]
fn linked_cels_count_once() {
    let mut doc = Document::new("Linked", 16, 16, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    doc.add_frame(100).unwrap();
    doc.add_frame(100).unwrap();
    draw_every_frame(&mut doc, layer);
    assert_eq!(doc.cel_pixel_bytes(), 3 * 16 * 16 * 4);
    doc.link_cels(layer, &[0, 1, 2]).unwrap();
    assert_eq!(doc.cel_pixel_bytes(), 16 * 16 * 4);
}

#[test]
fn resize_respects_caps() {
    let mut doc = Document::new("Resize", 64, 64, ColorMode::Rgba).unwrap();
    assert!(matches!(doc.resize_canvas(1025, 64, 0, 0), Err(SpriteError::InvalidDimensions { .. })));
    assert!(matches!(doc.resize_sprite_nearest(64, 2000), Err(SpriteError::InvalidDimensions { .. })));
    for _ in 1..8 {
        doc.add_frame(100).unwrap();
    }
    let first = doc.active_layer_id;
    let second = doc.add_image_layer("Second", None).unwrap();
    draw_every_frame(&mut doc, first);
    draw_every_frame(&mut doc, second);
    // 16 cels at 1024x1024 would be 64 MB.
    let err = doc.resize_canvas(1024, 1024, 0, 0).unwrap_err();
    assert!(matches!(err, SpriteError::LimitExceeded { what: "cel pixel bytes", .. }), "{err:?}");
    let err = doc.resize_sprite_nearest(1024, 1024).unwrap_err();
    assert!(matches!(err, SpriteError::LimitExceeded { what: "cel pixel bytes", .. }), "{err:?}");
    assert_eq!(doc.width(), 64);
}

fn ase_header(frames: u16, width: u16, height: u16) -> Vec<u8> {
    let mut header = vec![0u8; 128];
    header[0..4].copy_from_slice(&128u32.to_le_bytes());
    header[4..6].copy_from_slice(&0xA5E0u16.to_le_bytes());
    header[6..8].copy_from_slice(&frames.to_le_bytes());
    header[8..10].copy_from_slice(&width.to_le_bytes());
    header[10..12].copy_from_slice(&height.to_le_bytes());
    header[12..14].copy_from_slice(&32u16.to_le_bytes());
    header
}

#[test]
fn aseprite_decoder_enforces_caps_before_allocating() {
    use sprite_core::codecs::aseprite::{decode_aseprite, encode_aseprite};
    assert_eq!(
        decode_aseprite("wide", &ase_header(1, 1025, 16)).unwrap_err(),
        SpriteError::InvalidDimensions { width: 1025, height: 16 }
    );
    assert_eq!(
        decode_aseprite("long", &ase_header(513, 16, 16)).unwrap_err(),
        SpriteError::LimitExceeded { what: "frames", limit: 512, requested: 513 }
    );

    // 2 layers x 8 frames of 1024x512 is exactly 32 MB. Claiming a 1024x1024 canvas in the header
    // doubles every cel, so decoding must stop with a structured error.
    let mut doc = Document::new("Half", 1024, 512, ColorMode::Rgba).unwrap();
    let first = doc.active_layer_id;
    let second = doc.add_image_layer("Second", None).unwrap();
    for _ in 1..8 {
        doc.add_frame(100).unwrap();
    }
    draw_every_frame(&mut doc, first);
    draw_every_frame(&mut doc, second);
    assert_eq!(doc.cel_pixel_bytes(), MAX_CEL_BYTES);
    let mut bytes = encode_aseprite(&doc).unwrap();
    assert!(decode_aseprite("ok", &bytes).is_ok());
    bytes[10..12].copy_from_slice(&1024u16.to_le_bytes());
    let err = decode_aseprite("doubled", &bytes).unwrap_err();
    assert!(matches!(err, SpriteError::LimitExceeded { what: "cel pixel bytes", .. }), "{err:?}");
}

#[test]
fn png_import_caps_sprites_but_not_sheets() {
    use sprite_core::codecs::png_atlas::{decode_png_canvas, encode_png_canvas, import_png_document};
    let wide = encode_png_canvas(&CanvasBuffer::new(2048, 2).unwrap(), 1).unwrap();
    assert!(matches!(
        import_png_document("wide", &wide),
        Err(SpriteError::InvalidDimensions { width: 2048, height: 2 })
    ));
    assert_eq!(decode_png_canvas(&wide).unwrap().width(), 2048);
}

#[test]
fn project_format_is_unchanged_by_shared_buffers() {
    use sprite_core::codecs::project::{load_project_bytes, save_project_bytes};
    let mut doc = Document::new("Proj", 4, 4, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    doc.set_cel_pixel(layer, 0, 1, 2, red()).unwrap();
    // `Arc` serializes as its contents, so a cel image is the same JSON object as before.
    let json = serde_json::to_value(&doc).unwrap();
    let image = &json["layers"][0]["cels"][0]["data"]["Image"];
    assert_eq!(image["width"], 4);
    // Pixels are one base64 string (older saves used a number array, which still loads).
    let pixels = image["pixels"].as_str().expect("base64 pixels");
    use base64::Engine as _;
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(pixels).unwrap().len(), 64);
    let loaded = load_project_bytes(&save_project_bytes(&doc).unwrap()).unwrap();
    assert_eq!(loaded, doc);
}

#[test]
fn limit_errors_round_trip_through_serde() {
    let err = SpriteError::LimitExceeded { what: "frames", limit: 512, requested: 600 };
    let json = serde_json::to_string(&err).unwrap();
    let back: SpriteError = serde_json::from_str(&json).unwrap();
    assert_eq!(back, err);
}
