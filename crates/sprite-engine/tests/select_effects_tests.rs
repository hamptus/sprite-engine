use serde_json::{json, Value};
use sprite_core::{color::Rgba, document::LayerId, selection::SelectionMask};
use sprite_engine::{
    error::ErrorCode,
    ops::Op,
    session::{ColorModeSpec, CreateSpec, CreatedRef, Session},
    EngineError,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

fn session(width: u32, height: u32) -> Session {
    Session::create(&serde_json::from_value(json!({ "width": width, "height": height })).unwrap()).unwrap()
}

fn session_with(spec: Value) -> Session {
    let spec: CreateSpec = serde_json::from_value(spec).unwrap();
    Session::create(&spec).unwrap()
}

fn apply(s: &mut Session, ops: Value) -> Result<Vec<CreatedRef>, EngineError> {
    let ops: Vec<Op> = serde_json::from_value(ops).expect("ops parse");
    s.apply(&ops, None).map(|(r, _)| r.created)
}

fn layer_id(s: &Session, name: &str) -> LayerId {
    s.document().layers().iter().find(|l| l.name == name).unwrap().id
}

fn px_on(s: &Session, layer: &str, frame: usize, x: i32, y: i32) -> Rgba {
    let id = layer_id(s, layer);
    match s.document().cel_image_buffer(id, frame).unwrap() {
        Some(buf) => buf.get_pixel(x, y),
        None => Rgba::TRANSPARENT,
    }
}

fn px(s: &Session, x: i32, y: i32) -> Rgba {
    px_on(s, "Layer 1", 0, x, y)
}

/// Every non-transparent pixel of a cel with its color.
fn pixels_of(s: &Session, layer: &str, frame: usize) -> BTreeMap<(i32, i32), Rgba> {
    let doc = s.document();
    let mut out = BTreeMap::new();
    for y in 0..doc.height() as i32 {
        for x in 0..doc.width() as i32 {
            let p = px_on(s, layer, frame, x, y);
            if p.a != 0 {
                out.insert((x, y), p);
            }
        }
    }
    out
}

fn painted(s: &Session) -> BTreeSet<(i32, i32)> {
    pixels_of(s, "Layer 1", 0).into_keys().collect()
}

fn selected(s: &Session) -> BTreeSet<(i32, i32)> {
    let Some(mask) = s.document().selection() else {
        return BTreeSet::new();
    };
    let mut out = BTreeSet::new();
    for y in 0..mask.height() as i32 {
        for x in 0..mask.width() as i32 {
            if mask.contains(x, y) {
                out.insert((x, y));
            }
        }
    }
    out
}

fn rect_set(x0: i32, y0: i32, x1: i32, y1: i32) -> BTreeSet<(i32, i32)> {
    (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).collect()
}

const RED: Rgba = Rgba::new(255, 0, 0, 255);
const GREEN: Rgba = Rgba::new(0, 255, 0, 255);
const BLUE: Rgba = Rgba::new(0, 0, 255, 255);

fn t() -> Value {
    json!({ "layer": "Layer 1" })
}

/// Paints a few distinct pixels so transforms have something asymmetric to move.
fn paint_pattern(s: &mut Session) {
    apply(
        s,
        json!([
            { "op": "pixels", "target": t(), "points": [[0, 0], [1, 0]], "color": "#ff0000" },
            { "op": "pixels", "target": t(), "points": [[0, 1]], "color": "#00ff00" },
            { "op": "pixels", "target": t(), "points": [[2, 2]], "color": "#0000ff" }
        ]),
    )
    .unwrap();
}

#[test]
fn select_rect_then_fill_only_inside() {
    let mut s = session(8, 8);
    apply(
        &mut s,
        json!([
            { "op": "select", "shape": { "rect": { "x": 2, "y": 2, "w": 3, "h": 3 } } },
            { "op": "fill", "target": t(), "at": [0, 0], "color": "#ff0000" }
        ]),
    )
    .unwrap();
    assert!(painted(&s).is_empty(), "a fill seeded outside the selection paints nothing");
    apply(&mut s, json!([{ "op": "fill", "target": t(), "at": [3, 3], "color": "#ff0000" }])).unwrap();
    assert_eq!(painted(&s), rect_set(2, 2, 4, 4));
    assert_eq!(px(&s, 3, 3), RED);
}

#[test]
fn select_add_subtract_intersect() {
    let mut s = session(10, 10);
    apply(&mut s, json!([{ "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 4, "h": 4 } } }])).unwrap();
    assert_eq!(selected(&s), rect_set(0, 0, 3, 3));
    apply(&mut s, json!([{ "op": "select", "shape": { "rect": { "x": 2, "y": 2, "w": 4, "h": 4 } }, "mode": "add" }]))
        .unwrap();
    let union: BTreeSet<_> = rect_set(0, 0, 3, 3).union(&rect_set(2, 2, 5, 5)).copied().collect();
    assert_eq!(selected(&s), union);
    apply(&mut s, json!([{ "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 3, "h": 3 } }, "mode": "subtract" }]))
        .unwrap();
    let diff: BTreeSet<_> = union.difference(&rect_set(0, 0, 2, 2)).copied().collect();
    assert_eq!(selected(&s), diff);
    apply(&mut s, json!([{ "op": "select", "shape": { "rect": { "x": 3, "y": 0, "w": 7, "h": 10 } }, "mode": "intersect" }]))
        .unwrap();
    let inter: BTreeSet<_> = diff.intersection(&rect_set(3, 0, 9, 9)).copied().collect();
    assert_eq!(selected(&s), inter);
    // Intersecting with something disjoint empties the selection, which means "nothing selected".
    apply(&mut s, json!([{ "op": "select", "shape": { "rect": { "x": 9, "y": 9, "w": 1, "h": 1 } }, "mode": "intersect" }]))
        .unwrap();
    assert!(s.document().selection().is_none());
    assert!(s.summary().selection.is_none());

    apply(&mut s, json!([{ "op": "select", "shape": { "ellipse": { "x": 0, "y": 0, "w": 5, "h": 5 } } }])).unwrap();
    let corners: BTreeSet<_> = [(0, 0), (4, 0), (0, 4), (4, 4)].into_iter().collect();
    assert_eq!(selected(&s), rect_set(0, 0, 4, 4).difference(&corners).copied().collect());
    apply(&mut s, json!([{ "op": "select", "shape": { "polygon": { "points": [[0, 0], [4, 0], [0, 4]] } } }])).unwrap();
    assert!(selected(&s).contains(&(1, 1)) && !selected(&s).contains(&(4, 4)));
    apply(&mut s, json!([{ "op": "select", "shape": "all" }])).unwrap();
    assert_eq!(selected(&s).len(), 100);
    let summary = s.summary().selection.unwrap();
    assert_eq!((summary.x, summary.y, summary.width, summary.height, summary.pixels), (0, 0, 10, 10, 100));
}

#[test]
fn select_by_color_contiguous() {
    let mut s = session(8, 4);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": t(), "from": [0, 0], "to": [1, 1], "color": "#ff0000", "filled": true },
            { "op": "rect", "target": t(), "from": [5, 0], "to": [6, 1], "color": "#fa0000", "filled": true },
            { "op": "pixels", "target": t(), "points": [[3, 3]], "color": "#00ff00" },
            { "op": "select", "shape": { "color": { "target": t(), "at": [0, 0] } } }
        ]),
    )
    .unwrap();
    assert_eq!(selected(&s), rect_set(0, 0, 1, 1));
    apply(&mut s, json!([{ "op": "select", "shape": { "color": { "target": t(), "at": [0, 0], "contiguous": false } } }]))
        .unwrap();
    assert_eq!(selected(&s), rect_set(0, 0, 1, 1), "tolerance 0 does not reach #fa0000");
    apply(
        &mut s,
        json!([{ "op": "select", "shape": { "color": { "target": t(), "at": [0, 0], "contiguous": false, "tolerance": 5 } } }]),
    )
    .unwrap();
    let both: BTreeSet<_> = rect_set(0, 0, 1, 1).union(&rect_set(5, 0, 6, 1)).copied().collect();
    assert_eq!(selected(&s), both);
    // Transparent pixels are a color too: the background around the shapes is one region.
    apply(&mut s, json!([{ "op": "select", "shape": { "color": { "target": t(), "at": [3, 0] } } }])).unwrap();
    assert_eq!(selected(&s).len(), 32 - 8 - 1);
    let err = apply(&mut s, json!([{ "op": "select", "shape": { "color": { "target": t(), "at": [8, 0] } } }])).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn move_selection_moves_pixels_and_clears_source() {
    let mut s = session(8, 8);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": t(), "from": [1, 1], "to": [2, 2], "color": "#ff0000", "filled": true },
            { "op": "pixels", "target": t(), "points": [[7, 7]], "color": "#0000ff" },
            { "op": "select", "shape": { "rect": { "x": 1, "y": 1, "w": 2, "h": 2 } } },
            { "op": "move", "target": t(), "dx": 3, "dy": 2 }
        ]),
    )
    .unwrap();
    let mut expected: BTreeSet<_> = rect_set(4, 3, 5, 4);
    expected.insert((7, 7));
    assert_eq!(painted(&s), expected, "the selected block moved and the source is cleared");
    assert_eq!(px(&s, 4, 3), RED);
    assert_eq!(px(&s, 7, 7), BLUE, "unselected pixels stay");
    assert_eq!(selected(&s), rect_set(4, 3, 5, 4), "the selection follows the pixels");

    // Without a selection the whole cel moves; pixels pushed off the canvas are gone.
    apply(&mut s, json!([{ "op": "deselect" }, { "op": "move", "target": t(), "dx": -4, "dy": 0 }])).unwrap();
    let expected: BTreeSet<_> = rect_set(0, 3, 1, 4).into_iter().chain([(3, 7)]).collect();
    assert_eq!(painted(&s), expected);
}

#[test]
fn rotate_90_exact() {
    // Nothing selected: the drawn area (3x3 at the origin here) turns about its own center, so
    // (x, y) goes to (2 - y, x) for a clockwise quarter turn.
    let mut s = session(4, 4);
    paint_pattern(&mut s);
    let before = pixels_of(&s, "Layer 1", 0);
    apply(&mut s, json!([{ "op": "rotate", "target": t(), "degrees": 90 }])).unwrap();
    let expected: BTreeMap<_, _> = before.iter().map(|(&(x, y), &c)| ((2 - y, x), c)).collect();
    assert_eq!(pixels_of(&s, "Layer 1", 0), expected);
    apply(&mut s, json!([{ "op": "rotate", "target": t(), "degrees": -90, "algorithm": "nearest" }])).unwrap();
    assert_eq!(pixels_of(&s, "Layer 1", 0), before, "-90 undoes 90 exactly");
    apply(&mut s, json!([{ "op": "rotate", "target": t(), "degrees": 180 }])).unwrap();
    let expected: BTreeMap<_, _> = before.iter().map(|(&(x, y), &c)| ((2 - x, 2 - y), c)).collect();
    assert_eq!(pixels_of(&s, "Layer 1", 0), expected);

    // A 3x1 selection turns into 1x3 around the same center.
    let mut s = session(5, 5);
    apply(
        &mut s,
        json!([
            { "op": "pixels", "target": t(), "points": [[1, 2]], "color": "#ff0000" },
            { "op": "pixels", "target": t(), "points": [[2, 2]], "color": "#00ff00" },
            { "op": "pixels", "target": t(), "points": [[3, 2]], "color": "#0000ff" },
            { "op": "select", "shape": { "rect": { "x": 1, "y": 2, "w": 3, "h": 1 } } },
            { "op": "rotate", "target": t(), "degrees": 90 }
        ]),
    )
    .unwrap();
    let expected: BTreeMap<_, _> = [((2, 1), RED), ((2, 2), GREEN), ((2, 3), BLUE)].into_iter().collect();
    assert_eq!(pixels_of(&s, "Layer 1", 0), expected);
    assert_eq!(selected(&s), rect_set(2, 1, 2, 3));
}

#[test]
fn rotsprite_45_keeps_single_pixel_lines() {
    let mut s = session(32, 32);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": t(), "from": [8, 8], "to": [23, 23], "color": "#1a1c2c" },
            { "op": "line", "target": t(), "from": [8, 15], "to": [23, 15], "color": "#ff004d" },
            { "op": "pixels", "target": t(), "points": [[12, 12]], "color": "#29adff" }
        ]),
    )
    .unwrap();
    let source_colors: BTreeSet<[u8; 4]> = pixels_of(&s, "Layer 1", 0).values().map(|c| c.to_array()).collect();
    apply(
        &mut s,
        json!([
            { "op": "select", "shape": { "rect": { "x": 8, "y": 8, "w": 16, "h": 16 } } },
            { "op": "rotate", "target": t(), "degrees": 45, "algorithm": "rotsprite" }
        ]),
    )
    .unwrap();
    let after = pixels_of(&s, "Layer 1", 0);
    assert!(after.len() > 40, "the rotated outline is drawn ({} pixels)", after.len());
    for (p, c) in &after {
        assert!(source_colors.contains(&c.to_array()), "pixel {p:?} has new color {c:?}");
    }
    // A one pixel outline stays thin: no 2x2 block is entirely outline color.
    let dark = Rgba::new(0x1a, 0x1c, 0x2c, 255);
    let is_dark = |x: i32, y: i32| after.get(&(x, y)) == Some(&dark);
    for y in 0..31 {
        for x in 0..31 {
            assert!(
                !(is_dark(x, y) && is_dark(x + 1, y) && is_dark(x, y + 1) && is_dark(x + 1, y + 1)),
                "2x2 outline block at {x},{y}"
            );
        }
    }
}

#[test]
fn flip_horizontal_exact() {
    let mut s = session(5, 3);
    paint_pattern(&mut s);
    let before = pixels_of(&s, "Layer 1", 0);
    apply(&mut s, json!([{ "op": "flip", "target": t(), "axis": "horizontal" }])).unwrap();
    let expected: BTreeMap<_, _> = before.iter().map(|(&(x, y), &c)| ((4 - x, y), c)).collect();
    assert_eq!(pixels_of(&s, "Layer 1", 0), expected);
    apply(&mut s, json!([{ "op": "flip", "target": t(), "axis": "horizontal" }, { "op": "flip", "target": t(), "axis": "vertical" }]))
        .unwrap();
    let expected: BTreeMap<_, _> = before.iter().map(|(&(x, y), &c)| ((x, 2 - y), c)).collect();
    assert_eq!(pixels_of(&s, "Layer 1", 0), expected);

    // With a selection only the selected box flips, inside its own bounds.
    let mut s = session(6, 2);
    apply(
        &mut s,
        json!([
            { "op": "pixels", "target": t(), "points": [[0, 0]], "color": "#00ff00" },
            { "op": "pixels", "target": t(), "points": [[2, 0]], "color": "#ff0000" },
            { "op": "select", "shape": { "rect": { "x": 2, "y": 0, "w": 3, "h": 2 } } },
            { "op": "flip", "target": t(), "axis": "horizontal" }
        ]),
    )
    .unwrap();
    let expected: BTreeMap<_, _> = [((0, 0), GREEN), ((4, 0), RED)].into_iter().collect();
    assert_eq!(pixels_of(&s, "Layer 1", 0), expected);
}

#[test]
fn outline_outside_cross_exact() {
    let mut s = session(7, 7);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": t(), "from": [2, 2], "to": [4, 4], "color": "#ff0000", "filled": true },
            { "op": "outline", "target": t(), "color": "#0000ff" }
        ]),
    )
    .unwrap();
    let ring: BTreeSet<_> =
        (2..=4).flat_map(|i| [(i, 1), (i, 5), (1, i), (5, i)]).collect();
    let all = pixels_of(&s, "Layer 1", 0);
    let blue: BTreeSet<_> = all.iter().filter(|(_, &c)| c == BLUE).map(|(&p, _)| p).collect();
    assert_eq!(blue, ring, "plus-shaped ring with no corners");
    assert_eq!(all.len(), 9 + 12);

    // Square matrix adds the four corners.
    apply(&mut s, json!([{ "op": "clear", "target": t() },
        { "op": "rect", "target": t(), "from": [2, 2], "to": [4, 4], "color": "#ff0000", "filled": true },
        { "op": "outline", "target": t(), "color": "#0000ff", "matrix": "square" }]))
    .unwrap();
    assert_eq!(pixels_of(&s, "Layer 1", 0).len(), 25);

    // Inside places the outline on the shape's own edge pixels.
    let mut s = session(7, 7);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": t(), "from": [2, 2], "to": [4, 4], "color": "#ff0000", "filled": true },
            { "op": "outline", "target": t(), "color": "#0000ff", "place": "inside" }
        ]),
    )
    .unwrap();
    let all = pixels_of(&s, "Layer 1", 0);
    assert_eq!(all.len(), 9);
    assert_eq!(all[&(3, 3)], RED);
    assert_eq!(all.values().filter(|&&c| c == BLUE).count(), 8);
}

