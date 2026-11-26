use sprite_core::{
    blend::{blend_pixel, BlendMode},
    canvas::CanvasBuffer,
    color::Rgba,
    document::{
        CelData, ColorMode, Document, PlaybackDirection, ReferenceImage, Slice, SliceKey,
        TintMode,
    },
    error::SpriteError,
    palette::{Palette, PaletteFormat, PaletteSortBy},
    tilemap::TileRef,
};

#[test]
fn rejects_zero_and_oversized_dimensions() {
    assert!(matches!(
        Document::new("BadZero", 0, 16, ColorMode::Rgba),
        Err(SpriteError::InvalidDimensions { width: 0, height: 16 })
    ));
    assert!(matches!(
        Document::new("BadHuge", 4097, 16, ColorMode::Rgba),
        Err(SpriteError::InvalidDimensions {
            width: 4097,
            height: 16
        })
    ));
}

#[test]
fn color_hsv_hex_harmonies_and_shading_ramp() {
    let coral = Rgba::from_hex("#FF6B4A").expect("valid hex");
    assert_eq!(coral, Rgba::new(255, 107, 74, 255));
    assert_eq!(coral.to_hex(false), "#FF6B4A");

    let hsv = coral.to_hsv();
    let roundtrip = Rgba::from_hsv(hsv.0, hsv.1, hsv.2, coral.a);
    assert!((roundtrip.r as i16 - coral.r as i16).abs() <= 2);
    assert!((roundtrip.g as i16 - coral.g as i16).abs() <= 2);
    assert!((roundtrip.b as i16 - coral.b as i16).abs() <= 2);

    let comp = coral.complementary();
    assert_ne!(comp, coral);

    let ramp = coral.pixel_art_shading_ramp(5);
    assert_eq!(ramp.len(), 5);
    // Shadows are darker than highlights
    assert!(ramp[0].luminance() < ramp[4].luminance());
}

#[test]
fn palette_presets_formats_ramp_sort_and_quantize() {
    let pico = Palette::preset("pico-8").expect("pico-8 preset exists");
    assert_eq!(pico.len(), 16);

    let endesga = Palette::preset("endesga-32").expect("endesga-32 preset exists");
    assert_eq!(endesga.len(), 32);

    // GPL roundtrip
    let gpl = pico.export_text(PaletteFormat::Gpl);
    let parsed_gpl = Palette::import_text(&gpl, PaletteFormat::Gpl).expect("parse gpl");
    assert_eq!(parsed_gpl.colors(), pico.colors());

    // JASC-PAL roundtrip
    let pal = pico.export_text(PaletteFormat::JascPal);
    let parsed_pal = Palette::import_text(&pal, PaletteFormat::JascPal).expect("parse jasc pal");
    assert_eq!(parsed_pal.colors(), pico.colors());

    // HEX roundtrip
    let hex_txt = pico.export_text(PaletteFormat::Hex);
    let parsed_hex = Palette::import_text(&hex_txt, PaletteFormat::Hex).expect("parse hex");
    assert_eq!(parsed_hex.colors(), pico.colors());

    // Ramp interpolation
    let mut ramp_pal = Palette::from_colors("Ramp", vec![Rgba::BLACK, Rgba::BLACK, Rgba::BLACK, Rgba::BLACK, Rgba::WHITE]);
    ramp_pal.generate_ramp(0, 4).expect("valid ramp");
    assert!(ramp_pal.get(2).unwrap().r > 100 && ramp_pal.get(2).unwrap().r < 156);

    // Sort by luminance
    let mut unsorted = Palette::from_colors("Unsorted", vec![Rgba::WHITE, Rgba::BLACK, Rgba::new(128, 128, 128, 255)]);
    unsorted.sort(PaletteSortBy::Luminance);
    assert_eq!(unsorted.get(0), Some(Rgba::BLACK));
    assert_eq!(unsorted.get(2), Some(Rgba::WHITE));

    // Quantize from canvas
    let mut buf = CanvasBuffer::new(8, 8).unwrap();
    for y in 0..8 {
        for x in 0..8 {
            buf.set_pixel(x, y, Rgba::new((x * 32) as u8, (y * 32) as u8, 120, 255));
        }
    }
    let quantized = Palette::quantize_from_canvas(&buf, 8);
    assert!(quantized.len() <= 8 && !quantized.is_empty());
}

