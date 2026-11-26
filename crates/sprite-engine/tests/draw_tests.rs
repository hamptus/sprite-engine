use serde_json::{json, Value};
use sprite_core::{
    color::Rgba,
    document::LayerId,
    tools::{contour_polygon_points, ellipse_points},
};
use sprite_engine::{
    error::ErrorCode,
    ops::Op,
    session::{CreateSpec, Session},
    EngineError,
};
use std::{collections::BTreeSet, time::Instant};

fn session(width: u32, height: u32) -> Session {
    Session::create(&serde_json::from_value(json!({ "width": width, "height": height })).unwrap()).unwrap()
}

fn session_with(spec: Value) -> Session {
    let spec: CreateSpec = serde_json::from_value(spec).unwrap();
    Session::create(&spec).unwrap()
}

fn apply(s: &mut Session, ops: Value) -> Result<(), EngineError> {
    let ops: Vec<Op> = serde_json::from_value(ops).expect("ops parse");
    s.apply(&ops, None).map(|_| ())
}

fn layer_id(s: &Session, name: &str) -> LayerId {
    s.document().layers().iter().find(|l| l.name == name).unwrap().id
}

fn px(s: &Session, layer: &str, frame: usize, x: i32, y: i32) -> Rgba {
    let id = layer_id(s, layer);
    match s.document().cel_image_buffer(id, frame).unwrap() {
        Some(buf) => buf.get_pixel(x, y),
        None => Rgba::TRANSPARENT,
    }
}

/// Every non-transparent pixel of frame 0 of "Layer 1".
fn painted(s: &Session) -> BTreeSet<(i32, i32)> {
    let doc = s.document();
    let mut out = BTreeSet::new();
    for y in 0..doc.height() as i32 {
        for x in 0..doc.width() as i32 {
            if px(s, "Layer 1", 0, x, y).a != 0 {
                out.insert((x, y));
            }
        }
    }
    out
}

const RED: Rgba = Rgba::new(255, 0, 0, 255);
const BLUE: Rgba = Rgba::new(0, 0, 255, 255);
const GREEN: Rgba = Rgba::new(0, 255, 0, 255);

fn target() -> Value {
    json!({ "layer": "Layer 1" })
}

#[test]
fn pixels_grid_draws_legend_colors_and_skips_dots() {
    let mut s = session_with(json!({ "width": 6, "height": 4, "palette": "pico-8" }));
    apply(
        &mut s,
        json!([
            { "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#00ff00" },
            { "op": "pixels_grid", "target": target(), "x": 1, "y": 1, "rows": ["#.o", " #", "..#"],
              "legend": { "#": "#ff0000", "o": { "index": 8 } } }
        ]),
    )
    .unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 1, 1), RED);
    assert_eq!(px(&s, "Layer 1", 0, 3, 1), Rgba::new(0xff, 0x00, 0x4d, 255));
    assert_eq!(px(&s, "Layer 1", 0, 2, 2), RED);
    assert_eq!(px(&s, "Layer 1", 0, 3, 3), RED);
    assert_eq!(px(&s, "Layer 1", 0, 0, 0), GREEN, "pixels outside the grid stay");
    let expected: BTreeSet<_> = [(0, 0), (1, 1), (3, 1), (2, 2), (3, 3)].into_iter().collect();
    assert_eq!(painted(&s), expected, "dots and spaces are skipped");
}

#[test]
fn pixels_grid_unknown_char_errors() {
    let mut s = session(4, 4);
    let err = apply(
        &mut s,
        json!([{ "op": "pixels_grid", "target": target(), "x": 0, "y": 0, "rows": ["##", "#q"],
                 "legend": { "#": "#ff0000" } }]),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
    assert!(err.message.contains("'q'") && err.message.contains("row 1"), "{}", err.message);
    assert_eq!(err.op_index, Some(0));
    assert!(painted(&s).is_empty(), "nothing is drawn when the op fails");
}

#[test]
fn line_bresenham_exact() {
    let mut s = session(8, 8);
    apply(&mut s, json!([{ "op": "line", "target": target(), "from": [0, 0], "to": [7, 3], "color": "#ff0000" }]))
        .unwrap();
    let expected: BTreeSet<_> = [(0, 0), (1, 0), (2, 1), (3, 1), (4, 2), (5, 2), (6, 3), (7, 3)].into_iter().collect();
    assert_eq!(painted(&s), expected);
    assert_eq!(px(&s, "Layer 1", 0, 4, 2), RED);
}

#[test]
fn line_longer_than_limit_is_rejected() {
    let mut s = session(8, 8);
    let err = apply(&mut s, json!([{ "op": "line", "target": target(), "from": [-4096, 0], "to": [4096, 0], "color": "#ff0000" }]))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded);
    apply(&mut s, json!([{ "op": "line", "target": target(), "from": [-4095, 0], "to": [4096, 0], "color": "#ff0000" }]))
        .unwrap();
}