#[test]
fn effects_apply_to_all_frames_of_tag() {
    let mut s = session(4, 4);
    apply(
        &mut s,
        json!([
            { "op": "pixels", "target": t(), "points": [[1, 1]], "color": "#ff0000" },
            { "op": "add_frame", "copy": true },
            { "op": "add_frame", "copy": true },
            { "op": "add_frame", "copy": true },
            { "op": "add_tag", "name": "walk", "from": 1, "to": 2 },
            { "op": "invert", "target": t(), "frames": { "tag": "walk" } }
        ]),
    )
    .unwrap();
    let cyan = Rgba::new(0, 255, 255, 255);
    assert_eq!(px_on(&s, "Layer 1", 0, 1, 1), RED);
    assert_eq!(px_on(&s, "Layer 1", 1, 1, 1), cyan);
    assert_eq!(px_on(&s, "Layer 1", 2, 1, 1), cyan);
    assert_eq!(px_on(&s, "Layer 1", 3, 1, 1), RED);

    // Without frames, only the target frame changes.
    apply(&mut s, json!([{ "op": "invert", "target": { "layer": "Layer 1", "frame": 3 } }])).unwrap();
    assert_eq!(px_on(&s, "Layer 1", 3, 1, 1), cyan);
    assert_eq!(px_on(&s, "Layer 1", 0, 1, 1), RED);

    // Linked cels share one image: inverting all frames inverts it once, not once per frame.
    apply(&mut s, json!([{ "op": "link_cels", "layer": "Layer 1", "frames": "all" }])).unwrap();
    apply(&mut s, json!([{ "op": "invert", "target": t(), "frames": "all" }])).unwrap();
    for f in 0..4 {
        assert_eq!(px_on(&s, "Layer 1", f, 1, 1), cyan, "frame {f}");
    }

    // Effects are masked by the selection.
    let mut s = session(4, 1);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": t(), "from": [0, 0], "to": [3, 0], "color": "#ff0000" },
            { "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 2, "h": 1 } } },
            { "op": "brightness_contrast", "target": t(), "brightness": -100 }
        ]),
    )
    .unwrap();
    assert_eq!(px(&s, 0, 0), Rgba::new(0, 0, 0, 255));
    assert_eq!(px(&s, 3, 0), RED);
}

