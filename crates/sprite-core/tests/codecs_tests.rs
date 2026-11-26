use sprite_core::{
    blend::BlendMode,
    canvas::CanvasBuffer,
    codecs::{
        aseprite::{decode_aseprite, encode_aseprite},
        gif_codec::{decode_gif, encode_gif, GifExportOptions},
        png_atlas::{
            decode_png_canvas, encode_png_canvas, encode_png_compact, export_spritesheet, import_spritesheet_grid,
            AtlasJsonFormat, AtlasLayout, SpritesheetExportOptions, SpritesheetImportOptions,
        },
        project::{load_project_bytes, save_project_bytes, save_project_chunks, PROJECT_CHUNK_BYTES},
        svg_codec::export_svg,
    },
    color::Rgba,
    document::{CelData, ColorMode, Document, PlaybackDirection, Slice, SliceKey},
    error::SpriteError,
    tilemap::TileRef,
};

#[test]
fn native_spritestudio_project_roundtrip() {
    let mut doc = Document::new("ProjectTest", 16, 16, ColorMode::Rgba).unwrap();
    let lid = doc.active_layer_id;
    doc.set_cel_pixel(lid, 0, 5, 6, Rgba::new(250, 100, 50, 255)).unwrap();
    doc.add_frame(140).unwrap();

    let bytes = save_project_bytes(&doc).expect("save project");
    let loaded = load_project_bytes(&bytes).expect("load project");
    assert_eq!(loaded.name, "ProjectTest");
    assert_eq!(loaded.frame_count(), 2);
    assert_eq!(loaded.frames()[1].duration_ms, 140);
    assert_eq!(
        loaded.composite_frame(0, false).get_pixel(5, 6),
        Rgba::new(250, 100, 50, 255)
    );
}

#[test]
fn aseprite_binary_full_feature_roundtrip_and_corrupt_rejection() {
    let mut doc = Document::new("Knight", 16, 16, ColorMode::Rgba).unwrap();
    let base_layer = doc.active_layer_id;
    doc.set_cel_pixel(base_layer, 0, 2, 3, Rgba::new(220, 40, 60, 255))
        .unwrap();

    // Add frame 1 & link base_layer frames 0 and 1
    doc.add_frame(150).unwrap();
    doc.link_cels(base_layer, &[0, 1]).unwrap();

    // Add a group with a Multiply child layer
    let group_id = doc.add_group_layer("FX Group", None).unwrap();
    let glow_id = doc.add_image_layer("Shadow", Some(group_id)).unwrap();
    doc.set_layer_blend_mode(glow_id, BlendMode::Multiply).unwrap();
    doc.set_layer_opacity(glow_id, 200).unwrap();
    doc.set_cel_pixel(glow_id, 1, 7, 7, Rgba::new(100, 150, 250, 255))
        .unwrap();

    // Add a tilemap layer
    let (tm_layer, ts_id) = doc.add_tilemap_layer("Platforms", 8, 8, None).unwrap();
    let mut tile = CanvasBuffer::new(8, 8).unwrap();
    tile.set_pixel(0, 0, Rgba::new(40, 220, 120, 255));
    let tid = doc.add_tile_to_tileset(ts_id, tile).unwrap();
    doc.set_tilemap_cell(tm_layer, 0, 1, 1, TileRef::new(tid)).unwrap();

    // Add Frame Tag & 9-patch Slice
    doc.add_frame_tag(
        "Walk",
        0,
        1,
        PlaybackDirection::PingPong,
        Rgba::new(255, 180, 0, 255),
    )
    .unwrap();
    doc.add_slice(Slice {
        id: 0,
        name: "Hitbox".into(),
        color: Rgba::new(0, 200, 255, 255),
        key: SliceKey {
            x: 2,
            y: 2,
            width: 12,
            height: 12,
            center: Some((2, 2, 8, 8)),
            pivot: Some((6, 11)),
        },
        key_frame: 0,
        later_keys: Vec::new(),
        user_data: Default::default(),
    })
    .unwrap();

    let ase_bytes = encode_aseprite(&doc).expect("encode .aseprite");
    // Verify magic word 0xA5E0 at bytes 4..6!
    assert_eq!(u16::from_le_bytes([ase_bytes[4], ase_bytes[5]]), 0xA5E0);

    let parsed = decode_aseprite("Knight.aseprite", &ase_bytes).expect("decode .aseprite");
    assert_eq!(parsed.width(), 16);
    assert_eq!(parsed.height(), 16);
    assert_eq!(parsed.frame_count(), 2);
    assert_eq!(parsed.frames()[1].duration_ms, 150);
    assert_eq!(parsed.tags().len(), 1);
    assert_eq!(parsed.tags()[0].name, "Walk");
    assert_eq!(parsed.tags()[0].direction, PlaybackDirection::PingPong);
    assert_eq!(parsed.slices().len(), 1);
    assert_eq!(parsed.slices()[0].key.center, Some((2, 2, 8, 8)));
    assert_eq!(parsed.slices()[0].key.pivot, Some((6, 11)));

    // Verify composite pixels match across frames (including linked cel & tilemap!)
    assert_eq!(
        parsed.composite_frame(0, false).get_pixel(2, 3),
        Rgba::new(220, 40, 60, 255)
    );
    assert_eq!(
        parsed.composite_frame(1, false).get_pixel(2, 3),
        Rgba::new(220, 40, 60, 255)
    );
    assert_eq!(
        parsed.composite_frame(0, false).get_pixel(8, 8),
        Rgba::new(40, 220, 120, 255)
    );

    // Review Focus #3: Truncated and corrupt inputs must fail gracefully without panics
    assert!(matches!(
        decode_aseprite("bad.ase", &[0x00, 0x01, 0x02]),
        Err(SpriteError::CodecError { .. })
    ));
    assert!(matches!(
        decode_aseprite("truncated.ase", &ase_bytes[..64]),
        Err(SpriteError::CodecError { .. })
    ));
}