#[test]
fn filled_rect_exact() {
    let mut s = session(5, 4);
    apply(
        &mut s,
        json!([{ "op": "rect", "target": target(), "from": [3, 2], "to": [1, 1], "color": "#0000ff", "filled": true }]),
    )
    .unwrap();
    let expected: BTreeSet<_> = (1..=2).flat_map(|y| (1..=3).map(move |x| (x, y))).collect();
    assert_eq!(painted(&s), expected);
    assert_eq!(px(&s, "Layer 1", 0, 2, 1), BLUE);

    let mut outline = session(5, 5);
    apply(&mut outline, json!([{ "op": "rect", "target": target(), "from": [0, 0], "to": [4, 4], "color": "#0000ff" }]))
        .unwrap();
    assert_eq!(painted(&outline).len(), 16);
    assert!(!painted(&outline).contains(&(2, 2)));
}

#[test]
fn ellipse_matches_core_ellipse_points() {
    for filled in [false, true] {
        let mut s = session(12, 10);
        apply(
            &mut s,
            json!([{ "op": "ellipse", "target": target(), "from": [1, 1], "to": [9, 7], "color": "#ff0000", "filled": filled }]),
        )
        .unwrap();
        let expected: BTreeSet<_> = ellipse_points(1, 1, 9, 7, filled).into_iter().collect();
        assert_eq!(painted(&s), expected, "filled {filled}");
    }
}

#[test]
fn polygon_and_curve_draw() {
    let mut s = session(12, 12);
    apply(
        &mut s,
        json!([{ "op": "polygon", "target": target(), "points": [[1, 1], [10, 1], [1, 10]], "color": "#ff0000", "filled": true }]),
    )
    .unwrap();
    let expected: BTreeSet<_> = contour_polygon_points(&[(1, 1), (10, 1), (1, 10)]).into_iter().collect();
    assert_eq!(painted(&s), expected);

    let mut outline = session(12, 12);
    apply(
        &mut outline,
        json!([{ "op": "polygon", "target": target(), "points": [[1, 1], [10, 1], [1, 10]], "color": "#ff0000" }]),
    )
    .unwrap();
    let edges = painted(&outline);
    assert!(edges.contains(&(5, 1)) && edges.contains(&(1, 5)) && !edges.contains(&(3, 3)));

    for control in [json!([[0, 0]]), json!([[0, 11], [11, 11]])] {
        let mut c = session(12, 12);
        apply(
            &mut c,
            json!([{ "op": "curve", "target": target(), "from": [0, 11], "to": [11, 0], "control": control, "color": "#ff0000" }]),
        )
        .unwrap();
        let pts = painted(&c);
        assert!(pts.contains(&(0, 11)) && pts.contains(&(11, 0)), "{pts:?}");
    }
    let mut bad = session(4, 4);
    for control in [json!([]), json!([[0, 0], [1, 1], [2, 2]])] {
        let err = apply(
            &mut bad,
            json!([{ "op": "curve", "target": target(), "from": [0, 0], "to": [3, 3], "control": control, "color": "#ff0000" }]),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
    }
}

#[test]
fn fill_contiguous_respects_tolerance() {
    let mut s = session(5, 1);
    apply(
        &mut s,
        json!([
            { "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#000000" },
            { "op": "pixels", "target": target(), "points": [[1, 0]], "color": "#050505" },
            { "op": "pixels", "target": target(), "points": [[2, 0]], "color": "#0a0a0a" },
            { "op": "pixels", "target": target(), "points": [[4, 0]], "color": "#000000" },
            { "op": "fill", "target": target(), "at": [0, 0], "color": "#ff0000", "tolerance": 5 }
        ]),
    )
    .unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 0, 0), RED);
    assert_eq!(px(&s, "Layer 1", 0, 1, 0), RED);
    assert_eq!(px(&s, "Layer 1", 0, 2, 0), Rgba::new(10, 10, 10, 255));
    assert_eq!(px(&s, "Layer 1", 0, 3, 0), Rgba::TRANSPARENT);
    assert_eq!(px(&s, "Layer 1", 0, 4, 0), Rgba::BLACK, "not connected to the seed");
}