#[test]
fn replace_color_with_tolerance() {
    let mut s = session(3, 1);
    apply(
        &mut s,
        json!([
            { "op": "pixels", "target": t(), "points": [[0, 0]], "color": "#fa0000" },
            { "op": "pixels", "target": t(), "points": [[1, 0]], "color": "#c80000" },
            { "op": "replace_color", "target": t(), "from": "#ff0000", "to": "#00ff00", "tolerance": 10 }
        ]),
    )
    .unwrap();
    assert_eq!(px(&s, 0, 0), GREEN);
    assert_eq!(px(&s, 1, 0), Rgba::new(200, 0, 0, 255));
    assert_eq!(px(&s, 2, 0), Rgba::TRANSPARENT);
    // Replacing transparent fills the empty pixels, even on an empty cel.
    apply(&mut s, json!([{ "op": "replace_color", "target": t(), "from": "transparent", "to": "#0000ff" }])).unwrap();
    assert_eq!(px(&s, 2, 0), BLUE);
    apply(&mut s, json!([{ "op": "add_layer", "name": "empty" },
        { "op": "replace_color", "target": { "layer": "empty" }, "from": "transparent", "to": "#0000ff" }]))
    .unwrap();
    assert_eq!(px_on(&s, "empty", 0, 1, 0), BLUE);
}