#[test]
fn png_spritesheet_atlas_json_and_grid_import() {
    let mut doc = Document::new("Coin", 8, 8, ColorMode::Rgba).unwrap();
    let lid = doc.active_layer_id;
    doc.set_cel_pixel(lid, 0, 3, 3, Rgba::new(255, 215, 0, 255)).unwrap();
    doc.add_frame(80).unwrap();
    doc.set_cel_pixel(lid, 1, 4, 3, Rgba::new(255, 240, 100, 255)).unwrap();
    doc.add_frame_tag("Spin", 0, 1, PlaybackDirection::Forward, Rgba::WHITE).unwrap();

    // Single PNG upscale 2x
    let png_2x = encode_png_canvas(&doc.composite_frame(0, false), 2).unwrap();
    let decoded_2x = decode_png_canvas(&png_2x).unwrap();
    assert_eq!(decoded_2x.width(), 16);
    assert_eq!(decoded_2x.height(), 16);
    assert_eq!(decoded_2x.get_pixel(6, 6), Rgba::new(255, 215, 0, 255));

    // Spritesheet HorizontalStrip + JSON Hash
    let atlas = export_spritesheet(
        &doc,
        &SpritesheetExportOptions {
            layout: AtlasLayout::HorizontalStrip,
            json_format: AtlasJsonFormat::Hash,
            ..SpritesheetExportOptions::default()
        },
    )
    .unwrap();
    assert_eq!(atlas.width, 16);
    assert_eq!(atlas.height, 8);
    assert!(atlas.metadata_json.contains("\"Spin\""));

    // Import that horizontal strip back into a 2-frame 8x8 Document!
    let imported = import_spritesheet_grid(
        "CoinSheet",
        &atlas.png_bytes,
        &SpritesheetImportOptions {
            tile_width: 8,
            tile_height: 8,
            offset_x: 0,
            offset_y: 0,
            spacing_x: 0,
            spacing_y: 0,
            frame_duration_ms: 80,
            skip_empty_tiles: false,
            columns: None,
            rows: None,
            max_frames: None,
        },
    )
    .unwrap();
    assert_eq!(imported.frame_count(), 2);
    assert_eq!(
        imported.composite_frame(0, false).get_pixel(3, 3),
        Rgba::new(255, 215, 0, 255)
    );
    assert_eq!(
        imported.composite_frame(1, false).get_pixel(4, 3),
        Rgba::new(255, 240, 100, 255)
    );

    // Corrupt PNG rejected cleanly
    assert!(matches!(
        decode_png_canvas(b"not-a-png"),
        Err(SpriteError::CodecError { .. })
    ));
}