#[test]
fn fill_global_replaces_all_matches() {
    let mut s = session(4, 4);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": target(), "from": [0, 0], "to": [3, 3], "color": "#0000ff", "filled": true },
            { "op": "pixels", "target": target(), "points": [[0, 0], [3, 3]], "color": "#00ff00" },
            { "op": "fill", "target": target(), "at": [0, 0], "color": "#ff0000", "contiguous": false }
        ]),
    )
    .unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 0, 0), RED);
    assert_eq!(px(&s, "Layer 1", 0, 3, 3), RED);
    assert_eq!(px(&s, "Layer 1", 0, 1, 1), BLUE);

    // Composite sampling sees the layer below.
    let mut c = session(4, 1);
    apply(
        &mut c,
        json!([
            { "op": "pixels", "target": target(), "points": [[2, 0]], "color": "#0000ff" },
            { "op": "add_layer", "name": "top" },
            { "op": "fill", "target": { "layer": "top" }, "at": [0, 0], "color": "#ff0000", "sample": "composite" }
        ]),
    )
    .unwrap();
    assert_eq!(px(&c, "top", 0, 1, 0), RED);
    assert_eq!(px(&c, "top", 0, 2, 0), Rgba::TRANSPARENT);
    assert_eq!(px(&c, "top", 0, 3, 0), Rgba::TRANSPARENT);
}

#[test]
fn gradient_bayer4_pattern_exact() {
    let mut s = session(4, 1);
    apply(
        &mut s,
        json!([{ "op": "gradient", "target": target(), "from": [0, 0], "to": [3, 0], "colors": ["#000000", "#ffffff"],
                 "dither": "bayer4" }]),
    )
    .unwrap();
    // t = 0, 1/3, 2/3, 1 against Bayer 4x4 row 0 thresholds 1/32, 17/32, 5/32, 21/32.
    let row: Vec<Rgba> = (0..4).map(|x| px(&s, "Layer 1", 0, x, 0)).collect();
    assert_eq!(row, vec![Rgba::BLACK, Rgba::BLACK, Rgba::WHITE, Rgba::WHITE]);

    let mut wide = session(8, 1);
    apply(
        &mut wide,
        json!([{ "op": "gradient", "target": target(), "from": [0, 0], "to": [7, 0], "colors": ["#000000", "#ffffff"],
                 "kind": "linear", "dither": "bayer4" }]),
    )
    .unwrap();
    let row: Vec<bool> = (0..8).map(|x| px(&wide, "Layer 1", 0, x, 0) == Rgba::WHITE).collect();
    assert_eq!(row, vec![false, false, true, false, true, true, true, true]);

    let err = apply(
        &mut s,
        json!([{ "op": "gradient", "target": target(), "from": [0, 0], "to": [3, 0], "colors": ["#000000", "#ffffff"],
                 "selection_only": true }]),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::NoSelection);
}

#[test]
fn shading_ink_steps_along_ramp() {
    let ramp = json!(["#000000", "#555555", "#aaaaaa", "#ffffff"]);
    let setup = json!([
        { "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#555555" },
        { "op": "pixels", "target": target(), "points": [[1, 0]], "color": "#ffffff" },
        { "op": "pixels", "target": target(), "points": [[2, 0]], "color": "#ff0000" }
    ]);
    let mut s = session(4, 1);
    apply(&mut s, setup.clone()).unwrap();
    apply(
        &mut s,
        json!([{ "op": "pixels", "target": target(), "points": [[0, 0], [0, 0], [1, 0], [2, 0], [3, 0]], "color": "#000000",
                 "ink": { "shading": { "ramp": ramp, "direction": "lighten" } } }]),
    )
    .unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 0, 0), Rgba::new(0xaa, 0xaa, 0xaa, 255), "one step per op, even when repeated");
    assert_eq!(px(&s, "Layer 1", 0, 1, 0), Rgba::WHITE, "the end of the ramp stays");
    assert_eq!(px(&s, "Layer 1", 0, 2, 0), RED, "colors outside the ramp stay");
    assert_eq!(px(&s, "Layer 1", 0, 3, 0), Rgba::TRANSPARENT, "transparent pixels stay");

    let mut d = session(4, 1);
    apply(&mut d, setup).unwrap();
    apply(
        &mut d,
        json!([{ "op": "line", "target": target(), "from": [0, 0], "to": [3, 0], "color": "#000000",
                 "ink": { "shading": { "ramp": ramp, "direction": "darken" } } }]),
    )
    .unwrap();
    assert_eq!(px(&d, "Layer 1", 0, 0, 0), Rgba::BLACK);
    assert_eq!(px(&d, "Layer 1", 0, 1, 0), Rgba::new(0xaa, 0xaa, 0xaa, 255));

    let err = apply(
        &mut d,
        json!([{ "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#000000",
                 "ink": { "shading": { "ramp": ["#000000"], "direction": "darken" } } }]),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn lock_alpha_only_touches_opaque() {
    let mut s = session(3, 1);
    apply(
        &mut s,
        json!([
            { "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#ff0000" },
            { "op": "pixels", "target": target(), "points": [[1, 0]], "color": "#00ff0080" },
            { "op": "line", "target": target(), "from": [0, 0], "to": [2, 0], "color": "#0000ff", "ink": "lock_alpha" }
        ]),
    )
    .unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 0, 0), BLUE);
    assert_eq!(px(&s, "Layer 1", 0, 1, 0), Rgba::new(0, 0, 255, 0x80));
    assert_eq!(px(&s, "Layer 1", 0, 2, 0), Rgba::TRANSPARENT);
}