#[test]
fn quantize_limits_palette() {
    let mut s = session(20, 1);
    let ops: Vec<Value> = (0..20)
        .map(|i| json!({ "op": "pixels", "target": t(), "points": [[i, 0]], "color": format!("#{:02x}{:02x}40", i * 12, 255 - i * 12) }))
        .collect();
    apply(&mut s, Value::Array(ops)).unwrap();
    apply(&mut s, json!([{ "op": "quantize_palette", "max_colors": 4 }])).unwrap();
    assert!(s.summary().palette_size <= 4, "{}", s.summary().palette_size);
    assert!(s.summary().palette_size >= 2);
    assert_eq!(px(&s, 0, 0), Rgba::new(0, 255, 0x40, 255), "rgba pixels are untouched");

    // In indexed mode the pixels are remapped and index 0 stays transparent.
    let mut s = session_with(json!({ "width": 20, "height": 1, "color_mode": "indexed", "palette": "db32" }));
    let ops: Vec<Value> =
        (0..20).map(|i| json!({ "op": "pixels", "target": t(), "points": [[i, 0]], "color": { "index": i + 1 } })).collect();
    apply(&mut s, Value::Array(ops)).unwrap();
    apply(&mut s, json!([{ "op": "quantize_palette", "max_colors": 5 }])).unwrap();
    let pal = &s.document().palette;
    assert!(pal.len() <= 5);
    assert_eq!(pal.get(0).unwrap().a, 0);
    for x in 0..20 {
        let p = px(&s, x, 0);
        assert!(pal.colors().contains(&p), "pixel {x} {p:?} is a palette color");
    }
    let err = apply(&mut s, json!([{ "op": "quantize_palette", "max_colors": 1 }])).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn set_color_mode_indexed_then_back_roundtrips_colors() {
    let mut s = session_with(json!({ "width": 8, "height": 2, "palette": "pico-8" }));
    let ops: Vec<Value> =
        (0..16).map(|i| json!({ "op": "pixels", "target": t(), "points": [[i % 8, i / 8]], "color": { "index": i } })).collect();
    apply(&mut s, Value::Array(ops)).unwrap();
    let before = pixels_of(&s, "Layer 1", 0);
    apply(&mut s, json!([{ "op": "set_color_mode", "mode": "indexed" }])).unwrap();
    assert_eq!(s.summary().color_mode, ColorModeSpec::Indexed);
    assert_eq!(s.document().palette.get(0).unwrap().a, 0, "a transparent entry is added at index 0");
    assert_eq!(s.summary().palette_size, 17);
    apply(&mut s, json!([{ "op": "set_color_mode", "mode": "rgba" }])).unwrap();
    assert_eq!(pixels_of(&s, "Layer 1", 0), before);

    // Off-palette colors snap to the nearest entry; dithering mixes entries.
    let mut s = session_with(json!({ "width": 8, "height": 8, "palette": ["#000000", "#ffffff"] }));
    apply(&mut s, json!([{ "op": "rect", "target": t(), "from": [0, 0], "to": [7, 7], "color": "#808080", "filled": true }])).unwrap();
    apply(&mut s, json!([{ "op": "set_color_mode", "mode": "indexed", "dither": "ordered" }])).unwrap();
    let colors: BTreeSet<[u8; 4]> = pixels_of(&s, "Layer 1", 0).values().map(|c| c.to_array()).collect();
    assert_eq!(colors, [[0, 0, 0, 255], [255, 255, 255, 255]].into_iter().collect());
    let mut s = session_with(json!({ "width": 8, "height": 8, "palette": ["#000000", "#ffffff"] }));
    apply(&mut s, json!([{ "op": "rect", "target": t(), "from": [0, 0], "to": [7, 7], "color": "#808080", "filled": true }])).unwrap();
    apply(&mut s, json!([{ "op": "set_color_mode", "mode": "indexed", "dither": "floyd_steinberg" }])).unwrap();
    let whites = pixels_of(&s, "Layer 1", 0).values().filter(|c| c.r == 255).count();
    assert!((24..=40).contains(&whites), "about half white, got {whites}");
    apply(&mut s, json!([{ "op": "set_color_mode", "mode": "grayscale" }])).unwrap();
    assert_eq!(s.summary().color_mode, ColorModeSpec::Grayscale);
    let err = apply(&mut s, json!([{ "op": "set_color_mode", "mode": "rgba", "dither": "ordered" }])).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn resize_canvas_anchor_center_offsets_cels() {
    let mut s = session(4, 4);
    apply(
        &mut s,
        json!([
            { "op": "pixels", "target": t(), "points": [[0, 0], [3, 3]], "color": "#ff0000" },
            { "op": "add_slice", "name": "hit", "bounds": { "x": 1, "y": 1, "w": 2, "h": 2 } },
            { "op": "resize_canvas", "width": 8, "height": 8 }
        ]),
    )
    .unwrap();
    assert_eq!((s.summary().width, s.summary().height), (8, 8));
    assert_eq!(painted(&s), [(2, 2), (5, 5)].into_iter().collect());
    assert_eq!(s.document().slices()[0].key.x, 3, "slices move with the content");
    apply(&mut s, json!([{ "op": "resize_canvas", "width": 7, "height": 6, "anchor": "bottom_right" }])).unwrap();
    assert_eq!(painted(&s), [(1, 0), (4, 3)].into_iter().collect());
    apply(&mut s, json!([{ "op": "resize_canvas", "width": 9, "height": 6, "anchor": "top_left" }])).unwrap();
    assert_eq!(painted(&s), [(1, 0), (4, 3)].into_iter().collect());
    apply(&mut s, json!([{ "op": "scale_sprite", "width": 18, "height": 12 }])).unwrap();
    assert_eq!(painted(&s), rect_set(2, 0, 3, 1).union(&rect_set(8, 6, 9, 7)).copied().collect());
    let err = apply(&mut s, json!([{ "op": "resize_canvas", "width": 2000, "height": 6 }])).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn structural_size_change_clears_selection() {
    let mut s = session(8, 8);
    apply(&mut s, json!([{ "op": "select", "shape": "all" }, { "op": "resize_canvas", "width": 10, "height": 8 }])).unwrap();
    assert!(s.document().selection().is_none());
    apply(&mut s, json!([{ "op": "select", "shape": "all" }, { "op": "scale_sprite", "width": 20, "height": 16 }])).unwrap();
    assert!(s.document().selection().is_none());
    // Frame and layer edits keep it.
    apply(&mut s, json!([{ "op": "select", "shape": "all" }, { "op": "add_frame" }, { "op": "add_layer", "name": "x" }])).unwrap();
    assert!(s.document().selection().is_some());
}

#[test]
fn selection_survives_save_and_load() {
    let mut s = session(16, 16);
    apply(&mut s, json!([{ "op": "select", "shape": { "ellipse": { "x": 2, "y": 3, "w": 9, "h": 7 } } }])).unwrap();
    let before = selected(&s);
    let loaded = Session::load(&s.save().unwrap()).unwrap();
    assert_eq!(selected(&loaded), before);
    assert!(!before.is_empty());
    // Not part of the .aseprite format, so it never reaches Aseprite.
    let ase = sprite_core::codecs::aseprite::encode_aseprite(loaded.document()).unwrap();
    let decoded = sprite_core::codecs::aseprite::decode_aseprite("s", &ase).unwrap();
    assert!(decoded.selection().is_none());
    let mut loaded = loaded;
    apply(&mut loaded, json!([{ "op": "rect", "target": t(), "from": [0, 0], "to": [15, 15], "color": "#ff0000", "filled": true }]))
        .unwrap();
    assert_eq!(painted(&loaded), before, "drawing after a load is still masked");
}

#[test]
fn revert_restores_previous_selection() {
    let mut s = session(8, 8);
    apply(&mut s, json!([{ "op": "select", "shape": { "rect": { "x": 1, "y": 1, "w": 2, "h": 2 } } }])).unwrap();
    let first = selected(&s);
    let ops: Vec<Op> = serde_json::from_value(json!([
        { "op": "select", "shape": { "rect": { "x": 4, "y": 4, "w": 3, "h": 3 } }, "mode": "add" },
        { "op": "grow_selection", "px": 1 }
    ]))
    .unwrap();
    let (_, record) = s.apply(&ops, None).unwrap();
    let second = selected(&s);
    assert_ne!(first, second);
    let redo = s.revert(&record).unwrap();
    assert_eq!(selected(&s), first);
    s.revert(&redo).unwrap();
    assert_eq!(selected(&s), second);
    // Records survive serialization with the selection in them.
    let deselect: Vec<Op> = serde_json::from_value(json!([{ "op": "deselect" }])).unwrap();
    let (_, record) = s.apply(&deselect, None).unwrap();
    assert!(s.document().selection().is_none());
    let record = sprite_engine::UndoRecord::from_bytes(&record.to_bytes()).unwrap();
    s.revert(&record).unwrap();
    assert_eq!(selected(&s), second);
}

#[test]
fn draw_ops_are_masked_by_active_selection() {
    let mut s = session(8, 8);
    apply(
        &mut s,
        json!([
            { "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 4, "h": 8 } } },
            { "op": "line", "target": t(), "from": [0, 2], "to": [7, 2], "color": "#ff0000" },
            { "op": "pixels", "target": t(), "points": [[1, 5], [6, 5]], "color": "#ff0000" },
            { "op": "erase", "target": t(), "points": [[0, 2]] }
        ]),
    )
    .unwrap();
    assert_eq!(painted(&s), [(1, 2), (2, 2), (3, 2), (1, 5)].into_iter().collect());
    apply(&mut s, json!([{ "op": "deselect" }, { "op": "pixels", "target": t(), "points": [[6, 5]], "color": "#ff0000" }]))
        .unwrap();
    assert!(painted(&s).contains(&(6, 5)));
}

#[test]
fn gradient_respects_selection_without_selection_only() {
    let mut s = session(6, 6);
    apply(
        &mut s,
        json!([
            { "op": "select", "shape": { "rect": { "x": 1, "y": 1, "w": 2, "h": 2 } } },
            { "op": "gradient", "target": t(), "from": [0, 0], "to": [5, 0], "colors": ["#000000", "#ffffff"] }
        ]),
    )
    .unwrap();
    assert_eq!(painted(&s), rect_set(1, 1, 2, 2));
    apply(
        &mut s,
        json!([{ "op": "gradient", "target": t(), "from": [0, 0], "to": [5, 0], "colors": ["#000000", "#ffffff"], "selection_only": true }]),
    )
    .unwrap();
    assert_eq!(painted(&s), rect_set(1, 1, 2, 2));
    let err = apply(
        &mut s,
        json!([{ "op": "deselect" },
               { "op": "gradient", "target": t(), "from": [0, 0], "to": [5, 0], "colors": ["#000000", "#ffffff"], "selection_only": true }]),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::NoSelection);
    assert_eq!(err.op_index, Some(1));
    assert!(s.document().selection().is_some(), "the failed batch kept the selection");
    apply(&mut s, json!([{ "op": "deselect" }])).unwrap();
    // With no selection a gradient fills the cel, so it refuses to cover existing pixels unasked.
    let err = apply(&mut s, json!([{ "op": "gradient", "target": t(), "from": [0, 0], "to": [5, 0], "colors": ["#000000", "#ffffff"] }]))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
    apply(
        &mut s,
        json!([{ "op": "gradient", "target": t(), "from": [0, 0], "to": [5, 0], "colors": ["#000000", "#ffffff"], "overwrite": true }]),
    )
    .unwrap();
    assert_eq!(painted(&s).len(), 36, "with no selection a gradient fills the cel");
}

#[test]
fn grow_shrink_invert_and_deselect() {
    let mut s = session(9, 9);
    apply(&mut s, json!([{ "op": "select", "shape": { "rect": { "x": 4, "y": 4, "w": 1, "h": 1 } } }, { "op": "grow_selection", "px": 2 }]))
        .unwrap();
    let diamond: BTreeSet<_> = rect_set(0, 0, 8, 8).into_iter().filter(|&(x, y)| (x - 4).abs() + (y - 4).abs() <= 2).collect();
    assert_eq!(selected(&s), diamond);
    apply(&mut s, json!([{ "op": "shrink_selection", "px": 1 }])).unwrap();
    let small: BTreeSet<_> = rect_set(0, 0, 8, 8).into_iter().filter(|&(x, y)| (x - 4).abs() + (y - 4).abs() <= 1).collect();
    assert_eq!(selected(&s), small);
    apply(&mut s, json!([{ "op": "invert_selection" }])).unwrap();
    assert_eq!(selected(&s).len(), 81 - 5);
    apply(&mut s, json!([{ "op": "deselect" }])).unwrap();
    assert!(s.document().selection().is_none());
    apply(&mut s, json!([{ "op": "invert_selection" }])).unwrap();
    assert_eq!(selected(&s).len(), 81, "inverting nothing selects everything");
    apply(&mut s, json!([{ "op": "shrink_selection", "px": 5 }])).unwrap();
    assert!(s.document().selection().is_none(), "shrinking past the middle leaves nothing");
    for op in ["grow_selection", "shrink_selection"] {
        let err = apply(&mut s, json!([{ "op": op, "px": 1 }])).unwrap_err();
        assert_eq!(err.code, ErrorCode::NoSelection, "{op}");
    }
    // Huge radii cost the same as small ones.
    let mut big = session(1024, 1024);
    let started = Instant::now();
    apply(&mut big, json!([{ "op": "select", "shape": { "rect": { "x": 500, "y": 500, "w": 4, "h": 4 } } },
        { "op": "grow_selection", "px": 60000 }, { "op": "shrink_selection", "px": 60000 }]))
    .unwrap();
    assert!(started.elapsed().as_secs() < 10);
}

#[test]
fn copy_to_scale_and_clear() {
    let mut s = session(8, 8);
    apply(
        &mut s,
        json!([
            { "op": "add_layer", "name": "copy" },
            { "op": "rect", "target": t(), "from": [0, 0], "to": [1, 1], "color": "#ff0000", "filled": true },
            { "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 1, "h": 2 } } },
            { "op": "copy_to", "target": t(), "to": { "layer": "copy" }, "dx": 5, "dy": 1 }
        ]),
    )
    .unwrap();
    assert_eq!(pixels_of(&s, "copy", 0).into_keys().collect::<BTreeSet<_>>(), rect_set(5, 1, 5, 2));
    assert_eq!(painted(&s), rect_set(0, 0, 1, 1), "the source is untouched");
    assert_eq!(selected(&s), rect_set(0, 0, 0, 1), "copying keeps the selection");

    // Scaling anchors at the selection's top-left corner and covers the unselected column.
    apply(&mut s, json!([{ "op": "scale", "target": t(), "sx": 3, "sy": 2 }])).unwrap();
    assert_eq!(painted(&s), rect_set(0, 0, 2, 3));
    assert_eq!(selected(&s), rect_set(0, 0, 2, 3));

    apply(&mut s, json!([{ "op": "pixels", "target": t(), "points": [[7, 7]], "color": "#ff0000" }])).unwrap();
    assert!(painted(&s).len() == 12, "drawing outside the selection is masked");
    apply(&mut s, json!([{ "op": "select", "shape": "all" }, { "op": "pixels", "target": t(), "points": [[7, 7]], "color": "#ff0000" },
        { "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 3, "h": 4 } } }, { "op": "clear", "target": t() }]))
    .unwrap();
    assert_eq!(painted(&s), [(7, 7)].into_iter().collect(), "clear empties only the selection");
    apply(&mut s, json!([{ "op": "deselect" }, { "op": "clear", "target": { "layer": "copy" } }])).unwrap();
    assert!(pixels_of(&s, "copy", 0).is_empty());

    let err = apply(&mut s, json!([{ "op": "scale", "target": t(), "sx": 0, "sy": 1 }])).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
    let err = apply(&mut s, json!([{ "op": "scale", "target": t(), "sx": 4096, "sy": 1 }])).unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded);
}

#[test]
fn palette_operations() {
    let mut s = session_with(json!({ "width": 4, "height": 1, "palette": ["#000000", "#ff0000", "#00ff00"] }));
    let created = apply(&mut s, json!([{ "op": "add_ramp", "from": "#000000", "to": "#ffffff", "steps": 3 }])).unwrap();
    // Black is already in the palette, so the ramp adds only its other two colors.
    assert_eq!(created, vec![CreatedRef::PaletteEntries { first: 3, count: 2 }]);
    assert_eq!(s.document().palette.get(3).unwrap(), Rgba::new(128, 128, 128, 255));
    apply(&mut s, json!([{ "op": "set_palette_color", "index": 1, "color": "#0000ff" }])).unwrap();
    assert_eq!(s.document().palette.get(1).unwrap(), BLUE);
    apply(&mut s, json!([{ "op": "sort_palette", "by": "luminance" }])).unwrap();
    let lum: Vec<f32> = s.document().palette.colors().iter().map(|c| c.luminance()).collect();
    assert!(lum.windows(2).all(|w| w[0] <= w[1]));
    apply(&mut s, json!([{ "op": "set_palette", "preset": "gameboy" }])).unwrap();
    assert_eq!(s.summary().palette_size, 4);
    apply(&mut s, json!([{ "op": "set_palette", "colors": ["#123456", { "index": 0 }] }])).unwrap();
    assert_eq!(s.summary().palette_size, 2);
    for bad in [
        json!({ "op": "set_palette" }),
        json!({ "op": "set_palette", "preset": "nope" }),
        json!({ "op": "set_palette", "colors": [] }),
        json!({ "op": "set_palette_color", "index": 9, "color": "#000" }),
        json!({ "op": "add_ramp", "from": "#000", "to": "#fff", "steps": 1 }),
        json!({ "op": "add_ramp", "from": "#000", "to": "#fff", "steps": 255 }),
    ] {
        let err = apply(&mut s, json!([bad])).unwrap_err();
        assert!(matches!(err.code, ErrorCode::InvalidInput | ErrorCode::LimitExceeded), "{bad}: {err:?}");
    }

    // Indexed sprites keep their pixels on palette indexes: recoloring an entry recolors its pixels.
    let mut s = session_with(json!({ "width": 3, "height": 1, "color_mode": "indexed", "palette": ["#000000", "#ff0000", "#00ff00"] }));
    apply(
        &mut s,
        json!([
            { "op": "pixels", "target": t(), "points": [[0, 0]], "color": { "index": 2 } },
            { "op": "pixels", "target": t(), "points": [[1, 0]], "color": { "index": 3 } },
            { "op": "set_palette_color", "index": 2, "color": "#0000ff" }
        ]),
    )
    .unwrap();
    assert_eq!(px(&s, 0, 0), BLUE);
    assert_eq!(px(&s, 1, 0), GREEN);
    apply(&mut s, json!([{ "op": "sort_palette", "by": "hue" }])).unwrap();
    assert_eq!(s.document().palette.get(0).unwrap().a, 0, "the transparent entry stays at index 0");
    assert_eq!((px(&s, 0, 0), px(&s, 1, 0)), (BLUE, GREEN), "sorting never changes how the sprite looks");
    // After the hue sort the entries are [transparent, black, green, blue].
    assert_eq!(s.document().palette.get(3).unwrap(), BLUE);
    apply(&mut s, json!([{ "op": "set_palette", "colors": ["transparent", "#111111", "#222222", "#333333", "#444444"] }])).unwrap();
    assert_eq!(px(&s, 0, 0), Rgba::new(0x33, 0x33, 0x33, 255), "pixels keep their index");
    assert_eq!(px(&s, 1, 0), Rgba::new(0x22, 0x22, 0x22, 255));
}

#[test]
fn slices_add_update_and_remove() {
    let mut s = session(16, 16);
    apply(&mut s, json!([{ "op": "add_frame" }, { "op": "add_frame" }])).unwrap();
    let created = apply(
        &mut s,
        json!([{ "op": "add_slice", "name": "button", "bounds": { "x": 1, "y": 2, "w": 8, "h": 6 },
                 "center": { "x": 2, "y": 2, "w": 4, "h": 2 }, "pivot": [4, 6], "color": "#ff0000" }]),
    )
    .unwrap();
    assert!(matches!(&created[..], [CreatedRef::Slice { name, .. }] if name == "button"));
    let slice = &s.document().slices()[0];
    assert_eq!((slice.key.x, slice.key.y, slice.key.width, slice.key.height), (1, 2, 8, 6));
    assert_eq!(slice.key.center, Some((2, 2, 4, 2)));
    assert_eq!(slice.key.pivot, Some((4, 6)));
    assert_eq!(slice.color, RED);
    // Adding the same name at a later frame adds a keyframe.
    apply(&mut s, json!([{ "op": "add_slice", "name": "button", "bounds": { "x": 3, "y": 2, "w": 8, "h": 6 }, "frame": 2 }]))
        .unwrap();
    let slice = &s.document().slices()[0];
    assert_eq!(s.document().slices().len(), 1);
    assert_eq!(slice.key_at(1).unwrap().x, 1);
    assert_eq!(slice.key_at(2).unwrap().x, 3);
    for bad in [
        json!({ "op": "add_slice", "name": "a", "bounds": { "x": 0, "y": 0, "w": 0, "h": 2 } }),
        json!({ "op": "add_slice", "name": "a", "bounds": { "x": 0, "y": 0, "w": 4, "h": 4 }, "center": { "x": 2, "y": 2, "w": 4, "h": 1 } }),
        json!({ "op": "remove_slice", "name": "nope" }),
    ] {
        let err = apply(&mut s, json!([bad])).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "{bad}");
    }
    let err = apply(&mut s, json!([{ "op": "add_slice", "name": "a", "bounds": { "x": 0, "y": 0, "w": 4, "h": 4 }, "frame": 9 }]))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::FrameOutOfRange);
    apply(&mut s, json!([{ "op": "remove_slice", "name": "button" }])).unwrap();
    assert!(s.document().slices().is_empty());
}

#[test]
fn effect_parameters_and_layers_are_checked() {
    let mut s = session(4, 4);
    apply(&mut s, json!([{ "op": "add_layer", "name": "g", "kind": "group" },
        { "op": "add_layer", "name": "locked" }, { "op": "set_layer", "layer": "locked", "locked": true }]))
    .unwrap();
    let cases = [
        (json!({ "op": "brightness_contrast", "target": t(), "brightness": 101 }), ErrorCode::InvalidInput),
        (json!({ "op": "hsv", "target": t(), "hue": 200.0 }), ErrorCode::InvalidInput),
        (json!({ "op": "hsv", "target": t(), "saturation": -1.5 }), ErrorCode::InvalidInput),
        (json!({ "op": "invert", "target": { "layer": "g" } }), ErrorCode::IncompatibleLayer),
        (json!({ "op": "invert", "target": { "layer": "locked" } }), ErrorCode::InvalidInput),
        (json!({ "op": "move", "target": { "layer": "locked" }, "dx": 1, "dy": 0 }), ErrorCode::InvalidInput),
        (json!({ "op": "invert", "target": t(), "frames": [3] }), ErrorCode::FrameOutOfRange),
        (json!({ "op": "despeckle", "target": t(), "frames": { "tag": "nope" } }), ErrorCode::TagNotFound),
        (json!({ "op": "rotate", "target": t(), "degrees": 1e39 }), ErrorCode::InvalidInput),
        (json!({ "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 0, "h": 1 } } }), ErrorCode::InvalidInput),
        (json!({ "op": "select", "shape": { "polygon": { "points": [[0, 0], [1, 1]] } } }), ErrorCode::InvalidInput),
    ];
    for (op, code) in cases {
        let err = apply(&mut s, json!([op.clone()])).unwrap_err();
        assert_eq!(err.code, code, "{op}: {err:?}");
    }
    // Every effect runs on a real cel without trouble.
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": t(), "from": [0, 0], "to": [3, 3], "color": "#804020", "filled": true },
            { "op": "brightness_contrast", "target": t(), "brightness": 10, "contrast": -20 },
            { "op": "hsv", "target": t(), "hue": 30.0, "saturation": 0.1, "value": -0.1 },
            { "op": "convolve", "target": t(), "preset": "blur" },
            { "op": "convolve", "target": t(), "preset": "sharpen" },
            { "op": "convolve", "target": t(), "preset": "emboss" },
            { "op": "convolve", "target": t(), "preset": "edge" },
            { "op": "despeckle", "target": t() }
        ]),
    )
    .unwrap();
}

#[test]
fn indexed_effects_stay_on_palette() {
    let mut s = session_with(json!({ "width": 4, "height": 4, "color_mode": "indexed", "palette": "pico-8" }));
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": t(), "from": [0, 0], "to": [3, 3], "color": { "index": 9 }, "filled": true },
            { "op": "hsv", "target": t(), "hue": 37.0 },
            { "op": "rotate", "target": t(), "degrees": 30, "algorithm": "nearest" }
        ]),
    )
    .unwrap();
    let pal = &s.document().palette;
    for (p, c) in pixels_of(&s, "Layer 1", 0) {
        assert!(pal.colors().contains(&c), "{p:?} {c:?}");
    }
}

#[test]
fn large_transforms_stay_bounded() {
    let mut s = session(1024, 1024);
    apply(&mut s, json!([{ "op": "rect", "target": t(), "from": [0, 0], "to": [1023, 1023], "color": "#ff0000" }])).unwrap();
    let started = Instant::now();
    apply(&mut s, json!([{ "op": "rotate", "target": t(), "degrees": 45, "algorithm": "rotsprite" }])).unwrap();
    apply(
        &mut s,
        json!([{ "op": "select", "shape": { "rect": { "x": 100, "y": 100, "w": 256, "h": 256 } } },
               { "op": "rotate", "target": t(), "degrees": 30 },
               { "op": "scale", "target": t(), "sx": 5, "sy": 5 }]),
    )
    .unwrap();
    assert!(started.elapsed().as_secs() < 60);
    let sel = s.summary().selection.unwrap();
    assert!(sel.width > 700, "the scaled selection is clipped to the canvas: {sel:?}");
    let err = apply(&mut s, json!([{ "op": "scale", "target": t(), "sx": 3.0, "sy": 1.0 }])).unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded, "a scaled selection cannot pass 2048 pixels");
}

#[test]
fn new_ops_round_trip_through_json_and_schema() {
    let value = json!([
        { "op": "select", "shape": { "color": { "target": { "layer": 1 }, "at": [0, 0], "tolerance": 2, "contiguous": false } }, "mode": "add" },
        { "op": "deselect" },
        { "op": "invert_selection" },
        { "op": "rotate", "target": { "layer": 1 }, "degrees": 22.5, "algorithm": "nearest" },
        { "op": "outline", "target": { "layer": 1 }, "color": "#000", "matrix": "square", "place": "inside", "frames": "all" },
        { "op": "set_color_mode", "mode": "indexed", "dither": "floyd_steinberg" },
        { "op": "resize_canvas", "width": 4, "height": 4, "anchor": "top_right" }
    ]);
    let parsed: Vec<Op> = serde_json::from_value(value).unwrap();
    let names: Vec<&str> = parsed.iter().map(Op::name).collect();
    assert_eq!(names, ["select", "deselect", "invert_selection", "rotate", "outline", "set_color_mode", "resize_canvas"]);
    let again: Vec<Op> = serde_json::from_value(serde_json::to_value(&parsed).unwrap()).unwrap();
    assert_eq!(parsed, again);
    for typo in [
        json!({ "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 1, "h": 1, "z": 1 } } }),
        json!({ "op": "move", "target": { "layer": 1 }, "dx": 1, "dy": 1, "dz": 0 }),
        json!({ "op": "deselect", "all": true }),
    ] {
        assert!(serde_json::from_value::<Op>(typo.clone()).is_err(), "{typo}");
    }
    let schema = serde_json::to_value(schemars::schema_for!(Op)).unwrap().to_string();
    for name in ["grow_selection", "rotsprite", "floyd_steinberg", "bottom_left", "quantize_palette", "add_slice"] {
        assert!(schema.contains(name), "schema mentions {name}");
    }
    // A selection mask that does not match the sprite is rejected on load.
    let mut s = session(4, 4);
    apply(&mut s, json!([{ "op": "select", "shape": "all" }])).unwrap();
    let mut doc = s.document().clone();
    doc.set_selection(Some(SelectionMask::new(2, 2))).unwrap();
    assert!(doc.selection().is_none(), "an empty mask means no selection");
    let mut m = SelectionMask::new(2, 2);
    m.select_all();
    assert!(doc.set_selection(Some(m)).is_err());
}

#[test]
fn offset_cels_use_canvas_coordinates() {
    let mut s = session(8, 2);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": t(), "from": [0, 0], "to": [7, 0], "color": "#ff0000" },
            { "op": "set_cel", "target": t(), "x": 2, "y": 0 },
            { "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 4, "h": 1 } } },
            { "op": "invert", "target": t() }
        ]),
    )
    .unwrap();
    // Canvas x 2 and 3 show buffer x 0 and 1; canvas x 0 and 1 show nothing.
    let id = layer_id(&s, "Layer 1");
    let buf = s.document().cel_image_buffer(id, 0).unwrap().unwrap();
    let cyan = Rgba::new(0, 255, 255, 255);
    assert_eq!((buf.get_pixel(0, 0), buf.get_pixel(1, 0), buf.get_pixel(2, 0)), (cyan, cyan, RED));
    apply(&mut s, json!([{ "op": "select", "shape": { "color": { "target": t(), "at": [2, 0] } } }])).unwrap();
    assert_eq!(selected(&s), rect_set(2, 0, 3, 0));
    apply(&mut s, json!([{ "op": "move", "target": t(), "dx": 0, "dy": 1 }])).unwrap();
    let buf = s.document().cel_image_buffer(id, 0).unwrap().unwrap();
    assert_eq!((buf.get_pixel(0, 0), buf.get_pixel(0, 1), buf.get_pixel(1, 1)), (Rgba::TRANSPARENT, cyan, cyan));
}

/// What a layer shows at canvas pixel (x, y) on frame 0, cel offset included.
fn canvas_px(s: &Session, layer: &str, x: i32, y: i32) -> Rgba {
    let id = layer_id(s, layer);
    let cel = s.document().cel(id, 0).unwrap();
    match s.document().cel_image_buffer(id, 0).unwrap() {
        Some(buf) => buf.get_pixel(x - cel.x, y - cel.y),
        None => Rgba::TRANSPARENT,
    }
}

fn canvas_row(s: &Session, layer: &str, width: i32) -> Vec<bool> {
    (0..width).map(|x| canvas_px(s, layer, x, 0).a != 0).collect()
}

/// An 8x1 sprite whose "Layer 1" shows red at canvas x 2..=7 through a cel offset of 2.
fn offset_strip() -> Session {
    let mut s = session(8, 1);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": t(), "from": [0, 0], "to": [5, 0], "color": "#ff0000" },
            { "op": "set_cel", "target": t(), "x": 2, "y": 0 }
        ]),
    )
    .unwrap();
    assert_eq!(canvas_row(&s, "Layer 1", 8), [false, false, true, true, true, true, true, true]);
    s
}