#[test]
fn canvas_clipping_wrapping_flips_and_rotations() {
    let mut buf = CanvasBuffer::new(4, 4).unwrap();
    // Negative out-of-bounds must clip safely in normal mode
    buf.set_pixel(-3, -3, Rgba::new(255, 0, 0, 255));
    assert_eq!(buf.get_pixel(0, 0), Rgba::TRANSPARENT);

    // Euclidean wrapped pixel set at (-1, -1) lands on (3, 3)
    buf.set_pixel_wrapped(-1, -1, true, true, Rgba::new(0, 255, 0, 255));
    assert_eq!(buf.get_pixel(3, 3), Rgba::new(0, 255, 0, 255));

    buf.set_pixel(0, 0, Rgba::new(10, 20, 30, 255));
    buf.flip_horizontal();
    assert_eq!(buf.get_pixel(3, 0), Rgba::new(10, 20, 30, 255));

    buf.rotate_90_cw();
    assert_eq!(buf.get_pixel(3, 3), Rgba::new(10, 20, 30, 255));
}

#[test]
fn all_19_blend_modes_composite_valid_rgba() {
    let dst = Rgba::new(180, 90, 60, 220);
    let src = Rgba::new(60, 150, 220, 200);
    for mode in BlendMode::ALL {
        let out = blend_pixel(dst, src, mode, 255);
        assert!(out.a >= dst.a, "blend mode {:?} dropped alpha unexpectedly", mode);
    }
    // Multiply darkens opaque colors
    let mult = blend_pixel(Rgba::new(200, 200, 200, 255), Rgba::new(128, 128, 128, 255), BlendMode::Multiply, 255);
    assert!(mult.r < 200 && mult.r > 90);
    // Addition brightens opaque colors
    let add = blend_pixel(Rgba::new(200, 100, 50, 255), Rgba::new(100, 100, 100, 255), BlendMode::Addition, 255);
    assert_eq!(add, Rgba::new(255, 200, 150, 255));
}

#[test]
fn document_groups_z_index_linked_cels_promotion_and_tags() {
    let mut doc = Document::new("Hero", 8, 8, ColorMode::Rgba).unwrap();
    let base_layer = doc.layers()[0].id;

    // Paint pixel at (2, 2) on frame 0
    doc.set_cel_pixel(base_layer, 0, 2, 2, Rgba::new(255, 0, 0, 255)).unwrap();

    // Add frame 1 and frame 2 linked to frame 0
    doc.add_frame(100).unwrap();
    doc.add_frame(120).unwrap();
    doc.link_cels(base_layer, &[0, 1, 2]).unwrap();

    // Mutating frame 2 mutates frame 0 and frame 1 because they are linked!
    doc.set_cel_pixel(base_layer, 2, 3, 3, Rgba::new(0, 255, 0, 255)).unwrap();
    let f0 = doc.composite_frame(0, false);
    let f1 = doc.composite_frame(1, false);
    assert_eq!(f0.get_pixel(3, 3), Rgba::new(0, 255, 0, 255));
    assert_eq!(f1.get_pixel(3, 3), Rgba::new(0, 255, 0, 255));

    // Review Focus #2: Delete source frame 0! Frame 1 (now index 0) MUST inherit the buffer,
    // and Frame 2 (now index 1) MUST remain linked to new frame 0 without losing pixels!
    doc.delete_frame(0).unwrap();
    assert_eq!(doc.frame_count(), 2);
    let post_delete_f0 = doc.composite_frame(0, false);
    let post_delete_f1 = doc.composite_frame(1, false);
    assert_eq!(post_delete_f0.get_pixel(2, 2), Rgba::new(255, 0, 0, 255));
    assert_eq!(post_delete_f1.get_pixel(3, 3), Rgba::new(0, 255, 0, 255));
    assert!(matches!(doc.cel(base_layer, 0).unwrap().data, CelData::Image(_)));
    assert!(matches!(
        doc.cel(base_layer, 1).unwrap().data,
        CelData::Linked { source_frame: 0 }
    ));

    // Group layer hierarchy: hiding group hides child layer
    let group_id = doc.add_group_layer("ArmorGroup", None).unwrap();
    let child_id = doc.add_image_layer("Helmet", Some(group_id)).unwrap();
    doc.set_cel_pixel(child_id, 0, 0, 0, Rgba::new(0, 0, 255, 255)).unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(0, 0), Rgba::new(0, 0, 255, 255));

    doc.set_layer_visible(group_id, false).unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(0, 0), Rgba::TRANSPARENT);

    // Frame tags & PingPong playback sequence
    doc.add_frame(100).unwrap(); // now 3 frames: 0, 1, 2
    let tag_id = doc.add_frame_tag("Idle", 0, 2, PlaybackDirection::PingPong, Rgba::new(100, 200, 255, 255)).unwrap();
    let seq = doc.playback_sequence(Some(tag_id)).unwrap();
    assert_eq!(seq, vec![0, 1, 2, 1]);

    // Slices (9-slice + pivot)
    let slice_id = doc.add_slice(Slice {
        id: 0,
        name: "Button".into(),
        color: Rgba::new(255, 200, 0, 255),
        key: SliceKey {
            x: 1,
            y: 1,
            width: 6,
            height: 6,
            center: Some((2, 2, 2, 2)),
            pivot: Some((3, 3)),
        },
        key_frame: 0,
        later_keys: Vec::new(),
        user_data: Default::default(),
    })
    .unwrap();
    assert_eq!(doc.slices().len(), 1);
    assert_eq!(doc.slices()[0].id, slice_id);
}