#[test]
fn symmetry_mirrors_on_even_and_odd_widths() {
    let mut even = session(8, 6);
    apply(
        &mut even,
        json!([{ "op": "pixels", "target": target(), "points": [[1, 2]], "color": "#ff0000",
                 "symmetry": { "horizontal": true, "vertical": true } }]),
    )
    .unwrap();
    let expected: BTreeSet<_> = [(1, 2), (6, 2), (1, 3), (6, 3)].into_iter().collect();
    assert_eq!(painted(&even), expected);

    let mut odd = session(7, 5);
    apply(
        &mut odd,
        json!([{ "op": "pixels", "target": target(), "points": [[1, 2], [3, 0]], "color": "#ff0000",
                 "symmetry": { "horizontal": true } }]),
    )
    .unwrap();
    let expected: BTreeSet<_> = [(1, 2), (5, 2), (3, 0)].into_iter().collect();
    assert_eq!(painted(&odd), expected);

    let mut axis = session(8, 4);
    apply(
        &mut axis,
        json!([{ "op": "rect", "target": target(), "from": [0, 0], "to": [0, 1], "color": "#ff0000", "filled": true,
                 "symmetry": { "horizontal": true, "axis_x": 2.0 } }]),
    )
    .unwrap();
    let expected: BTreeSet<_> = [(0, 0), (0, 1), (3, 0), (3, 1)].into_iter().collect();
    assert_eq!(painted(&axis), expected);
    assert!(!axis.document().symmetry.horizontal, "per-op symmetry does not stick to the document");

    for bad in [json!(2.25), json!(-1.0), json!(9.0)] {
        let err = apply(
            &mut axis,
            json!([{ "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#ff0000",
                     "symmetry": { "horizontal": true, "axis_x": bad } }]),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "axis {bad}");
    }
}

#[test]
fn tiled_both_wraps_across_edges() {
    let mut s = session(8, 8);
    apply(
        &mut s,
        json!([
            { "op": "line", "target": target(), "from": [6, 3], "to": [9, 3], "color": "#ff0000", "tiled": "x" },
            { "op": "pixels", "target": target(), "points": [[8, 8]], "color": "#ff0000", "tiled": "both" },
            { "op": "pixels", "target": target(), "points": [[8, 5]], "color": "#ff0000", "tiled": "y" },
            { "op": "rect", "target": target(), "from": [-2, 6], "to": [20, 6], "color": "#ff0000", "filled": true, "tiled": "both" }
        ]),
    )
    .unwrap();
    let mut expected: BTreeSet<_> = [(6, 3), (7, 3), (0, 3), (1, 3), (0, 0)].into_iter().collect();
    expected.extend((0..8).map(|x| (x, 6)));
    assert_eq!(painted(&s), expected, "the y-only pixel at x = 8 stays off the canvas");
    assert_eq!(s.document().tiled_mode, sprite_core::document::TiledMode::None);
}

#[test]
fn tiled_mode_wraps_negative_coordinates() {
    let mut s = session(8, 8);
    apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[-1, -1]], "color": "#ff0000", "tiled": "both" }]))
        .unwrap();
    let expected: BTreeSet<_> = [(7, 7)].into_iter().collect();
    assert_eq!(painted(&s), expected);
}