#[test]
fn animated_gif_roundtrip_and_svg_export() {
    let mut doc = Document::new("Blink", 6, 6, ColorMode::Rgba).unwrap();
    let lid = doc.active_layer_id;
    doc.set_cel_pixel(lid, 0, 1, 1, Rgba::new(255, 0, 128, 255)).unwrap();
    doc.add_frame(200).unwrap();
    doc.set_cel_pixel(lid, 1, 4, 4, Rgba::new(0, 255, 128, 255)).unwrap();

    let gif_bytes = encode_gif(
        &doc,
        &GifExportOptions {
            scale: 1,
            repeat_infinite: true,
            tag_id: None,
        },
    )
    .unwrap();
    assert!(gif_bytes.starts_with(b"GIF89a"));

    let gif_doc = decode_gif("Blink.gif", &gif_bytes).unwrap();
    assert_eq!(gif_doc.width(), 6);
    assert_eq!(gif_doc.height(), 6);
    assert_eq!(gif_doc.frame_count(), 2);
    assert_eq!(gif_doc.frames()[1].duration_ms, 200);
    assert!(gif_doc.composite_frame(0, false).get_pixel(1, 1).a > 0);
    assert!(gif_doc.composite_frame(1, false).get_pixel(4, 4).a > 0);

    // Corrupt GIF rejected cleanly
    assert!(matches!(
        decode_gif("bad.gif", b"GIF89a\x00"),
        Err(SpriteError::CodecError { .. })
    ));

    // SVG RLE export
    let svg = export_svg(&doc.composite_frame(0, false), 4);
    assert!(svg.starts_with("<svg"));
    assert!(svg.contains("shape-rendering=\"crispEdges\""));
    assert!(svg.contains("#FF0080"));
}

#[test]
fn project_deserialization_validates_invariants_and_rejects_cycles() {
    let mut doc = Document::new("Safe", 4, 4, ColorMode::Rgba).unwrap();
    let g1 = doc.add_group_layer("G1", None).unwrap();
    let g2 = doc.add_group_layer("G2", Some(g1)).unwrap();

    // Craft tampered .spritestudio payload where G1 -> G2 -> G1 cycle exists
    let saved = save_project_bytes(&doc).unwrap();
    let header_len = b"SPST\x01".len();
    let mut decoder = flate2::read::ZlibDecoder::new(&saved[header_len..]);
    let mut json_str = String::new();
    std::io::Read::read_to_string(&mut decoder, &mut json_str).unwrap();

    let mut json_val: serde_json::Value = serde_json::from_str(&json_str).unwrap();
    for layer in json_val["layers"].as_array_mut().unwrap() {
        if layer["id"] == g1 {
            layer["parent_id"] = serde_json::json!(g2);
        }
    }
    let tampered_json = serde_json::to_vec(&json_val).unwrap();
    let mut enc = flate2::write::ZlibEncoder::new(b"SPST\x01".to_vec(), flate2::Compression::fast());
    std::io::Write::write_all(&mut enc, &tampered_json).unwrap();
    let tampered = enc.finish().unwrap();

    assert!(load_project_bytes(&tampered).is_err());
}

