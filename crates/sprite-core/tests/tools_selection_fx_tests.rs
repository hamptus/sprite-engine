use sprite_core::{
    canvas::CanvasBuffer,
    color::Rgba,
    document::{ColorMode, Document, TiledMode},
    fx::{apply_fx, ConvolutionPreset, OutlineMatrix, PixelFx},
    history::HistoryStack,
    selection::{SelectionMask, SelectionMode},
    tools::{
        apply_flood_fill, apply_gradient, apply_shape_points, apply_stroke_points,
        bayer_threshold, bresenham_line, filter_pixel_perfect, snap_line_endpoint, Brush,
        BrushShape, DitherMatrix, FloodFillOptions, GradientKind, GradientOptions, InkMode,
        StrokeParams,
    },
    transform::{rotsprite_rotate, FloatingSelection, RotationAlgorithm},
};

#[test]
fn pixel_perfect_eliminates_l_corners() {
    let raw = vec![(0, 0), (1, 0), (1, 1), (2, 1), (2, 2)];
    let clean = filter_pixel_perfect(&raw);
    assert_eq!(clean, vec![(0, 0), (1, 1), (2, 2)]);
}

#[test]
fn symmetry_4way_and_tiled_mode_wrap_brush_strokes() {
    let mut doc = Document::new("TileSym", 8, 8, ColorMode::Rgba).unwrap();
    let layer_id = doc.active_layer_id;
    doc.symmetry.horizontal = true;
    doc.symmetry.vertical = true;

    let params = StrokeParams {
        brush: Brush {
            size: 1,
            shape: BrushShape::Square,
            stamp: None,
        },
        ink: InkMode::Simple,
        primary: Rgba::new(255, 50, 50, 255),
        secondary: Rgba::BLACK,
        use_secondary: false,
        shading_ramp: Vec::new(),
        pixel_perfect: false,
    };

    apply_stroke_points(&mut doc, layer_id, 0, &[(1, 2)], &params, None).unwrap();
    let comp = doc.composite_frame(0, false);
    assert_eq!(comp.get_pixel(1, 2), Rgba::new(255, 50, 50, 255));
    assert_eq!(comp.get_pixel(6, 2), Rgba::new(255, 50, 50, 255));
    assert_eq!(comp.get_pixel(1, 5), Rgba::new(255, 50, 50, 255));
    assert_eq!(comp.get_pixel(6, 5), Rgba::new(255, 50, 50, 255));

    // Now test TiledMode::Both with a 3x3 square brush at (0, 0): (-1, -1) wraps to (7, 7)!
    doc.symmetry.horizontal = false;
    doc.symmetry.vertical = false;
    doc.tiled_mode = TiledMode::Both;
    let wrap_params = StrokeParams {
        brush: Brush {
            size: 3,
            shape: BrushShape::Square,
            stamp: None,
        },
        primary: Rgba::new(20, 220, 100, 255),
        ..params
    };
    apply_stroke_points(&mut doc, layer_id, 0, &[(0, 0)], &wrap_params, None).unwrap();
    let wrapped = doc.composite_frame(0, false);
    assert_eq!(wrapped.get_pixel(7, 7), Rgba::new(20, 220, 100, 255));
    assert_eq!(wrapped.get_pixel(7, 0), Rgba::new(20, 220, 100, 255));
    assert_eq!(wrapped.get_pixel(0, 7), Rgba::new(20, 220, 100, 255));
}