#[test]
fn indexed_mode_maps_hex_to_nearest_index() {
    let mut s = session_with(json!({ "width": 4, "height": 1, "color_mode": "indexed", "palette": "pico-8" }));
    apply(
        &mut s,
        json!([
            { "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#fe0250" },
            { "op": "pixels", "target": target(), "points": [[1, 0]], "color": { "index": 9 } },
            { "op": "add_layer", "name": "g" },
            { "op": "gradient", "target": { "layer": "g", "frame": 0 }, "from": [0, 0], "to": [3, 0],
              "colors": ["#000000", "#fff1e8"] }
        ]),
    )
    .unwrap();
    // pico-8 color 8 (#ff004d) sits at index 9 because indexed sprites get a transparent index 0.
    assert_eq!(px(&s, "Layer 1", 0, 0, 0), Rgba::new(0xff, 0x00, 0x4d, 255));
    assert_eq!(px(&s, "Layer 1", 0, 1, 0), Rgba::new(0xff, 0x00, 0x4d, 255));
    let palette = s.document().palette.colors().to_vec();
    let row: Vec<Rgba> = (0..4).map(|x| px(&s, "g", 0, x, 0)).collect();
    for (x, c) in row.iter().enumerate() {
        assert!(palette.contains(c), "gradient pixel {x} = {c:?} is a palette color");
    }
    assert_eq!(row[0], Rgba::BLACK);
    assert_eq!(row[3], Rgba::new(0xff, 0xf1, 0xe8, 255));
}

#[test]
fn index_color_in_rgba_mode_uses_palette() {
    let mut s = session_with(json!({ "width": 2, "height": 1, "palette": "pico-8" }));
    apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[1, 0]], "color": { "index": 12 } }])).unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 1, 0), Rgba::new(0x29, 0xad, 0xff, 255));
    let err = apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[1, 0]], "color": { "index": 200 } }]))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn drawing_on_group_layer_errors_incompatible() {
    let mut s = session(4, 4);
    apply(&mut s, json!([{ "op": "add_layer", "name": "g", "kind": "group" }])).unwrap();
    for op in [
        json!({ "op": "pixels", "target": { "layer": "g" }, "points": [[0, 0]], "color": "#ff0000" }),
        json!({ "op": "fill", "target": { "layer": "g" }, "at": [0, 0], "color": "#ff0000" }),
        json!({ "op": "gradient", "target": { "layer": "g" }, "from": [0, 0], "to": [3, 0], "colors": ["#000000", "#ffffff"] }),
        json!({ "op": "erase", "target": { "layer": "g" }, "points": [[0, 0]] }),
    ] {
        let err = apply(&mut s, json!([op])).unwrap_err();
        assert_eq!(err.code, ErrorCode::IncompatibleLayer, "{op}");
    }
    apply(&mut s, json!([{ "op": "add_layer", "name": "t", "kind": { "tilemap": { "tile_width": 2, "tile_height": 2 } } }]))
        .unwrap();
    let err = apply(&mut s, json!([{ "op": "pixels", "target": { "layer": "t" }, "points": [[0, 0]], "color": "#ff0000" }]))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::IncompatibleLayer);

    apply(&mut s, json!([{ "op": "set_layer", "layer": "Layer 1", "visible": false }])).unwrap();
    let err = apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#ff0000" }])).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
    assert!(err.message.contains("hidden"), "{}", err.message);
    let err = apply(&mut s, json!([{ "op": "pixels", "target": { "layer": "Layer 1", "frame": 3 }, "points": [[0, 0]], "color": "#ff0000" }]))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::FrameOutOfRange);
}

#[test]
fn drawing_on_linked_cel_updates_all_links() {
    let mut s = session(4, 4);
    apply(
        &mut s,
        json!([
            { "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#00ff00" },
            { "op": "add_frame" },
            { "op": "add_frame" },
            { "op": "link_cels", "layer": "Layer 1", "frames": [0, 1, 2] },
            { "op": "pixels", "target": { "layer": "Layer 1", "frame": 2 }, "points": [[1, 1]], "color": "#ff0000" }
        ]),
    )
    .unwrap();
    for frame in 0..3 {
        assert_eq!(px(&s, "Layer 1", frame, 1, 1), RED, "frame {frame}");
        assert_eq!(px(&s, "Layer 1", frame, 0, 0), GREEN, "frame {frame}");
    }
}

#[test]
fn erase_points_and_rect() {
    let mut s = session(4, 4);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": target(), "from": [0, 0], "to": [3, 3], "color": "#ff0000", "filled": true },
            { "op": "erase", "target": target(), "points": [[0, 0]] },
            { "op": "erase", "target": target(), "rect": { "from": [2, 2], "to": [9, 9] } },
            { "op": "erase", "target": target(), "points": [[3, 0]], "brush": { "size": 2 } }
        ]),
    )
    .unwrap();
    // Erased: (0, 0); the rect clipped to x 2..=3, y 2..=3; the 2 px brush at (3, 0) covers x 2..=3, y -1..=0.
    let erased: BTreeSet<_> = [(0, 0), (2, 2), (3, 2), (2, 3), (3, 3), (2, 0), (3, 0)].into_iter().collect();
    let expected: BTreeSet<_> = (0..4).flat_map(|y| (0..4).map(move |x| (x, y))).filter(|p| !erased.contains(p)).collect();
    assert_eq!(painted(&s), expected);
    for bad in [
        json!({ "op": "erase", "target": target() }),
        json!({ "op": "erase", "target": target(), "points": [[0, 0]], "rect": { "from": [0, 0], "to": [1, 1] } }),
    ] {
        assert_eq!(apply(&mut s, json!([bad])).unwrap_err().code, ErrorCode::InvalidInput);
    }
}