#[test]
fn multi_frame_large_gif_quantization_succeeds_beyond_4096_sample_columns() {
    // 128 x 128 x 300 frames = 4,915,200 total pixels (> 4096 * 1024 = 4,194,304)
    let mut doc = Document::new("LargeAnim", 128, 128, ColorMode::Rgba).unwrap();
    let lid = doc.active_layer_id;
    doc.set_cel_pixel(lid, 0, 10, 10, Rgba::new(240, 80, 40, 255)).unwrap();
    for i in 1..12i32 {
        let f = doc.add_frame(60).unwrap();
        doc.set_cel_pixel(
            lid,
            f,
            i * 5,
            i * 5,
            Rgba::new((i * 20) as u8, 120, 220, 255),
        )
        .unwrap();
    }
    // Scale 4 => 512 x 512 x 12 = 3,145,728 pixels; scale 5 => 640 x 640 x 12 = 4,915,200 pixels!
    let gif_bytes = encode_gif(
        &doc,
        &GifExportOptions {
            scale: 5,
            repeat_infinite: true,
            tag_id: None,
        },
    )
    .expect("large multi-frame GIF export must succeed via strided quantization");
    assert!(gif_bytes.starts_with(b"GIF89a"));
}

#[test]
fn linked_cels_fixture_decodes_frames_1_to_3_as_linked_cels() {
    let bytes = include_bytes!("fixtures/aseprite/linked_cels.aseprite");
    let doc = sprite_core::codecs::aseprite::decode_aseprite("linked", bytes).unwrap();
    assert_eq!(doc.frame_count(), 4);
    let base = &doc.layers()[0];
    assert!(matches!(base.cels[0].data, CelData::Image(_)));
    for frame in 1..=3 {
        assert!(
            matches!(base.cels[frame].data, CelData::Linked { source_frame: 0 }),
            "frame {frame}: {:?}",
            base.cels[frame].data
        );
    }
}

#[test]
fn group_opacity_and_blend_mode_with_header_flag_2_warn_and_are_ignored() {
    let mut doc = Document::new("Groups", 4, 4, ColorMode::Rgba).unwrap();
    let group = doc.add_group_layer("GroupUnderTest", None).unwrap();
    let child = doc.add_image_layer("child", Some(group)).unwrap();
    doc.set_cel_pixel(child, 0, 0, 0, Rgba::new(10, 20, 30, 255)).unwrap();
    doc.group_blend_valid = true;
    let mut bytes = encode_aseprite(&doc).unwrap();

    // Layer chunk: ... blend mode (u16), opacity (u8), 3 reserved bytes, name length (u16), name.
    let name = b"GroupUnderTest";
    let name_at = bytes.windows(name.len()).position(|w| w == name).unwrap();
    let opacity_at = name_at - 2 - 3 - 1;
    assert_eq!(bytes[opacity_at], 255, "flag 2 files store opaque groups");
    bytes[opacity_at] = 128;
    bytes[opacity_at - 2] = 1; // Multiply

    let (decoded, warnings) =
        sprite_core::codecs::aseprite::decode_aseprite_with_warnings("groups", &bytes).unwrap();
    let g = decoded.layers().iter().find(|l| l.name == "GroupUnderTest").unwrap();
    assert_eq!((g.opacity, g.blend_mode), (255, BlendMode::Normal));
    assert!(
        warnings.iter().any(|w| w.contains("GroupUnderTest") && w.contains("ignored")),
        "{warnings:?}"
    );
    assert_eq!(decoded.composite_frame(0, false).get_pixel(0, 0), Rgba::new(10, 20, 30, 255));
}

#[test]
fn gif_output_stops_at_the_byte_limit() {
    use sprite_core::{codecs::gif_codec::encode_gif_frames, error::LIMIT_EXPORT_BYTES};
    let mut doc = Document::new("g", 64, 64, ColorMode::Rgba).unwrap();
    let layer = doc.layers()[0].id;
    for i in 0..64 {
        doc.set_cel_pixel(layer, 0, i, (i * 7) % 64, Rgba::new(i as u8 * 4, 255 - i as u8, 9, 255)).unwrap();
    }
    let full = encode_gif_frames(&doc, &[0, 0, 0], 2, true, u64::MAX).unwrap();
    let err = encode_gif_frames(&doc, &[0, 0, 0], 2, true, full.len() as u64 - 1).unwrap_err();
    assert!(matches!(err, SpriteError::LimitExceeded { what, .. } if what == LIMIT_EXPORT_BYTES), "{err:?}");
    assert_eq!(encode_gif_frames(&doc, &[0, 0, 0], 2, true, full.len() as u64).unwrap(), full);
}