#[test]
fn offset_cel_moved_toward_origin_keeps_every_pixel() {
    let mut s = offset_strip();
    apply(&mut s, json!([{ "op": "move", "target": t(), "dx": -2, "dy": 0 }])).unwrap();
    assert_eq!(canvas_row(&s, "Layer 1", 8), [true, true, true, true, true, true, false, false]);
    assert_eq!(canvas_px(&s, "Layer 1", 0, 0), RED);

    // With a selection: the selected part moves past the buffer's left edge.
    let mut s = offset_strip();
    apply(
        &mut s,
        json!([{ "op": "select", "shape": { "rect": { "x": 2, "y": 0, "w": 2, "h": 1 } } },
               { "op": "move", "target": t(), "dx": -2, "dy": 0 }]),
    )
    .unwrap();
    assert_eq!(canvas_row(&s, "Layer 1", 8), [true, true, false, false, true, true, true, true]);
    assert_eq!(selected(&s), rect_set(0, 0, 1, 0));
}

#[test]
fn offset_cel_rotated_and_scaled_past_buffer_edge() {
    let mut s = offset_strip();
    apply(
        &mut s,
        json!([{ "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 4, "h": 1 } } },
               { "op": "rotate", "target": t(), "degrees": 180 }]),
    )
    .unwrap();
    assert_eq!(canvas_row(&s, "Layer 1", 8), [true, true, false, false, true, true, true, true]);

    let mut s = offset_strip();
    apply(
        &mut s,
        json!([{ "op": "pixels", "target": t(), "points": [[7, 0]], "color": "#0000ff" },
               { "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 3, "h": 1 } } },
               { "op": "scale", "target": t(), "sx": 2, "sy": 1 }]),
    )
    .unwrap();
    // Canvas x 0..=2 held [T, T, R]; doubled to x 0..=5 it is [T, T, T, T, R, R] over the rest.
    assert_eq!(canvas_row(&s, "Layer 1", 8), [false, false, false, true, true, true, true, true]);
    assert_eq!(canvas_px(&s, "Layer 1", 7, 0), BLUE);
}

#[test]
fn copy_to_into_offset_cel() {
    let mut s = session(8, 1);
    apply(
        &mut s,
        json!([
            { "op": "add_layer", "name": "dst" },
            { "op": "pixels", "target": { "layer": "dst" }, "points": [[0, 0]], "color": "#0000ff" },
            { "op": "set_cel", "target": { "layer": "dst" }, "x": 3, "y": 0 },
            { "op": "pixels", "target": t(), "points": [[0, 0]], "color": "#ff0000" },
            { "op": "copy_to", "target": t(), "to": { "layer": "dst" } }
        ]),
    )
    .unwrap();
    assert_eq!(canvas_px(&s, "dst", 0, 0), RED);
    assert_eq!(canvas_px(&s, "dst", 3, 0), BLUE, "the cel's own pixel stays where it showed");
    assert_eq!(canvas_row(&s, "dst", 8), [true, false, false, true, false, false, false, false]);
}

#[test]
fn chained_quarter_turns_do_not_drift() {
    let start = || {
        let mut s = session(10, 10);
        apply(
            &mut s,
            json!([
                { "op": "pixels", "target": t(), "points": [[3, 3]], "color": "#ff0000" },
                { "op": "pixels", "target": t(), "points": [[5, 4]], "color": "#00ff00" },
                { "op": "select", "shape": { "rect": { "x": 3, "y": 3, "w": 3, "h": 2 } } }
            ]),
        )
        .unwrap();
        s
    };
    let rot = |s: &mut Session, d: i32| apply(s, json!([{ "op": "rotate", "target": t(), "degrees": d }])).unwrap();
    let state = |s: &Session| (pixels_of(s, "Layer 1", 0), selected(s));
    let initial = state(&start());

    let mut s = start();
    for _ in 0..4 {
        rot(&mut s, 90);
    }
    assert_eq!(state(&s), initial, "four quarter turns return exactly");

    let mut s = start();
    rot(&mut s, 90);
    rot(&mut s, -90);
    assert_eq!(state(&s), initial, "90 then -90 returns exactly");

    let mut twice = start();
    rot(&mut twice, 90);
    rot(&mut twice, 90);
    let mut half = start();
    rot(&mut half, 180);
    assert_eq!(state(&twice), state(&half), "90 + 90 equals 180");
}

#[test]
fn effect_on_empty_cel_missed_by_selection_allocates_nothing() {
    let mut s = session(8, 1);
    apply(
        &mut s,
        json!([
            { "op": "add_layer", "name": "e" },
            { "op": "set_cel", "target": { "layer": "e" }, "x": 8, "y": 0 },
            { "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 8, "h": 1 } } },
            { "op": "replace_color", "target": { "layer": "e" }, "from": "transparent", "to": "#ff0000" }
        ]),
    )
    .unwrap();
    let id = layer_id(&s, "e");
    assert!(s.document().cel_image_buffer(id, 0).unwrap().is_none());
    assert_eq!(s.summary().cel_bytes, 0);
}

/// Canvas row of the whole composite of `frame`, as opaque flags.
fn composite_row(s: &Session, frame: usize) -> Vec<bool> {
    let c = s.document().composite_frame(frame, false);
    (0..c.width() as i32).map(|x| c.get_pixel(x, 0).a != 0).collect()
}

/// A 10x1 sprite with three frames linked to one image (red at buffer x 0..=2), at cel x offsets
/// `offsets`.
fn linked_strip(offsets: [i32; 3]) -> Session {
    let mut s = session(10, 1);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": t(), "from": [0, 0], "to": [2, 0], "color": "#ff0000" },
            { "op": "add_frame" },
            { "op": "add_frame" },
            { "op": "link_cels", "layer": "Layer 1", "frames": "all" }
        ]),
    )
    .unwrap();
    for (f, x) in offsets.iter().enumerate() {
        apply(&mut s, json!([{ "op": "set_cel", "target": { "layer": "Layer 1", "frame": f }, "x": x, "y": 0 }])).unwrap();
    }
    s
}