#[test]
fn erase_rect_accepts_bounds_and_corners() {
    // The same 2x3 area as {x, y, w, h} and as inclusive {from, to} corners.
    let forms = [json!({ "x": 1, "y": 0, "w": 2, "h": 3 }), json!({ "from": [1, 0], "to": [2, 2] })];
    let mut results = Vec::new();
    for rect in forms {
        let mut s = session(4, 4);
        apply(
            &mut s,
            json!([
                { "op": "rect", "target": target(), "from": [0, 0], "to": [3, 3], "color": "#ff0000", "filled": true },
                { "op": "erase", "target": target(), "rect": rect }
            ]),
        )
        .unwrap();
        results.push(painted(&s));
    }
    let erased: BTreeSet<_> = (0..3).flat_map(|y| (1..3).map(move |x| (x, y))).collect();
    let expected: BTreeSet<_> = (0..4).flat_map(|y| (0..4).map(move |x| (x, y))).filter(|p| !erased.contains(p)).collect();
    assert_eq!(results[0], expected);
    assert_eq!(results[1], expected);

    // Huge sizes saturate instead of overflowing.
    let mut s = session(4, 4);
    apply(&mut s, json!([{ "op": "erase", "target": target(), "rect": { "x": i32::MAX, "y": i32::MAX, "w": u32::MAX, "h": u32::MAX } }]))
        .unwrap();

    for (rect, needle) in [
        (json!({ "x": 0, "y": 0, "w": 2, "h": 2, "from": [0, 0] }), "not both"),
        (json!({ "x": 0, "y": 0, "w": 2 }), "needs all of"),
        (json!({ "from": [0, 0] }), "needs both"),
        (json!({ "x": 0, "y": 0, "w": 0, "h": 2 }), "at least 1"),
        (json!({ "x": 0, "y": 0, "width": 2, "h": 2 }), "unknown field `width`"),
        (json!({}), "needs {x, y, w, h} or {from"),
    ] {
        let ops = json!([{ "op": "erase", "target": target(), "rect": rect }]).to_string();
        let err = sprite_engine::schema::parse_ops(&ops).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "{rect}");
        assert_eq!(err.op_index, Some(0), "{rect}");
        assert!(err.message.contains(needle), "{rect}: {}", err.message);
    }
}