#[test]
fn project_at_the_pixel_cap_roundtrips() {
    // 8 frames of 1024x1024 noise is the whole 32 MB cel budget. As JSON number arrays this
    // passed the 64 MiB load limit, so a sprite that could be saved could not be loaded again.
    let mut doc = Document::new("Big", 1024, 1024, ColorMode::Rgba).unwrap();
    let lid = doc.active_layer_id;
    for _ in 1..8 {
        doc.add_frame(100).unwrap();
    }
    let mut seed: u32 = 7;
    for frame in 0..8 {
        let mut pixels = vec![0u8; 1024 * 1024 * 4];
        for byte in pixels.iter_mut() {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            *byte = (seed >> 16) as u8;
        }
        let image = CanvasBuffer::from_rgba_vec(1024, 1024, pixels).unwrap();
        doc.set_cel_image(lid, frame, std::sync::Arc::new(image)).unwrap();
    }
    let bytes = save_project_bytes(&doc).expect("save project");
    let loaded = load_project_bytes(&bytes).expect("load project");
    assert_eq!(save_project_bytes(&loaded).unwrap(), bytes);
    assert_eq!(loaded.composite_frame(7, false), doc.composite_frame(7, false));

    // The chunked save holds the same bytes in pieces of exactly 1 MiB (the last one shorter).
    let chunks = save_project_chunks(&doc).expect("save project chunks");
    assert!(chunks.len() > 1);
    let (last, full) = chunks.split_last().unwrap();
    assert!(full.iter().all(|c| c.len() == PROJECT_CHUNK_BYTES));
    assert!(!last.is_empty() && last.len() <= PROJECT_CHUNK_BYTES);
    assert_eq!(chunks.concat(), bytes);
}

#[test]
fn small_project_saves_as_one_chunk() {
    let doc = Document::new("Small", 4, 4, ColorMode::Rgba).unwrap();
    let chunks = save_project_chunks(&doc).unwrap();
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0], save_project_bytes(&doc).unwrap());
    assert!(chunks[0].starts_with(b"SPST\x01"));
}

#[test]
fn project_over_the_decompressed_limit_is_refused_while_streaming() {
    // Valid JSON whitespace past 64 MiB: the streaming parser would keep reading, so only the
    // byte limit stops it, and the error must name that limit.
    let mut enc = flate2::write::ZlibEncoder::new(b"SPST\x01".to_vec(), flate2::Compression::fast());
    let spaces = vec![b' '; 1024 * 1024];
    for _ in 0..65 {
        std::io::Write::write_all(&mut enc, &spaces).unwrap();
    }
    std::io::Write::write_all(&mut enc, b"{}").unwrap();
    let err = load_project_bytes(&enc.finish().unwrap()).unwrap_err();
    assert!(
        matches!(&err, SpriteError::CodecError { message, .. } if message.contains("exceeds maximum decompressed size (64 MiB)")),
        "{err:?}"
    );

    // Just under the limit, the same padding parses (and fails only as an invalid document).
    let mut enc = flate2::write::ZlibEncoder::new(b"SPST\x01".to_vec(), flate2::Compression::fast());
    for _ in 0..63 {
        std::io::Write::write_all(&mut enc, &spaces).unwrap();
    }
    std::io::Write::write_all(&mut enc, b"{}").unwrap();
    let err = load_project_bytes(&enc.finish().unwrap()).unwrap_err();
    assert!(matches!(&err, SpriteError::CodecError { message, .. } if message.contains("Invalid project JSON")), "{err:?}");
}