fn row(on: &[i32]) -> Vec<bool> {
    (0..10).map(|x| on.contains(&x)).collect()
}

#[test]
fn rebase_of_linked_cels_with_different_offsets_splits_only_the_edited_frame() {
    for edited in [0, 1] {
        let mut s = linked_strip([2, 4, 6]);
        let before: Vec<_> = (0..3).map(|f| composite_row(&s, f)).collect();
        apply(&mut s, json!([{ "op": "move", "target": { "layer": "Layer 1", "frame": edited }, "dx": -5, "dy": 0 }])).unwrap();
        for (f, was) in before.iter().enumerate() {
            if f == edited {
                // Red at canvas 2+2e..=4+2e, moved left by 5.
                let start = 2 + 2 * f as i32 - 5;
                let on: Vec<i32> = (start..start + 3).filter(|x| *x >= 0).collect();
                assert_eq!(composite_row(&s, f), row(&on), "edited frame {f}");
            } else {
                assert_eq!(&composite_row(&s, f), was, "frame {f} untouched when editing {edited}");
            }
        }
        // The untouched frames still share one image.
        let id = layer_id(&s, "Layer 1");
        let others: Vec<usize> = (0..3).filter(|f| *f != edited).collect();
        let a = s.document().resolve_cel_source_frame(id, others[0]).unwrap();
        let b = s.document().resolve_cel_source_frame(id, others[1]).unwrap();
        assert_eq!(a, b);
        assert_ne!(s.document().resolve_cel_source_frame(id, edited).unwrap(), a);
    }
}