#[test]
fn tilemap_layer_and_onion_skin_compositing() {
    let mut doc = Document::new("Level", 8, 8, ColorMode::Rgba).unwrap();
    // Clear initial layer visibility to isolate tilemap test
    let bg_id = doc.layers()[0].id;
    doc.set_layer_visible(bg_id, false).unwrap();

    let (tilemap_layer_id, tileset_id) = doc.add_tilemap_layer("Ground", 4, 4, None).unwrap();
    let mut tile_buf = CanvasBuffer::new(4, 4).unwrap();
    tile_buf.set_pixel(0, 0, Rgba::new(250, 120, 30, 255));
    let tile_idx = doc.add_tile_to_tileset(tileset_id, tile_buf).unwrap();
    assert_eq!(tile_idx, 1); // 0 is empty tile

    // Place normal tile at grid (0, 0) and X-flipped tile at grid (1, 0)
    doc.set_tilemap_cell(tilemap_layer_id, 0, 0, 0, TileRef::new(tile_idx)).unwrap();
    doc.set_tilemap_cell(
        tilemap_layer_id,
        0,
        1,
        0,
        TileRef {
            index: tile_idx,
            flip_x: true,
            flip_y: false,
            flip_diag: false,
        },
    )
    .unwrap();

    let comp = doc.composite_frame(0, false);
    assert_eq!(comp.get_pixel(0, 0), Rgba::new(250, 120, 30, 255));
    // Flipped X in 4x4 tile places (0,0) at local x=3 => canvas x = 4 + 3 = 7!
    assert_eq!(comp.get_pixel(7, 0), Rgba::new(250, 120, 30, 255));

    // Onion skinning test across 2 frames
    doc.set_layer_visible(bg_id, true).unwrap();
    doc.set_cel_pixel(bg_id, 0, 1, 1, Rgba::new(255, 255, 255, 255)).unwrap();
    doc.add_frame(100).unwrap();
    doc.set_onion_skin(true, 1, 1, 128, TintMode::RedBlue, false);
    let with_onion = doc.composite_frame(1, true);
    let px = with_onion.get_pixel(1, 1);
    assert!(px.a > 0 && px.r > px.b, "prev frame onion skin should tint red: {:?}", px);

    // Reference layer renders only when include_guides/reference is active
    let mut ref_buf = CanvasBuffer::new(8, 8).unwrap();
    ref_buf.set_pixel(5, 5, Rgba::new(10, 200, 10, 255));
    let ref_id = doc.add_reference_layer("Sketch", ReferenceImage { buffer: ref_buf }).unwrap();
    assert!(ref_id > 0);
    assert_eq!(doc.composite_frame(1, true).get_pixel(5, 5).g, 200);
    assert_eq!(doc.composite_frame(1, false).get_pixel(5, 5), Rgba::TRANSPARENT);
}

