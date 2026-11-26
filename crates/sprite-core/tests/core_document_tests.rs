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
    });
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