#[test]
fn brush_sizes_and_shapes() {
    let mut s = session(8, 8);
    apply(
        &mut s,
        json!([{ "op": "pixels", "target": target(), "points": [[3, 3]], "color": "#ff0000", "brush": { "size": 3, "shape": "square" } }]),
    )
    .unwrap();
    assert_eq!(painted(&s).len(), 9);
    // Exact circle footprints around (4, 4): offsets run from -size/2 to size - 1 - size/2.
    let square = |lo: i32, hi: i32| -> BTreeSet<(i32, i32)> { (lo..=hi).flat_map(|y| (lo..=hi).map(move |x| (x, y))).collect() };
    let without = |set: BTreeSet<(i32, i32)>, corners: [(i32, i32); 4]| -> BTreeSet<(i32, i32)> {
        set.into_iter().filter(|p| !corners.contains(p)).collect()
    };
    let cases = [
        (2, square(3, 4)),
        (3, square(3, 5)),
        (4, without(square(2, 5), [(2, 2), (5, 2), (2, 5), (5, 5)])),
        (5, without(square(2, 6), [(2, 2), (6, 2), (2, 6), (6, 6)])),
    ];
    for (size, expected) in cases {
        let mut c = session(10, 10);
        apply(
            &mut c,
            json!([{ "op": "pixels", "target": target(), "points": [[4, 4]], "color": "#ff0000", "brush": { "size": size, "shape": "circle" } }]),
        )
        .unwrap();
        assert_eq!(painted(&c), expected, "circle size {size}");
    }
    let mut c = session(8, 8);
    for size in [0, 65] {
        let err = apply(
            &mut c,
            json!([{ "op": "pixels", "target": target(), "points": [[3, 3]], "color": "#ff0000", "brush": { "size": size } }]),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
    }
}

#[test]
fn offcanvas_and_extreme_coordinates_clip_without_panic() {
    let mut s = session(16, 16);
    apply(
        &mut s,
        json!([{ "op": "pixels", "target": target(), "points": [[-5, -5], [19, 19], [i32::MAX, i32::MIN]], "color": "#ff0000" }]),
    )
    .unwrap();
    assert!(painted(&s).is_empty());
    apply(&mut s, json!([{ "op": "line", "target": target(), "from": [-1000, -1000], "to": [1000, 1000], "color": "#ff0000" }]))
        .unwrap();
    let diagonal: BTreeSet<_> = (0..16).map(|i| (i, i)).collect();
    assert_eq!(painted(&s), diagonal);

    let min = i32::MIN;
    let max = i32::MAX;
    let limit = Some(ErrorCode::LimitExceeded);
    let extreme: [(Value, Option<ErrorCode>); 15] = [
        (json!({ "op": "rect", "target": target(), "from": [min, min], "to": [max, max], "color": "#0000ff", "filled": true }), None),
        (json!({ "op": "rect", "target": target(), "from": [min, min], "to": [max, max], "color": "#0000ff" }), None),
        (json!({ "op": "ellipse", "target": target(), "from": [min, min], "to": [max, max], "color": "#0000ff", "filled": true }), None),
        (json!({ "op": "ellipse", "target": target(), "from": [min, 3], "to": [max, 9], "color": "#0000ff" }), None),
        (json!({ "op": "polygon", "target": target(), "points": [[min, min], [max, 0], [0, max]], "color": "#0000ff", "filled": true }), None),
        (json!({ "op": "polygon", "target": target(), "points": [[min, min], [max, 0], [0, max]], "color": "#0000ff" }), None),
        (json!({ "op": "curve", "target": target(), "from": [min, min], "to": [max, max], "control": [[max, min]], "color": "#0000ff" }), limit),
        (json!({ "op": "curve", "target": target(), "from": [0, 0], "to": [15, 15], "control": [[max, min], [min, max]], "color": "#0000ff" }), None),
        (json!({ "op": "fill", "target": target(), "at": [max, min], "color": "#0000ff" }), None),
        (json!({ "op": "gradient", "target": target(), "from": [min, min], "to": [max, max], "colors": ["#000000", "#ffffff"], "kind": "radial" }), None),
        (json!({ "op": "erase", "target": target(), "rect": { "from": [min, min], "to": [max, max] } }), None),
        (json!({ "op": "pixels_grid", "target": target(), "x": max, "y": min, "rows": ["##"], "legend": { "#": "#ff0000" } }), None),
        (json!({ "op": "pixels", "target": target(), "points": [[max, max]], "color": "#ff0000", "tiled": "both", "brush": { "size": 64 } }), None),
        (json!({ "op": "ellipse", "target": target(), "from": [min, min], "to": [max, max], "color": "#0000ff", "tiled": "both", "filled": true }), limit),
        (json!({ "op": "rect", "target": target(), "from": [min, min], "to": [max, max], "color": "#0000ff", "tiled": "both", "filled": true,
                "symmetry": { "horizontal": true, "vertical": true } }), None),
    ];
    for (op, expected) in extreme {
        let mut t = session(16, 16);
        let result = apply(&mut t, json!([op.clone()]));
        assert_eq!(result.err().map(|e| e.code), expected, "{op}");
    }

    let mut full = session(16, 16);
    apply(
        &mut full,
        json!([{ "op": "rect", "target": target(), "from": [min, min], "to": [max, max], "color": "#0000ff", "filled": true }]),
    )
    .unwrap();
    assert_eq!(painted(&full).len(), 256, "a huge filled rect covers the canvas");
}

#[test]
fn draw_ops_round_trip_through_json() {
    let value = json!([
        { "op": "pixels", "target": { "layer": 1, "frame": 0 }, "points": [[0, 0]], "color": "#ff0000",
          "brush": { "size": 2, "shape": "circle" }, "ink": "simple",
          "symmetry": { "horizontal": true, "vertical": false, "axis_x": 4.0 }, "tiled": "none" },
        { "op": "fill", "target": { "layer": 1 }, "at": [1, 1], "color": { "index": 1 }, "contiguous": false, "tolerance": 3, "sample": "composite" },
        { "op": "gradient", "target": { "layer": 1 }, "from": [0, 0], "to": [1, 1], "colors": ["#000", "#fff"], "kind": "radial",
          "dither": "checker", "selection_only": false }
    ]);
    let parsed: Vec<Op> = serde_json::from_value(value).unwrap();
    assert_eq!(parsed[0].name(), "pixels");
    assert_eq!(parsed[1].name(), "fill");
    assert_eq!(parsed[2].name(), "gradient");
    let again: Vec<Op> = serde_json::from_value(serde_json::to_value(&parsed).unwrap()).unwrap();
    assert_eq!(parsed, again);
    let typo = serde_json::from_value::<Op>(json!({ "op": "line", "target": { "layer": 1 }, "from": [0, 0], "to": [1, 1], "color": "#fff", "colour": 1 }));
    assert!(typo.is_err());

    let schema = serde_json::to_value(schemars::schema_for!(Op)).unwrap().to_string();
    for name in ["pixels_grid", "lock_alpha", "bayer4", "selection_only", "axis_x"] {
        assert!(schema.contains(name), "schema mentions {name}");
    }
}

#[test]
fn dab_work_over_budget_is_rejected_quickly() {
    let mut s = session(1024, 1024);
    let started = Instant::now();
    for op in [
        json!({ "op": "rect", "target": target(), "from": [0, 0], "to": [1023, 1023], "color": "#ff0000", "filled": true,
                "brush": { "size": 64 } }),
        json!({ "op": "rect", "target": target(), "from": [0, 0], "to": [1023, 1023], "color": "#ff0000", "filled": true,
                "brush": { "size": 3 }, "symmetry": { "horizontal": true, "vertical": true } }),
        json!({ "op": "pixels", "target": target(), "points": vec![[500, 500]; 65_536], "color": "#ff0000",
                "brush": { "size": 64 } }),
    ] {
        let err = apply(&mut s, json!([op])).unwrap_err();
        assert_eq!(err.code, ErrorCode::LimitExceeded);
        assert!(err.message.contains("smaller brush"), "{}", err.message);
    }
    assert!(started.elapsed().as_secs_f32() < 2.0, "rejections took {:?}", started.elapsed());
    assert!(painted(&s).is_empty());

    // Just under the budget: a full-canvas filled rect with a 5 px square brush (about 26.7M writes).
    apply(
        &mut s,
        json!([{ "op": "rect", "target": target(), "from": [0, 0], "to": [1023, 1023], "color": "#ff0000", "filled": true,
                 "brush": { "size": 5 } }]),
    )
    .unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 0, 0), RED);
    assert_eq!(px(&s, "Layer 1", 0, 1023, 1023), RED);
}