fn slice_key(x: i32, size: u32) -> SliceKey {
    SliceKey {
        x,
        y: 0,
        width: size,
        height: size,
        center: None,
        pivot: None,
    }
}

fn keyed_slice(later_keys: Vec<(usize, SliceKey)>) -> Slice {
    Slice {
        id: 0,
        name: "keyed".into(),
        color: Rgba::new(1, 2, 3, 255),
        key: slice_key(0, 4),
        key_frame: 0,
        later_keys,
        user_data: Default::default(),
    }
}

fn three_frame_doc() -> Document {
    let mut doc = Document::new("Keys", 8, 8, ColorMode::Rgba).unwrap();
    doc.add_frame(100).unwrap();
    doc.add_frame(100).unwrap();
    doc
}

#[test]
fn resize_keeps_hidden_slice_keys_hidden() {
    let mut doc = three_frame_doc();
    doc.add_slice(keyed_slice(vec![
        (1, slice_key(2, 0)),
        (2, slice_key(2, 3)),
    ]))
    .unwrap();
    doc.resize_sprite_nearest(16, 16).unwrap();
    let s = &doc.slices()[0];
    assert_eq!((s.key.width, s.key.height), (8, 8));
    assert_eq!(
        (s.later_keys[0].1.width, s.later_keys[0].1.height),
        (0, 0),
        "hidden key must stay hidden"
    );
    assert_eq!((s.later_keys[1].1.width, s.later_keys[1].1.height), (6, 6));
    // Shrinking keeps nonzero sizes at least 1.
    doc.resize_sprite_nearest(1, 1).unwrap();
    let s = &doc.slices()[0];
    assert_eq!(s.later_keys[0].1.width, 0);
    assert_eq!(s.later_keys[1].1.width, 1);
    doc.resize_canvas(4, 4, 1, 1).unwrap();
    assert_eq!(doc.slices()[0].later_keys[0].1.width, 0);
}

#[test]
fn add_and_update_slice_reject_bad_keyframes() {
    let mut doc = three_frame_doc();
    assert_eq!(
        doc.add_slice(keyed_slice(vec![(3, slice_key(0, 1))])),
        Err(SpriteError::FrameOutOfRange { frame: 3, total: 3 })
    );
    assert!(matches!(
        doc.add_slice(keyed_slice(vec![
            (2, slice_key(0, 1)),
            (1, slice_key(0, 1))
        ])),
        Err(SpriteError::InvalidArgument { .. })
    ));
    assert!(matches!(
        doc.add_slice(keyed_slice(vec![(0, slice_key(0, 1))])),
        Err(SpriteError::InvalidArgument { .. })
    ));
    let mut late = keyed_slice(Vec::new());
    late.key_frame = 5;
    assert_eq!(
        doc.add_slice(late),
        Err(SpriteError::FrameOutOfRange { frame: 5, total: 3 })
    );
    assert!(doc.slices().is_empty());

    let id = doc
        .add_slice(keyed_slice(vec![(2, slice_key(1, 1))]))
        .unwrap();
    let mut changed = doc.slices()[0].clone();
    changed.later_keys = vec![(9, slice_key(1, 1))];
    assert_eq!(
        doc.update_slice(changed),
        Err(SpriteError::FrameOutOfRange { frame: 9, total: 3 })
    );
    assert_eq!(doc.slices()[0].id, id);
    assert_eq!(doc.slices()[0].later_keys[0].0, 2);
}

#[test]
fn frame_edits_keep_slice_keyframes_valid() {
    let mut doc = three_frame_doc();
    doc.add_slice(keyed_slice(vec![
        (1, slice_key(1, 2)),
        (2, slice_key(2, 2)),
    ]))
    .unwrap();
    // Duplicating frame 0 inserts at 1: the keys at 1 and 2 move to 2 and 3.
    doc.duplicate_frame(0).unwrap();
    let frames: Vec<usize> = doc.slices()[0].later_keys.iter().map(|(f, _)| *f).collect();
    assert_eq!(frames, vec![2, 3]);
    assert_eq!(doc.slices()[0].key_at(1).map(|k| k.x), Some(0));
    // Deleting frame 2 moves the frame 3 key onto frame 2, replacing the deleted key.
    doc.delete_frame(2).unwrap();
    let keys: Vec<(usize, i32)> = doc.slices()[0]
        .later_keys
        .iter()
        .map(|(f, k)| (*f, k.x))
        .collect();
    assert_eq!(keys, vec![(2, 2)]);
    doc.delete_frame(2).unwrap();
    doc.delete_frame(1).unwrap();
    assert_eq!(doc.frame_count(), 1);
    assert!(doc.slices()[0].validate_keys(1).is_ok());
    assert!(doc.validate().is_ok());
}