#[test]
fn shading_ink_lock_alpha_and_color_replacer() {
    let mut doc = Document::new("Shade", 4, 4, ColorMode::Rgba).unwrap();
    let layer_id = doc.active_layer_id;
    let c0 = Rgba::new(20, 20, 40, 255);
    let c1 = Rgba::new(80, 80, 120, 255);
    let c2 = Rgba::new(180, 180, 220, 255);
    doc.set_cel_pixel(layer_id, 0, 1, 1, c1).unwrap();

    // Shading ink primary -> step lighter (c1 -> c2)
    let shade_up = StrokeParams {
        brush: Brush::single_pixel(),
        ink: InkMode::Shading,
        primary: c2,
        secondary: c0,
        use_secondary: false,
        shading_ramp: vec![c0, c1, c2],
        pixel_perfect: false,
    };
    apply_stroke_points(&mut doc, layer_id, 0, &[(1, 1)], &shade_up, None).unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(1, 1), c2);

    // Shading ink secondary -> step darker (c2 -> c1)
    let shade_down = StrokeParams {
        use_secondary: true,
        ..shade_up
    };
    apply_stroke_points(&mut doc, layer_id, 0, &[(1, 1)], &shade_down, None).unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(1, 1), c1);

    // LockAlpha ignores transparent pixel (0, 0) while recoloring opaque pixel (1, 1)
    let lock_alpha = StrokeParams {
        brush: Brush::single_pixel(),
        ink: InkMode::LockAlpha,
        primary: Rgba::new(250, 200, 10, 255),
        secondary: Rgba::BLACK,
        use_secondary: false,
        shading_ramp: Vec::new(),
        pixel_perfect: false,
    };
    apply_stroke_points(&mut doc, layer_id, 0, &[(0, 0), (1, 1)], &lock_alpha, None).unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(0, 0), Rgba::TRANSPARENT);
    assert_eq!(doc.composite_frame(0, false).get_pixel(1, 1), Rgba::new(250, 200, 10, 255));

    // Color Replacer replaces primary with secondary only where primary matches
    let replacer = StrokeParams {
        brush: Brush::single_pixel(),
        ink: InkMode::ColorReplacer,
        primary: Rgba::new(250, 200, 10, 255),
        secondary: Rgba::new(10, 250, 200, 255),
        use_secondary: false,
        shading_ramp: Vec::new(),
        pixel_perfect: false,
    };
    apply_stroke_points(&mut doc, layer_id, 0, &[(0, 0), (1, 1)], &replacer, None).unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(0, 0), Rgba::TRANSPARENT);
    assert_eq!(doc.composite_frame(0, false).get_pixel(1, 1), Rgba::new(10, 250, 200, 255));
}

#[test]
fn flood_fill_contiguous_non_contiguous_and_bayer_gradient() {
    let mut doc = Document::new("Fill", 8, 8, ColorMode::Rgba).unwrap();
    let layer_id = doc.active_layer_id;

    // Draw a vertical wall at x=3 splitting canvas in two halves
    for y in 0..8 {
        doc.set_cel_pixel(layer_id, 0, 3, y, Rgba::WHITE).unwrap();
    }
    // Contiguous fill at (0, 0) fills x=0..=2 but NOT x=4..=7
    let red = Rgba::new(220, 30, 30, 255);
    apply_flood_fill(
        &mut doc,
        layer_id,
        0,
        0,
        0,
        red,
        &FloodFillOptions {
            tolerance: 0,
            contiguous: true,
            eight_connected: false,
            sample_all_layers: false,
            stop_at_grid: false,
        },
        None,
    )
    .unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(1, 1), red);
    assert_eq!(doc.composite_frame(0, false).get_pixel(5, 1), Rgba::TRANSPARENT);

    // Non-contiguous fill of TRANSPARENT fills right half too!
    let blue = Rgba::new(30, 80, 220, 255);
    apply_flood_fill(
        &mut doc,
        layer_id,
        0,
        5,
        1,
        blue,
        &FloodFillOptions {
            tolerance: 0,
            contiguous: false,
            eight_connected: false,
            sample_all_layers: false,
            stop_at_grid: false,
        },
        None,
    )
    .unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(6, 6), blue);
    assert_eq!(doc.composite_frame(0, false).get_pixel(1, 1), red);

    // Bayer 4x4 dither gradient produces both primary and secondary colors across 8x8
    assert!(bayer_threshold(1, 2, DitherMatrix::Bayer4x4) >= 0.0);
    apply_gradient(
        &mut doc,
        layer_id,
        0,
        &GradientOptions {
            kind: GradientKind::Linear,
            dither: DitherMatrix::Bayer4x4,
            start: (0, 0),
            end: (7, 0),
            primary: Rgba::BLACK,
            secondary: Rgba::WHITE,
        },
        None,
    )
    .unwrap();
    let grad = doc.composite_frame(0, false);
    let mut blacks = 0;
    let mut whites = 0;
    for y in 0..8 {
        for x in 0..8 {
            let p = grad.get_pixel(x, y);
            if p == Rgba::BLACK {
                blacks += 1;
            } else if p == Rgba::WHITE {
                whites += 1;
            }
        }
    }
    assert!(blacks > 10 && whites > 10, "Bayer gradient should dither strictly between endpoints");
}