#[test]
fn project_with_pixel_arrays_from_older_saves_still_loads() {
    let mut doc = Document::new("Legacy", 2, 2, ColorMode::Rgba).unwrap();
    let lid = doc.active_layer_id;
    doc.set_cel_pixel(lid, 0, 1, 1, Rgba::new(10, 20, 30, 255)).unwrap();
    let saved = save_project_bytes(&doc).unwrap();
    let header_len = b"SPST\x01".len();
    let mut decoder = flate2::read::ZlibDecoder::new(&saved[header_len..]);
    let mut json_str = String::new();
    std::io::Read::read_to_string(&mut decoder, &mut json_str).unwrap();
    assert!(!json_str.contains("\"pixels\":["), "pixels are saved as base64");

    // Rewrite every base64 pixel string as the number array older saves used.
    fn to_arrays(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, child) in map.iter_mut() {
                    if key == "pixels" {
                        if let serde_json::Value::String(text) = child {
                            use base64::Engine as _;
                            let bytes = base64::engine::general_purpose::STANDARD.decode(text.as_bytes()).unwrap();
                            *child = serde_json::json!(bytes);
                            continue;
                        }
                    }
                    to_arrays(child);
                }
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(to_arrays),
            _ => {}
        }
    }
    let mut json_val: serde_json::Value = serde_json::from_str(&json_str).unwrap();
    to_arrays(&mut json_val);
    let legacy = serde_json::to_string(&json_val).unwrap();
    assert!(legacy.contains("\"pixels\":["));
    let mut enc = flate2::write::ZlibEncoder::new(b"SPST\x01".to_vec(), flate2::Compression::fast());
    std::io::Write::write_all(&mut enc, legacy.as_bytes()).unwrap();
    let loaded = load_project_bytes(&enc.finish().unwrap()).expect("load legacy project");
    assert_eq!(loaded.composite_frame(0, false).get_pixel(1, 1), Rgba::new(10, 20, 30, 255));
}

#[test]
fn compact_png_decodes_to_the_same_pixels() {
    // Few colors (with translucent and transparent ones): written as an indexed PNG.
    let mut few = CanvasBuffer::new(40, 24).unwrap();
    for y in 0..24 {
        for x in 0..40 {
            let c = match (x / 8 + y / 8) % 4 {
                0 => Rgba::TRANSPARENT,
                1 => Rgba::new(255, 0, 0, 255),
                2 => Rgba::new(0, 128, 255, 100),
                _ => Rgba::new(10, 20, 30, 255),
            };
            few.set_pixel(x, y, c);
        }
    }
    let png = encode_png_compact(&few).unwrap();
    assert_eq!(png[25], 3, "color type should be indexed");
    assert_eq!(decode_png_canvas(&png).unwrap().raw_rgba(), few.raw_rgba());
    assert!(png.len() < encode_png_canvas(&few, 1).unwrap().len());

    // Exactly 256 colors stays indexed; 257 falls back to RGBA. Both decode exactly.
    for (count, color_type) in [(256u32, 3u8), (257, 6)] {
        let mut many = CanvasBuffer::new(count, 2).unwrap();
        for x in 0..count {
            many.set_pixel(x as i32, 0, Rgba::new((x % 256) as u8, (x / 256) as u8, 7, 255));
            many.set_pixel(x as i32, 1, Rgba::new((x % 256) as u8, (x / 256) as u8, 7, 255));
        }
        let png = encode_png_compact(&many).unwrap();
        assert_eq!(png[25], color_type, "{count} colors");
        assert_eq!(decode_png_canvas(&png).unwrap().raw_rgba(), many.raw_rgba(), "{count} colors");
    }

    // A fully transparent canvas.
    let blank = CanvasBuffer::new(3, 3).unwrap();
    assert_eq!(decode_png_canvas(&encode_png_compact(&blank).unwrap()).unwrap().raw_rgba(), blank.raw_rgba());
}

#[test]
fn svg_is_measured_exactly_before_it_is_built() {
    let mut canvas = CanvasBuffer::new(37, 11).unwrap();
    let mut seed = 5u32;
    for y in 0..11 {
        for x in 0..37 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let a = [0u8, 128, 255, 255][(seed >> 20) as usize % 4];
            canvas.set_pixel(x, y, Rgba::new((seed >> 8) as u8 & 0xf0, 7, 200, a));
        }
    }
    for scale in [1, 3] {
        let svg = export_svg(&canvas, scale);
        assert_eq!(sprite_core::codecs::svg_codec::svg_len(&canvas, scale), svg.len());
        assert_eq!(svg.capacity(), svg.len(), "allocated once at its exact size");
        assert!(svg.ends_with("</svg>\n"));
    }
}