#[test]
fn rebase_of_linked_cels_with_one_offset_reaches_every_link() {
    let mut s = linked_strip([2, 2, 2]);
    apply(&mut s, json!([{ "op": "move", "target": { "layer": "Layer 1", "frame": 1 }, "dx": -3, "dy": 0 }])).unwrap();
    for f in 0..3 {
        assert_eq!(composite_row(&s, f), row(&[0, 1]), "frame {f}: canvas 2..=4 moved left by 3");
    }
    let id = layer_id(&s, "Layer 1");
    for f in 0..3 {
        assert_eq!(s.document().resolve_cel_source_frame(id, f).unwrap(), 0, "frame {f} still linked");
    }
}

#[test]
fn rebase_split_respects_the_cel_budget() {
    // Frames 0..=7 each count one 4 MB cel (32 MB, the cap); frame 8 is linked to frame 7.
    for (edited, offset_frame) in [(8usize, 8usize), (7, 7)] {
        let mut s = session(1024, 1024);
        let mut ops = vec![json!({ "op": "pixels", "target": t(), "points": [[600, 0]], "color": "#ff0000" })];
        ops.extend((0..7).map(|_| json!({ "op": "add_frame", "copy": true })));
        ops.push(json!({ "op": "add_frame" }));
        ops.push(json!({ "op": "link_cels", "layer": "Layer 1", "frames": [7, 8] }));
        ops.push(json!({ "op": "set_cel", "target": { "layer": "Layer 1", "frame": offset_frame }, "x": 2, "y": 0 }));
        apply(&mut s, Value::Array(ops)).unwrap();
        let bytes = s.summary().cel_bytes;
        assert_eq!(bytes, 32 * 1024 * 1024);
        let saved = s.document().clone();
        let err = apply(&mut s, json!([{ "op": "move", "target": { "layer": "Layer 1", "frame": edited }, "dx": -4, "dy": 0 }]))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::LimitExceeded, "editing frame {edited}: {err:?}");
        assert!(*s.document() == saved, "the document is unchanged");
    }
}