#[test]
fn selection_boolean_modifiers_and_stroke_masking() {
    let mut mask = SelectionMask::new(8, 8);
    assert!(mask.is_empty());

    mask.select_rect(1, 1, 4, 4, SelectionMode::Replace);
    assert_eq!(mask.selected_count(), 16);

    mask.select_rect(3, 3, 4, 4, SelectionMode::Add);
    assert_eq!(mask.selected_count(), 16 + 16 - 4); // 28

    mask.select_rect(1, 1, 2, 2, SelectionMode::Subtract);
    assert_eq!(mask.selected_count(), 24);

    let edges = mask.marching_ants_segments();
    assert!(!edges.is_empty());

    mask.expand(1);
    assert!(mask.selected_count() > 24);
    mask.contract(1);

    // Verify strokes clip to active selection!
    let mut small = SelectionMask::new(8, 8);
    small.select_rect(2, 2, 2, 2, SelectionMode::Replace);
    let mut doc = Document::new("Masked", 8, 8, ColorMode::Rgba).unwrap();
    let lid = doc.active_layer_id;
    let line_pts = bresenham_line(0, 0, 7, 7);
    let snapped = snap_line_endpoint(0, 0, 6, 3);
    assert_eq!(snapped.1 * 2, snapped.0); // 2:1 pixel art slope snap!

    apply_shape_points(
        &mut doc,
        lid,
        0,
        &line_pts,
        Rgba::new(255, 255, 0, 255),
        Some(&small),
    )
    .unwrap();
    let comp = doc.composite_frame(0, false);
    assert_eq!(comp.get_pixel(0, 0), Rgba::TRANSPARENT);
    assert_eq!(comp.get_pixel(2, 2), Rgba::new(255, 255, 0, 255));
    assert_eq!(comp.get_pixel(3, 3), Rgba::new(255, 255, 0, 255));
    assert_eq!(comp.get_pixel(5, 5), Rgba::TRANSPARENT);
}

#[test]
fn floating_clipboard_and_rotsprite_rotation() {
    let mut src = CanvasBuffer::new(12, 12).unwrap();
    for x in 2..10 {
        src.set_pixel(x, 5, Rgba::new(255, 120, 0, 255));
        src.set_pixel(x, 6, Rgba::new(255, 120, 0, 255));
    }
    let rotated = rotsprite_rotate(&src, 35.0);
    // Non-empty and preserves exact palette color without blurry interpolated shades!
    let mut orange_count = 0;
    for chunk in rotated.raw_rgba().chunks_exact(4) {
        if chunk[3] > 0 {
            assert_eq!(
                Rgba::new(chunk[0], chunk[1], chunk[2], chunk[3]),
                Rgba::new(255, 120, 0, 255)
            );
            orange_count += 1;
        }
    }
    assert!(orange_count >= 10);

    // Floating selection cut -> move -> rotate -> commit
    let mut doc = Document::new("Float", 12, 12, ColorMode::Rgba).unwrap();
    let lid = doc.active_layer_id;
    doc.set_cel_pixel(lid, 0, 2, 2, Rgba::new(50, 200, 250, 255)).unwrap();
    doc.set_cel_pixel(lid, 0, 3, 2, Rgba::new(50, 200, 250, 255)).unwrap();

    let mut sel = SelectionMask::new(12, 12);
    sel.select_rect(2, 2, 2, 2, SelectionMode::Replace);

    let mut floating = FloatingSelection::cut_from_document(&mut doc, lid, 0, &sel).unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(2, 2), Rgba::TRANSPARENT);
    floating.translate(4, 3);
    floating.rotate(0.0, RotationAlgorithm::RotSprite);
    floating.commit_onto_document(&mut doc, lid, 0).unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(6, 5), Rgba::new(50, 200, 250, 255));
}