#[test]
fn deleting_the_only_frame_of_a_slice_removes_it() {
    let mut doc = three_frame_doc();
    let mut late = keyed_slice(Vec::new());
    late.key_frame = 2;
    doc.add_slice(late).unwrap();
    doc.add_slice(keyed_slice(Vec::new())).unwrap();
    doc.delete_frame(2).unwrap();
    assert_eq!(doc.slices().len(), 1);
    assert_eq!(doc.slices()[0].key_frame, 0);
}

#[test]
fn normal_blend_truncates_toward_zero_like_aseprite() {
    // Pixel (1, 0) of the blend_normal fixture, as rendered by Aseprite 1.3.18.
    let out = blend_pixel(
        Rgba::new(24, 8, 231, 255),
        Rgba::new(255, 80, 0, 76),
        BlendMode::Normal,
        255,
    );
    assert_eq!(out, Rgba::new(92, 29, 163, 255));
}

#[test]
fn separable_blend_uses_mul_un8_rounding() {
    // Pixel (1, 0) of the blend_multiply fixture, as rendered by Aseprite 1.3.18.
    let out = blend_pixel(
        Rgba::new(24, 8, 231, 255),
        Rgba::new(255, 80, 0, 76),
        BlendMode::Multiply,
        255,
    );
    assert_eq!(out, Rgba::new(24, 7, 163, 255));
}

#[test]
fn non_separable_blend_truncates_unit_results() {
    // Pixel (1, 0) of the blend_luminosity fixture, as rendered by Aseprite 1.3.18.
    let out = blend_pixel(
        Rgba::new(24, 8, 231, 255),
        Rgba::new(255, 80, 0, 76),
        BlendMode::Luminosity,
        255,
    );
    assert_eq!(out, Rgba::new(50, 36, 238, 255));
}

#[test]
fn decoded_group_children_render_although_aseprite_stores_group_opacity_zero() {
    let bytes = include_bytes!("fixtures/aseprite/groups_nested.aseprite");
    let doc = sprite_core::codecs::aseprite::decode_aseprite("groups", bytes).unwrap();
    for group in doc.layers().iter().filter(|l| l.kind == sprite_core::document::LayerKind::Group) {
        assert_eq!(group.opacity, 255, "group {}", group.name);
        assert_eq!(group.blend_mode, BlendMode::Normal, "group {}", group.name);
    }
    // Aseprite 1.3.18 renders layer "b" (inside group "inner") over "a" and "bg" here.
    assert_eq!(doc.composite_frame(0, false).get_pixel(0, 6), Rgba::new(59, 185, 9, 255));
}

#[test]
fn group_layers_reject_opacity_and_blend_mode() {
    // Aseprite 1.3.18 neither renders nor saves group opacity or blend mode.
    let mut doc = Document::new("Groups", 4, 4, ColorMode::Rgba).unwrap();
    let group = doc.add_group_layer("G", None).unwrap();
    assert!(matches!(
        doc.set_layer_opacity(group, 128),
        Err(SpriteError::IncompatibleLayerKind { layer_id }) if layer_id == group
    ));
    assert!(matches!(
        doc.set_layer_blend_mode(group, BlendMode::Multiply),
        Err(SpriteError::IncompatibleLayerKind { layer_id }) if layer_id == group
    ));
    assert!(doc.set_layer_opacity(group, 255).is_ok());
    assert!(doc.set_layer_blend_mode(group, BlendMode::Normal).is_ok());
}