#[test]
fn pixels_grid_cell_count_is_capped() {
    let mut s = session(16, 16);
    let over: Vec<String> = (0..257).map(|_| "#".repeat(256)).collect();
    let err = apply(
        &mut s,
        json!([{ "op": "pixels_grid", "target": target(), "x": 0, "y": 0, "rows": over, "legend": { "#": "#ff0000" } }]),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded);

    // Dots and spaces do not count, and exactly 65536 cells is allowed.
    let mut rows: Vec<String> = (0..256).map(|_| "#".repeat(256)).collect();
    rows.push(".".repeat(2048));
    rows.push(" ".repeat(2048));
    apply(
        &mut s,
        json!([{ "op": "pixels_grid", "target": target(), "x": 0, "y": 0, "rows": rows, "legend": { "#": "#ff0000" } }]),
    )
    .unwrap();
    assert_eq!(painted(&s).len(), 256);
}

#[test]
fn tiled_polygon_outline_is_capped_and_wrapped() {
    let mut s = session(8, 8);
    let zigzag: Vec<[i32; 2]> = (0..1024).map(|i| if i % 2 == 0 { [-4096, -4096] } else { [4096, 4096] }).collect();
    let started = Instant::now();
    let err = apply(
        &mut s,
        json!([{ "op": "polygon", "target": target(), "points": zigzag, "color": "#ff0000", "tiled": "both" }]),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded);
    assert!(started.elapsed().as_secs_f32() < 1.0, "rejection took {:?}", started.elapsed());

    // A large outline under the cap wraps into the canvas: edges at x, y = +-4000 land on row 0 and column 0.
    apply(
        &mut s,
        json!([{ "op": "polygon", "target": target(), "points": [[-4000, -4000], [4000, -4000], [4000, 4000], [-4000, 4000]],
                 "color": "#ff0000", "tiled": "both" }]),
    )
    .unwrap();
    let expected: BTreeSet<_> = (0..8).flat_map(|i| [(i, 0), (0, i)]).collect();
    assert_eq!(painted(&s), expected);

    let mut line = session(8, 8);
    apply(
        &mut line,
        json!([{ "op": "polygon", "target": target(), "points": [[0, 3], [15, 3]], "color": "#ff0000", "tiled": "x",
                 "symmetry": { "vertical": true } }]),
    )
    .unwrap();
    let expected: BTreeSet<_> = (0..8).flat_map(|x| [(x, 3), (x, 4)]).collect();
    assert_eq!(painted(&line), expected, "wrapping before mirroring matches mirroring before wrapping");
}