#[test]
fn pixel_fx_outline_adjustments_and_history_undo_redo() {
    let mut doc = Document::new("FX", 8, 8, ColorMode::Rgba).unwrap();
    let mut history = HistoryStack::new(50, 32 * 1024 * 1024);
    let lid = doc.active_layer_id;

    history.record("Initial", &doc);
    doc.set_cel_pixel(lid, 0, 4, 4, Rgba::WHITE).unwrap();
    history.record("Draw Center Dot", &doc);

    // Apply Shift+O 4-neighbor Pixel Outline
    {
        let buf = doc.ensure_editable_cel_buffer(lid, 0).unwrap();
        apply_fx(
            buf,
            &PixelFx::Outline {
                color: Rgba::BLACK,
                matrix: OutlineMatrix::Cross4,
            },
            None,
        );
    }
    history.record("Outline FX", &doc);

    let outlined = doc.composite_frame(0, false);
    assert_eq!(outlined.get_pixel(4, 4), Rgba::WHITE);
    assert_eq!(outlined.get_pixel(3, 4), Rgba::BLACK);
    assert_eq!(outlined.get_pixel(5, 4), Rgba::BLACK);
    assert_eq!(outlined.get_pixel(4, 3), Rgba::BLACK);
    assert_eq!(outlined.get_pixel(4, 5), Rgba::BLACK);
    assert_eq!(outlined.get_pixel(3, 3), Rgba::TRANSPARENT); // Cross4 skips diagonals!

    // Invert & Convolution smoke check
    {
        let buf = doc.ensure_editable_cel_buffer(lid, 0).unwrap();
        apply_fx(buf, &PixelFx::Invert, None);
        assert_eq!(buf.get_pixel(4, 4), Rgba::BLACK);
        apply_fx(buf, &PixelFx::Convolution { preset: ConvolutionPreset::Sharpen }, None);
    }

    // Undo back to "Draw Center Dot"
    let prev = history.undo().expect("can undo to Draw Center Dot");
    doc = prev.clone();
    assert_eq!(doc.composite_frame(0, false).get_pixel(3, 4), Rgba::TRANSPARENT);
    assert_eq!(doc.composite_frame(0, false).get_pixel(4, 4), Rgba::WHITE);

    // Redo back to "Outline FX"
    let redone = history.redo().expect("can redo to Outline FX");
    doc = redone.clone();
    assert_eq!(doc.composite_frame(0, false).get_pixel(3, 4), Rgba::BLACK);

    // Jump directly to index 0 ("Initial")
    let initial = history.jump_to(0).expect("jump to 0");
    assert_eq!(initial.composite_frame(0, false).get_pixel(4, 4), Rgba::TRANSPARENT);
}

#[test]
fn blur_convolution_preserves_rgb_without_dark_transparent_halos() {
    let mut doc = Document::new("BlurEdge", 5, 5, ColorMode::Rgba).unwrap();
    let lid = doc.active_layer_id;
    let pure_white = Rgba::new(255, 255, 255, 255);
    doc.set_cel_pixel(lid, 0, 2, 2, pure_white).unwrap();
    {
        let buf = doc.ensure_editable_cel_buffer(lid, 0).unwrap();
        apply_fx(
            buf,
            &PixelFx::Convolution {
                preset: ConvolutionPreset::Blur,
            },
            None,
        );
    }
    let blurred = doc.composite_frame(0, false);
    // Neighboring pixel (1, 2) blended with transparent neighbors must stay pure white RGB (255,255,255) with reduced alpha!
    let edge = blurred.get_pixel(1, 2);
    assert!(edge.a > 0 && edge.a < 255);
    assert_eq!((edge.r, edge.g, edge.b), (255, 255, 255));
}
