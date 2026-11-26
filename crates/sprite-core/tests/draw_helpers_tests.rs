//! Shape helpers and cel-offset handling used by the agent drawing operations.

use sprite_core::{
    color::Rgba,
    document::{ColorMode, Document},
    palette::Palette,
    selection::{SelectionMask, SelectionMode},
    tools::{
        apply_dabs, apply_flood_fill, apply_gradient, contour_polygon_points, cubic_bezier_points,
        ellipse_points, ellipse_points_in, polygon_points_in, DitherMatrix, FloodFillOptions, GradientKind,
        GradientOptions, InkMode, StrokeParams,
    },
};
use std::collections::BTreeSet;

fn set(points: &[(i32, i32)]) -> BTreeSet<(i32, i32)> {
    points.iter().copied().collect()
}

fn clip_set(points: &[(i32, i32)], clip: (i32, i32, i32, i32)) -> BTreeSet<(i32, i32)> {
    points
        .iter()
        .copied()
        .filter(|&(x, y)| x >= clip.0 && y >= clip.1 && x <= clip.2 && y <= clip.3)
        .collect()
}

fn simple(color: Rgba) -> StrokeParams {
    StrokeParams {
        primary: color,
        pixel_perfect: false,
        ..StrokeParams::default()
    }
}

#[test]
fn cubic_bezier_is_connected_and_hits_endpoints() {
    let straight = cubic_bezier_points((0, 0), (3, 0), (6, 0), (9, 0));
    assert_eq!(straight, (0..=9).map(|x| (x, 0)).collect::<Vec<_>>());

    let curved = cubic_bezier_points((0, 0), (0, 10), (10, 10), (10, 0));
    assert_eq!(curved.first(), Some(&(0, 0)));
    assert_eq!(curved.last(), Some(&(10, 0)));
    for pair in curved.windows(2) {
        assert!((pair[0].0 - pair[1].0).abs() <= 1 && (pair[0].1 - pair[1].1).abs() <= 1, "gap {pair:?}");
    }
    // The curve bulges toward the controls: its peak is at y = 7 or 8 (0.75 of 10).
    let peak = curved.iter().map(|p| p.1).max().unwrap();
    assert!((7..=8).contains(&peak), "peak {peak}");

    // Extreme input is clamped and stays bounded.
    let huge = cubic_bezier_points((i32::MIN, i32::MIN), (i32::MAX, 0), (0, i32::MAX), (i32::MAX, i32::MAX));
    assert!(!huge.is_empty() && huge.len() < 200_000);
}

#[test]
fn ellipse_points_in_matches_full_ellipse_clipped() {
    let clips = [(0, 0, 15, 15), (3, 2, 6, 9), (-5, -5, 40, 40), (10, 10, 12, 12)];
    for (x0, y0, x1, y1) in [(1, 1, 7, 5), (0, 0, 15, 15), (2, 3, 2, 3), (-4, -6, 12, 20), (5, 0, 6, 13)] {
        for filled in [false, true] {
            let full = ellipse_points(x0, y0, x1, y1, filled);
            for clip in clips {
                assert_eq!(
                    set(&ellipse_points_in(x0, y0, x1, y1, filled, clip)),
                    clip_set(&full, clip),
                    "ellipse {x0},{y0} {x1},{y1} filled {filled} clip {clip:?}"
                );
            }
        }
    }
    // A huge ellipse clipped to a small window does only window-sized work.
    let pts = ellipse_points_in(-4096, -4096, 4096, 4096, true, (0, 0, 15, 15));
    assert_eq!(pts.len(), 256);
}

#[test]
fn polygon_points_in_matches_contour_clipped() {
    let shapes: Vec<Vec<(i32, i32)>> = vec![
        vec![(1, 1), (8, 2), (4, 9)],
        vec![(0, 0), (12, 0), (12, 12), (6, 4), (0, 12)],
        vec![(2, 2), (10, 2), (2, 10), (10, 10)],
        vec![(3, 3), (9, 5)],
        vec![(4, 4)],
        vec![(-6, -3), (20, 1), (7, 25)],
    ];
    for shape in &shapes {
        let full = contour_polygon_points(shape);
        for clip in [(0, 0, 15, 15), (3, 3, 7, 6), (-10, -10, 30, 30)] {
            assert_eq!(set(&polygon_points_in(shape, clip)), clip_set(&full, clip), "{shape:?} {clip:?}");
        }
    }
    assert!(polygon_points_in(&[], (0, 0, 7, 7)).is_empty());
}