#[test]
fn blend_modes_over_transparent_backdrop_act_like_normal() {
    // Aseprite 1.3.18 keeps the source color where the backdrop is fully transparent.
    for mode in BlendMode::ALL {
        let out = blend_pixel(Rgba::TRANSPARENT, Rgba::new(255, 0, 0, 30), mode, 136);
        assert_eq!(out, Rgba::new(255, 0, 0, 16), "{mode:?}");
    }
}

#[test]
fn multiply_over_semi_transparent_backdrop_merges_by_backdrop_alpha() {
    // Pixel (1, 0) of a probe rendered by Aseprite 1.3.18: layer opacity 201, cel opacity 173.
    let out = blend_pixel(
        Rgba::new(19, 0, 193, 17),
        Rgba::new(255, 16, 0, 30),
        BlendMode::Multiply,
        136,
    );
    assert_eq!(out, Rgba::new(129, 7, 97, 32));
}

#[test]
fn luminosity_uses_fused_multiply_add_rounding() {
    // Pixel (8, 8) of a probe rendered by Aseprite 1.3.18. The exact luminosity shift lands on an
    // integer, so only the fused rounding truncates to the value Aseprite shows.
    let out = blend_pixel(
        Rgba::new(131, 120, 144, 176),
        Rgba::new(151, 128, 192, 142),
        BlendMode::Luminosity,
        136,
    );
    assert_eq!(out, Rgba::new(137, 124, 153, 200));
}

#[test]
fn layer_and_cel_opacity_combine_with_mul_un8() {
    // 200 * 200 / 255 = 156.9: Aseprite rounds the combined opacity to 157.
    let mut doc = Document::new("Opacity", 1, 1, ColorMode::Rgba).unwrap();
    let bottom = doc.layers()[0].id;
    doc.set_cel_pixel(bottom, 0, 0, 0, Rgba::new(0, 0, 0, 255)).unwrap();
    let top = doc.add_image_layer("top", None).unwrap();
    doc.set_cel_pixel(top, 0, 0, 0, Rgba::new(255, 255, 255, 255)).unwrap();
    doc.set_layer_opacity(top, 200).unwrap();
    doc.set_cel_properties(top, 0, Some(200), None, None).unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(0, 0), Rgba::new(157, 157, 157, 255));
}

#[test]
fn transparent_source_leaves_transparent_backdrop_untouched() {
    // Exact bytes matter: a stray (r, g, b, 0) changes the encoded cel data.
    let dst = Rgba::new(1, 2, 3, 0);
    for mode in BlendMode::ALL {
        for (src, opacity) in [
            (Rgba::new(200, 100, 50, 0), 255),
            (Rgba::new(200, 100, 50, 255), 0),
            (Rgba::new(200, 100, 50, 1), 1),
        ] {
            assert_eq!(blend_pixel(dst, src, mode, opacity), dst, "{mode:?} {src:?} {opacity}");
        }
    }
}

#[test]
fn color_dodge_with_full_white_saturates() {
    let out = blend_pixel(Rgba::new(100, 0, 7, 255), Rgba::new(255, 255, 255, 255), BlendMode::ColorDodge, 255);
    assert_eq!(out, Rgba::new(255, 0, 255, 255));
}

#[test]
fn color_burn_with_black_goes_black_except_white_backdrop() {
    let out = blend_pixel(Rgba::new(100, 255, 0, 255), Rgba::new(0, 0, 0, 255), BlendMode::ColorBurn, 255);
    assert_eq!(out, Rgba::new(0, 255, 0, 255));
}

#[test]
fn divide_by_zero_source_saturates_except_black_backdrop() {
    let out = blend_pixel(Rgba::new(0, 100, 255, 255), Rgba::new(0, 0, 0, 255), BlendMode::Divide, 255);
    assert_eq!(out, Rgba::new(0, 255, 255, 255));
}

#[test]
fn soft_light_at_source_0_128_and_255() {
    let dst = Rgba::new(40, 100, 0, 255);
    for (s, want) in [(0, Rgba::new(6, 39, 0, 255)), (128, Rgba::new(40, 100, 0, 255)), (255, Rgba::new(100, 160, 0, 255))] {
        let out = blend_pixel(dst, Rgba::new(s, s, s, 255), BlendMode::SoftLight, 255);
        assert_eq!(out, want, "source {s}");
    }
}