#[test]
fn dabs_and_shapes_draw_in_canvas_space_on_offset_cels() {
    let mut doc = Document::new("Offset", 8, 8, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    doc.ensure_editable_cel_buffer(layer, 0).unwrap();
    doc.set_cel_properties(layer, 0, None, None, Some((2, 1))).unwrap();
    let red = Rgba::new(255, 0, 0, 255);
    apply_dabs(&mut doc, layer, 0, &[(3, 3)], &simple(red), None).unwrap();
    let buf = doc.cel_image_buffer(layer, 0).unwrap().unwrap();
    assert_eq!(buf.get_pixel(1, 2), red);
    assert_eq!(doc.composite_frame(0, false).get_pixel(3, 3), red);

    // Selection masks are in canvas space too.
    let mut mask = SelectionMask::new(8, 8);
    mask.select_rect(4, 4, 2, 2, SelectionMode::Replace);
    apply_dabs(&mut doc, layer, 0, &[(4, 4), (6, 6)], &simple(Rgba::WHITE), Some(&mask)).unwrap();
    let comp = doc.composite_frame(0, false);
    assert_eq!(comp.get_pixel(4, 4), Rgba::WHITE);
    assert_eq!(comp.get_pixel(6, 6), Rgba::TRANSPARENT);
}

#[test]
fn dabs_mirror_in_canvas_space_and_wrap() {
    let mut doc = Document::new("Sym", 8, 4, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    doc.symmetry.horizontal = true;
    doc.symmetry.x_axis = 4.0;
    let c = Rgba::new(1, 2, 3, 255);
    apply_dabs(&mut doc, layer, 0, &[(1, 0)], &simple(c), None).unwrap();
    let comp = doc.composite_frame(0, false);
    assert_eq!(comp.get_pixel(1, 0), c);
    assert_eq!(comp.get_pixel(6, 0), c);

    doc.symmetry.horizontal = false;
    doc.tiled_mode = sprite_core::document::TiledMode::Both;
    apply_dabs(&mut doc, layer, 0, &[(-1, -1), (i32::MAX, i32::MIN)], &simple(c), None).unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(7, 3), c);
}

#[test]
fn shading_dabs_step_each_pixel_once() {
    let mut doc = Document::new("Shade", 4, 1, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    let ramp = vec![Rgba::new(0, 0, 0, 255), Rgba::new(85, 85, 85, 255), Rgba::new(170, 170, 170, 255)];
    apply_dabs(&mut doc, layer, 0, &[(0, 0)], &simple(ramp[0]), None).unwrap();
    let params = StrokeParams {
        ink: InkMode::Shading,
        shading_ramp: ramp.clone(),
        ..simple(Rgba::BLACK)
    };
    apply_dabs(&mut doc, layer, 0, &[(0, 0), (0, 0), (0, 0)], &params, None).unwrap();
    assert_eq!(doc.composite_frame(0, false).get_pixel(0, 0), ramp[1]);
}

#[test]
fn flood_fill_seeds_and_samples_in_canvas_space_on_offset_cels() {
    let mut doc = Document::new("FillOffset", 6, 6, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    // A wall at canvas x = 3 before the offset is applied to the cel.
    let wall = Rgba::WHITE;
    let pts: Vec<(i32, i32)> = (0..6).map(|y| (2, y)).collect();
    apply_dabs(&mut doc, layer, 0, &pts, &simple(wall), None).unwrap();
    doc.set_cel_properties(layer, 0, None, None, Some((1, 0))).unwrap();
    let red = Rgba::new(255, 0, 0, 255);
    for sample_all_layers in [false, true] {
        let mut d = doc.clone();
        let opts = FloodFillOptions {
            sample_all_layers,
            ..FloodFillOptions::default()
        };
        // Canvas (5, 2) is right of the wall, which now shows at canvas x = 3.
        apply_flood_fill(&mut d, layer, 0, 5, 2, red, &opts, None).unwrap();
        let comp = d.composite_frame(0, false);
        assert_eq!(comp.get_pixel(4, 2), red, "sample_all_layers {sample_all_layers}");
        assert_eq!(comp.get_pixel(3, 2), wall);
        assert_eq!(comp.get_pixel(2, 2), Rgba::TRANSPARENT);
    }
}

#[test]
fn gradient_uses_canvas_space_and_coerces_indexed_colors() {
    let mut doc = Document::new("Grad", 4, 1, ColorMode::Rgba).unwrap();
    let layer = doc.active_layer_id;
    doc.ensure_editable_cel_buffer(layer, 0).unwrap();
    doc.set_cel_properties(layer, 0, None, None, Some((1, 0))).unwrap();
    let opts = GradientOptions {
        kind: GradientKind::Linear,
        dither: DitherMatrix::Bayer4x4,
        start: (0, 0),
        end: (3, 0),
        primary: Rgba::BLACK,
        secondary: Rgba::WHITE,
    };
    apply_gradient(&mut doc, layer, 0, &opts, None).unwrap();
    // Canvas x = 1..=3 are covered by the cel; the 4x1 Bayer 4x4 pattern there is black, white, white.
    let comp = doc.composite_frame(0, false);
    let row: Vec<Rgba> = (0..4).map(|x| comp.get_pixel(x, 0)).collect();
    assert_eq!(row, vec![Rgba::TRANSPARENT, Rgba::BLACK, Rgba::WHITE, Rgba::WHITE]);

    let mut indexed = Document::new("GradIdx", 4, 1, ColorMode::Indexed { transparent_index: 0 }).unwrap();
    indexed.palette = Palette::from_colors(
        "p",
        vec![Rgba::TRANSPARENT, Rgba::BLACK, Rgba::new(100, 100, 100, 255), Rgba::WHITE],
    );
    let layer = indexed.active_layer_id;
    let opts = GradientOptions {
        dither: DitherMatrix::None,
        ..opts
    };
    // Extreme endpoints must not overflow.
    apply_gradient(&mut indexed, layer, 0, &GradientOptions { start: (i32::MIN, 0), end: (i32::MAX, 0), ..opts }, None)
        .unwrap();
    apply_gradient(&mut indexed, layer, 0, &opts, None).unwrap();
    let comp = indexed.composite_frame(0, false);
    for x in 0..4 {
        let px = comp.get_pixel(x, 0);
        assert!(indexed.palette.colors().contains(&px), "pixel {x} = {px:?} is not a palette color");
    }
}
