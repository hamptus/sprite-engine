//! Tests for the features that help a calling model draw well: edit reports, the palette lock,
//! text, multi-frame drawing, paste, rulers, lint, and error wording.

use serde_json::{json, Value};
use sprite_core::{codecs::png_atlas::decode_png_canvas, color::Rgba, document::LayerId};
use sprite_engine::{
    error::ErrorCode,
    ops::Op,
    read::ReadRequest,
    render::PreviewOptions,
    schema::parse_ops,
    session::{ApplyResult, CreateSpec, PasteSpec, Session},
    EngineError,
};

const PALETTE: [&str; 4] = ["#000000", "#ff0000", "#00ff00", "#ffffff"];

fn session(spec: Value) -> Session {
    let spec: CreateSpec = serde_json::from_value(spec).unwrap();
    Session::create(&spec).unwrap()
}

fn with_palette(width: u32, height: u32) -> Session {
    session(json!({ "width": width, "height": height, "palette": PALETTE }))
}

fn apply(s: &mut Session, ops: Value) -> Result<ApplyResult, EngineError> {
    let ops: Vec<Op> = serde_json::from_value(ops).expect("ops parse");
    s.apply(&ops, None).map(|(r, _)| r)
}

fn target() -> Value {
    json!({ "layer": "Layer 1", "frame": 0 })
}

fn layer_id(s: &Session, name: &str) -> LayerId {
    s.document().layers().iter().find(|l| l.name == name).unwrap().id
}

fn px(s: &Session, layer: &str, frame: usize, x: i32, y: i32) -> Rgba {
    match s.document().cel_image_buffer(layer_id(s, layer), frame).unwrap() {
        Some(buf) => {
            let cel = s.document().cel(layer_id(s, layer), frame).unwrap();
            buf.get_pixel(x - cel.x, y - cel.y)
        }
        None => Rgba::TRANSPARENT,
    }
}

fn dump(name: &str, png: &[u8]) {
    if let Ok(dir) = std::env::var("SPRITE_DUMP") {
        std::fs::write(format!("{dir}/{name}.png"), png).unwrap();
    }
}

#[test]
fn summary_lists_the_palette() {
    let s = with_palette(8, 8);
    let summary = s.summary();
    assert_eq!(summary.palette, PALETTE);
    assert!(!summary.palette_lock);
}

#[test]
fn report_gives_changed_cels_bounds_and_colors() {
    let mut s = with_palette(16, 16);
    let r = apply(&mut s, json!([{ "op": "rect", "target": target(), "from": [2, 3], "to": [5, 7], "color": "#ff0000", "filled": true }])).unwrap();
    assert_eq!(r.report.changes.len(), 1);
    let c = &r.report.changes[0];
    assert_eq!((c.layer_name.as_str(), c.frame, c.pixels_changed), ("Layer 1", 0, 20));
    assert_eq!(c.bounds, Some([2, 3, 4, 5]));
    assert_eq!(r.report.colors, 1);
    assert!(r.report.off_palette.is_empty());
    assert!(r.report.notes.is_empty(), "{:?}", r.report.notes);
    assert!(!r.palette_changed);
}

#[test]
fn report_flags_off_palette_colors_and_strays() {
    let mut s = with_palette(16, 16);
    let r = apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[1, 1], [8, 8]], "color": "#123456" }])).unwrap();
    assert_eq!(r.report.off_palette, vec!["#123456"]);
    assert_eq!(r.report.off_palette_count, 1);
    assert!(r.report.notes.iter().any(|n| n.contains("not in the palette")));
    assert!(r.report.notes.iter().any(|n| n.contains("2 pixels drawn in this batch touch nothing else")), "{:?}", r.report.notes);
}

#[test]
fn report_notes_overwrites_and_active_selection() {
    let mut s = with_palette(8, 8);
    apply(&mut s, json!([{ "op": "rect", "target": target(), "from": [0, 0], "to": [7, 7], "color": "#ff0000", "filled": true }])).unwrap();
    let r = apply(
        &mut s,
        json!([
            { "op": "rect", "target": target(), "from": [0, 0], "to": [7, 5], "color": "#00ff00", "filled": true },
            { "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 2, "h": 2 } } }
        ]),
    )
    .unwrap();
    assert!(r.report.notes.iter().any(|n| n.contains("48 of its 64 existing pixels were drawn over")), "{:?}", r.report.notes);
    assert!(r.report.notes.iter().any(|n| n.contains("selection is active")), "{:?}", r.report.notes);
}

#[test]
fn palette_change_is_reported() {
    let mut s = with_palette(8, 8);
    let r = apply(&mut s, json!([{ "op": "set_palette_color", "index": 1, "color": "#0000ff" }])).unwrap();
    assert!(r.palette_changed);
    assert_eq!(r.summary.palette[1], "#0000ff");
}

#[test]
fn palette_lock_snaps_new_pixels_only() {
    let mut s = with_palette(8, 8);
    apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#123456" }])).unwrap();
    let r = apply(
        &mut s,
        json!([
            { "op": "set_palette_lock", "locked": true },
            { "op": "pixels", "target": target(), "points": [[1, 0]], "color": "#f01010" },
            { "op": "pixels", "target": target(), "points": [[2, 0]], "color": "#00ff00" }
        ]),
    )
    .unwrap();
    assert!(r.summary.palette_lock);
    assert_eq!(r.report.snapped_pixels, 1);
    assert_eq!(px(&s, "Layer 1", 0, 1, 0), Rgba::new(255, 0, 0, 255));
    assert_eq!(px(&s, "Layer 1", 0, 2, 0), Rgba::new(0, 255, 0, 255));
    // The pixel drawn before the lock keeps its color.
    assert_eq!(px(&s, "Layer 1", 0, 0, 0), Rgba::new(0x12, 0x34, 0x56, 255));
}

#[test]
fn palette_lock_from_create_spec_covers_gradients() {
    let mut s = session(json!({ "width": 16, "height": 4, "palette": PALETTE, "palette_lock": true }));
    let r = apply(
        &mut s,
        json!([{ "op": "gradient", "target": target(), "from": [0, 0], "to": [15, 0], "colors": ["#000000", "#ffffff"] }]),
    )
    .unwrap();
    assert!(r.report.off_palette.is_empty(), "{:?}", r.report.off_palette);
    assert!(r.report.snapped_pixels > 0);
}

#[test]
fn snap_to_palette_recolors_the_whole_sprite() {
    let mut s = with_palette(8, 8);
    apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[0, 0], [1, 0]], "color": "#e01010" }])).unwrap();
    let r = apply(&mut s, json!([{ "op": "snap_to_palette" }])).unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 0, 0), Rgba::new(255, 0, 0, 255));
    assert!(r.report.off_palette.is_empty());
}

#[test]
fn gradient_refuses_to_replace_existing_art() {
    let mut s = with_palette(8, 8);
    apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[0, 0], [1, 0]], "color": "#ff0000" }])).unwrap();
    let gradient = |extra: Value| {
        let mut op = json!({ "op": "gradient", "target": target(), "from": [0, 0], "to": [7, 0], "colors": ["#000000", "#ffffff"] });
        op.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json!([op])
    };
    let err = apply(&mut s, gradient(json!({}))).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
    assert!(err.message.contains("overwrite: true"), "{}", err.message);
    apply(&mut s, gradient(json!({ "overwrite": true }))).unwrap();
}

#[test]
fn pixels_grid_replace_erases_blank_cells() {
    let mut s = with_palette(4, 4);
    apply(&mut s, json!([{ "op": "rect", "target": target(), "from": [0, 0], "to": [3, 3], "color": "#ff0000", "filled": true }])).unwrap();
    let grid = |mode: &str| {
        json!([{ "op": "pixels_grid", "target": target(), "x": 0, "y": 0, "rows": ["G.", ".G"], "legend": { "G": "#00ff00" }, "mode": mode }])
    };
    apply(&mut s, grid("overlay")).unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 1, 0), Rgba::new(255, 0, 0, 255));
    apply(&mut s, grid("replace")).unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 1, 0), Rgba::TRANSPARENT);
    assert_eq!(px(&s, "Layer 1", 0, 0, 0), Rgba::new(0, 255, 0, 255));
    // Outside the grid nothing changes.
    assert_eq!(px(&s, "Layer 1", 0, 2, 2), Rgba::new(255, 0, 0, 255));
}

#[test]
fn text_draws_glyphs_in_both_fonts() {
    let mut s = with_palette(200, 40);
    let r = apply(
        &mut s,
        json!([
            { "op": "text", "target": target(), "x": 1, "y": 1, "text": "The quick brown fox, 0123456789!", "color": "#ffffff" },
            { "op": "text", "target": target(), "x": 1, "y": 12, "text": "JUMPS OVER @ LAZY DOG? #$%&*()[]", "color": "#ffffff" },
            { "op": "text", "target": target(), "x": 1, "y": 23, "text": "SCORE 0123456789 HP:42", "color": "#00ff00", "font": "3x5" },
            { "op": "text", "target": target(), "x": 1, "y": 30, "text": "abcdefghijklmnopqrstuvwxyz", "color": "#ff0000" }
        ]),
    )
    .unwrap();
    assert!(r.report.changes[0].pixels_changed > 300);
    // "T" in 5x7 at (1, 1): a full top bar and a center stem.
    for x in 1..=5 {
        assert_eq!(px(&s, "Layer 1", 0, x, 1), Rgba::WHITE, "top bar x={x}");
    }
    assert_eq!(px(&s, "Layer 1", 0, 3, 7), Rgba::WHITE);
    assert_eq!(px(&s, "Layer 1", 0, 1, 7), Rgba::TRANSPARENT);
    let img = s.render(&serde_json::from_value::<PreviewOptions>(json!({ "scale": 4, "rulers": false, "grid": false, "background": "#202020" })).unwrap()).unwrap();
    dump("text", &img.png);

    let err = apply(&mut s, json!([{ "op": "text", "target": target(), "x": 0, "y": 0, "text": "caf\u{e9}", "color": "#ffffff" }])).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn target_frames_repeats_drawing_on_each_frame() {
    let mut s = with_palette(8, 8);
    apply(&mut s, json!([{ "op": "add_frame" }, { "op": "add_frame" }])).unwrap();
    let r = apply(
        &mut s,
        json!([{ "op": "rect", "target": { "layer": "Layer 1", "frames": "all" }, "from": [1, 1], "to": [2, 2], "color": "#ff0000", "filled": true }]),
    )
    .unwrap();
    assert_eq!(r.report.changes.len(), 3);
    for frame in 0..3 {
        assert_eq!(px(&s, "Layer 1", frame, 1, 1), Rgba::new(255, 0, 0, 255));
    }
}

#[test]
fn paste_adds_a_layer_from_another_sprite() {
    let mut source = with_palette(4, 4);
    apply(&mut source, json!([{ "op": "rect", "target": target(), "from": [0, 0], "to": [3, 3], "color": "#00ff00", "filled": true }])).unwrap();
    let mut s = with_palette(8, 8);
    let spec = PasteSpec { name: Some("hat".into()), frame: 0, x: 6, y: 2 };
    let (r, record) = s.paste(source.document(), &spec).unwrap();
    assert_eq!(r.created.len(), 1);
    assert_eq!(px(&s, "hat", 0, 6, 2), Rgba::new(0, 255, 0, 255));
    assert_eq!(px(&s, "hat", 0, 7, 5), Rgba::new(0, 255, 0, 255));
    // Clipped at the canvas edge: 2 columns of 4 rows.
    assert_eq!(r.report.changes[0].pixels_changed, 8);
    s.revert(&record).unwrap();
    assert_eq!(s.document().layers().len(), 1);
}

#[test]
fn rulers_add_a_margin_and_default_on_at_scale_4() {
    let mut s = with_palette(16, 16);
    apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#ff0000" }, { "op": "rect", "target": target(), "from": [4, 4], "to": [11, 11], "color": "#00ff00", "filled": true }])).unwrap();
    let render = |opts: Value| s.render(&serde_json::from_value::<PreviewOptions>(opts).unwrap()).unwrap();
    let img = render(json!({ "scale": 8 }));
    assert!(img.rulers);
    // 16 px at scale 8 plus a 2-digit left ruler (11 px) and a 9 px top ruler.
    assert_eq!((img.width, img.height), (128 + 11, 128 + 9));
    let decoded = decode_png_canvas(&img.png).unwrap();
    assert_eq!(decoded.get_pixel(11 + 4, 9 + 4), Rgba::new(255, 0, 0, 255));
    dump("rulers", &img.png);

    let plain = render(json!({ "scale": 8, "rulers": false }));
    assert_eq!((plain.width, plain.height), (128, 128));
    // Rulers are on at every scale in the inspect style, with labels spaced to fit.
    assert!(render(json!({ "scale": 2 })).rulers);
    assert!(render(json!({ "scale": 1 })).rulers);

    // A clean preview has no overlays and is sized to about 256 px.
    let clean = render(json!({ "style": "clean" }));
    assert_eq!((clean.scale, clean.width, clean.rulers), (16, 256, false));
    let decoded = decode_png_canvas(&clean.png).unwrap();
    assert_eq!(decoded.get_pixel(255, 255), Rgba::new(0x80, 0x80, 0x80, 255));
    assert_eq!(decoded.get_pixel(64, 64), Rgba::new(0, 255, 0, 255));
    dump("clean", &clean.png);

    let auto = render(json!({ "frames": 0 }));
    assert!(auto.width <= 512 && auto.height <= 512, "{}x{}", auto.width, auto.height);
}

#[test]
fn lint_reports_palette_strays_and_alpha() {
    let mut s = with_palette(16, 16);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": target(), "from": [2, 2], "to": [7, 7], "color": "#ff0000", "filled": true },
            { "op": "pixels", "target": target(), "points": [[12, 12]], "color": "#fe0101" },
            { "op": "pixels", "target": target(), "points": [[14, 2]], "color": "#00ff0080" }
        ]),
    )
    .unwrap();
    let result = s.read(&serde_json::from_value::<ReadRequest>(json!({ "include": ["lint"] })).unwrap()).unwrap();
    let lint = result.lint.expect("lint included");
    assert_eq!(lint.frames_checked, 1);
    assert_eq!(lint.off_palette, vec!["#fe0101"]);
    assert_eq!(lint.near_duplicate_colors, vec![["#fe0101".to_string(), "#ff0000".to_string()]]);
    assert_eq!(lint.isolated_pixel_count, 2);
    assert_eq!(lint.partial_alpha_pixels, 1);
    assert_eq!(lint.notes.len(), 4, "{:?}", lint.notes);
}

#[test]
fn op_errors_state_the_expected_json() {
    let err = parse_ops(r##"[{ "op": "line", "target": { "layer": "Layer 1", "frame": 0 }, "from": [0, 0], "to": [3, 3], "color": "#ff0000", "brush": 3, "ink": "shade" }]"##).unwrap_err();
    assert_eq!(err.op_index, Some(0));
    assert!(!err.message.contains("struct"), "{}", err.message);
    assert!(err.message.contains("brush must be {"), "{}", err.message);
    assert!(err.message.contains("\"size\""), "{}", err.message);
    assert!(err.message.contains("got 3"), "{}", err.message);
    assert!(err.message.contains("ink must be"), "{}", err.message);
    assert!(err.message.contains("got \"shade\""), "{}", err.message);
}

#[test]
fn scale_sprite_dominant_keeps_palette_colors() {
    let mut s = with_palette(8, 8);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": target(), "from": [0, 0], "to": [7, 7], "color": "#ff0000", "filled": true },
            { "op": "pixels", "target": target(), "points": [[0, 0], [2, 2], [4, 4]], "color": "#00ff00" },
            { "op": "scale_sprite", "width": 4, "height": 4, "method": "dominant" }
        ]),
    )
    .unwrap();
    for (x, y) in [(0, 0), (1, 1), (2, 2), (3, 3)] {
        assert_eq!(px(&s, "Layer 1", 0, x, y), Rgba::new(255, 0, 0, 255));
    }
}

// ---- Regressions found by review ----

fn two_linked_frames(s: &mut Session) {
    apply(
        s,
        json!([
            { "op": "pixels", "target": target(), "points": [[1, 1]], "color": "#ff0000" },
            { "op": "add_frame" }, { "op": "add_frame" },
            { "op": "link_cels", "layer": "Layer 1", "frames": "all" }
        ]),
    )
    .unwrap();
}

#[test]
fn target_frames_edits_linked_cels_once() {
    let mut s = with_palette(8, 8);
    two_linked_frames(&mut s);
    apply(&mut s, json!([{ "op": "move", "target": { "layer": "Layer 1", "frames": "all" }, "dx": 1, "dy": 0 }])).unwrap();
    for frame in 0..3 {
        assert_eq!(px(&s, "Layer 1", frame, 2, 1), Rgba::new(255, 0, 0, 255), "frame {frame}");
    }
    apply(&mut s, json!([{ "op": "flip", "target": { "layer": "Layer 1", "frames": "all" }, "axis": "horizontal" }])).unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 5, 1), Rgba::new(255, 0, 0, 255));
}

#[test]
fn target_frames_transforms_every_frame_under_a_selection() {
    let mut s = with_palette(8, 8);
    apply(
        &mut s,
        json!([
            { "op": "add_frame" },
            { "op": "rect", "target": { "layer": "Layer 1", "frames": "all" }, "from": [0, 0], "to": [1, 1], "color": "#ff0000", "filled": true },
            { "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": 2, "h": 2 } } },
            { "op": "move", "target": { "layer": "Layer 1", "frames": "all" }, "dx": 3, "dy": 0 }
        ]),
    )
    .unwrap();
    for frame in 0..2 {
        assert_eq!(px(&s, "Layer 1", frame, 0, 0), Rgba::TRANSPARENT, "frame {frame}");
        assert_eq!(px(&s, "Layer 1", frame, 3, 0), Rgba::new(255, 0, 0, 255), "frame {frame}");
    }
    // The selection moved once, with the pixels.
    assert_eq!(s.summary().selection.map(|sel| sel.x), Some(3));
}

#[test]
fn palette_lock_leaves_art_drawn_before_it() {
    let mut s = with_palette(8, 8);
    let old = Rgba::new(0x12, 0x34, 0x56, 255);
    apply(&mut s, json!([{ "op": "rect", "target": target(), "from": [0, 0], "to": [2, 1], "color": "#123456", "filled": true }])).unwrap();
    apply(&mut s, json!([{ "op": "set_palette_lock", "locked": true }])).unwrap();
    for op in [
        json!({ "op": "move", "target": target(), "dx": 1, "dy": 0 }),
        json!({ "op": "flip", "target": target(), "axis": "horizontal" }),
        json!({ "op": "resize_canvas", "width": 10, "height": 10 }),
    ] {
        let r = apply(&mut s, json!([op])).unwrap();
        assert_eq!(r.report.snapped_pixels, 0, "{op}");
    }
    let buf = s.document().cel_image_buffer(layer_id(&s, "Layer 1"), 0).unwrap().unwrap();
    assert_eq!(buf.raw_rgba().chunks_exact(4).filter(|p| p[3] != 0 && **p == old.to_array()).count(), 6);

    // A new off-palette color is still snapped, and the note says what it became.
    let r = apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[9, 9]], "color": "#f01010" }])).unwrap();
    assert_eq!(r.report.snapped_pixels, 1);
    assert!(r.report.notes.iter().any(|n| n.contains("#f01010 became #ff0000")), "{:?}", r.report.notes);
}

#[test]
fn report_covers_moved_cels_and_stays_short() {
    let mut s = with_palette(16, 16);
    apply(&mut s, json!([{ "op": "rect", "target": target(), "from": [0, 0], "to": [3, 3], "color": "#ff0000", "filled": true }])).unwrap();
    let r = apply(&mut s, json!([{ "op": "set_cel", "target": target(), "x": 2 }])).unwrap();
    assert_eq!(r.report.changes.len(), 1);
    assert_eq!(r.report.changes[0].bounds, Some([2, 0, 4, 4]));

    // Recoloring every frame is intended, so it is not reported as art drawn over.
    apply(&mut s, json!([{ "op": "add_frame", "copy": true }, { "op": "add_frame", "copy": true }])).unwrap();
    let r = apply(&mut s, json!([{ "op": "replace_color", "target": target(), "from": "#ff0000", "to": "#00ff00", "frames": "all" }])).unwrap();
    assert!(r.report.notes.is_empty(), "{:?}", r.report.notes);
    // Drawing over several frames makes one note, not one per frame.
    let r = apply(
        &mut s,
        json!([{ "op": "rect", "target": { "layer": "Layer 1", "frames": "all" }, "from": [0, 0], "to": [15, 15], "color": "#ffffff", "filled": true }]),
    )
    .unwrap();
    let notes: Vec<_> = r.report.notes.iter().filter(|n| n.contains("drawn over")).collect();
    assert_eq!(notes.len(), 1, "{:?}", r.report.notes);
    assert!(notes[0].contains("2 more cels"), "{}", notes[0]);
}

#[test]
fn stray_note_checks_the_rendered_frame_and_only_new_pixels() {
    let mut s = with_palette(16, 16);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": target(), "from": [4, 4], "to": [9, 9], "color": "#ff0000", "filled": true },
            { "op": "add_layer", "name": "face" }
        ]),
    )
    .unwrap();
    // Eyes on their own layer sit on the body, so they are not strays.
    let eyes = json!([{ "op": "pixels", "target": { "layer": "face" }, "points": [[5, 6], [8, 6]], "color": "#000000" }]);
    let r = apply(&mut s, eyes).unwrap();
    assert!(!r.report.notes.iter().any(|n| n.contains("touch")), "{:?}", r.report.notes);
    // A pixel out on its own is one, and it is reported once.
    let r = apply(&mut s, json!([{ "op": "pixels", "target": { "layer": "face" }, "points": [[14, 14]], "color": "#000000" }])).unwrap();
    assert!(r.report.notes.iter().any(|n| n.contains("1 pixel drawn in this batch touches nothing else") && n.contains("[14, 14]")), "{:?}", r.report.notes);
    let r = apply(&mut s, json!([{ "op": "pixels", "target": { "layer": "face" }, "points": [[6, 8], [7, 8]], "color": "#000000" }])).unwrap();
    assert!(!r.report.notes.iter().any(|n| n.contains("touch")), "{:?}", r.report.notes);
    // Text makes dots on purpose.
    let r = apply(&mut s, json!([{ "op": "text", "target": { "layer": "face" }, "x": 0, "y": 0, "text": "i!", "color": "#ffffff", "font": "3x5" }])).unwrap();
    assert!(!r.report.notes.iter().any(|n| n.contains("touch")), "{:?}", r.report.notes);
}

#[test]
fn drawing_off_canvas_is_reported() {
    let mut s = with_palette(16, 16);
    let r = apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[40, 40]], "color": "#ff0000" }])).unwrap();
    assert!(r.report.changes.is_empty());
    assert!(r.report.notes.iter().any(|n| n.contains("Nothing was drawn") && n.contains("16x16")), "{:?}", r.report.notes);
    // A batch that draws nothing by design says nothing.
    let r = apply(&mut s, json!([{ "op": "add_layer", "name": "x" }])).unwrap();
    assert!(r.report.notes.is_empty(), "{:?}", r.report.notes);
}

#[test]
fn lint_ignores_the_palette_outside_rgba() {
    let mut s = session(json!({ "width": 8, "height": 8, "color_mode": "grayscale" }));
    apply(&mut s, json!([{ "op": "rect", "target": target(), "from": [0, 0], "to": [3, 3], "color": "#808080", "filled": true }])).unwrap();
    let lint = s.read(&serde_json::from_value::<ReadRequest>(json!({ "include": ["lint"] })).unwrap()).unwrap().lint.unwrap();
    assert_eq!(lint.off_palette_count, 0);
    assert!(lint.notes.is_empty(), "{:?}", lint.notes);
}

#[test]
fn single_cel_fields_reject_frames_and_errors_suggest_names() {
    let err = parse_ops(r#"[{ "op": "copy_to", "target": { "layer": 0 }, "to": { "layer": 0, "frames": "all" } }]"#).unwrap_err();
    assert!(err.message.contains("frames"), "{}", err.message);
    let err = parse_ops(r#"[{ "op": "brightness_contrast", "target": { "layer": 0 }, "brightness": 0.5 }]"#).unwrap_err();
    assert!(err.message.contains("brightness must be integer -100..=100, got 0.5"), "{}", err.message);
    let err = parse_ops(r#"[{ "op": "pixel_grid" }]"#).unwrap_err();
    assert!(err.message.contains("there is no operation \"pixel_grid\". Did you mean \"pixels_grid\"?"), "{}", err.message);
    let err = sprite_engine::schema::parse_input::<CreateSpec>(r#"{ "width": 8, "height": 8, "color_mode": 5 }"#).unwrap_err();
    assert!(!err.message.contains("not valid JSON"), "{}", err.message);
}

#[test]
fn pixels_grid_replace_pads_short_rows_and_text_takes_crlf() {
    let mut s = with_palette(16, 16);
    apply(&mut s, json!([{ "op": "rect", "target": target(), "from": [0, 0], "to": [7, 7], "color": "#ff0000", "filled": true }])).unwrap();
    apply(
        &mut s,
        json!([{ "op": "pixels_grid", "target": target(), "x": 0, "y": 0, "rows": ["GGG", "G"], "legend": { "G": "#00ff00" }, "mode": "replace" }]),
    )
    .unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 2, 1), Rgba::TRANSPARENT);
    assert_eq!(px(&s, "Layer 1", 0, 3, 1), Rgba::new(255, 0, 0, 255));
    let r = apply(&mut s, json!([{ "op": "text", "target": target(), "x": 0, "y": 0, "text": "A\r\nA", "color": "#ffffff", "font": "3x5" }])).unwrap();
    // Two 5 px lines, 6 px apart.
    assert_eq!(r.report.changes[0].bounds.map(|b| b[3]), Some(11));
}

#[test]
fn dominant_downscale_keeps_a_one_pixel_outline() {
    let mut s = with_palette(12, 12);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": target(), "from": [1, 1], "to": [10, 10], "color": "#ffffff", "filled": true },
            { "op": "rect", "target": target(), "from": [1, 1], "to": [10, 10], "color": "#000000" },
            { "op": "scale_sprite", "width": 6, "height": 6, "method": "dominant" }
        ]),
    )
    .unwrap();
    // The outline's corner block is one outline pixel and three clear ones: it goes clear. Its
    // edge blocks are half outline, half fill: the darker outline wins.
    assert_eq!(px(&s, "Layer 1", 0, 1, 0), Rgba::new(0, 0, 0, 255));
    assert_eq!(px(&s, "Layer 1", 0, 0, 2), Rgba::new(0, 0, 0, 255));
    assert_eq!(px(&s, "Layer 1", 0, 2, 2), Rgba::WHITE);
}

fn lint_of(s: &Session) -> sprite_engine::lint::LintReport {
    s.read(&serde_json::from_value::<ReadRequest>(json!({ "include": ["lint"] })).unwrap()).unwrap().lint.unwrap()
}

#[test]
fn add_ramp_skips_colors_the_palette_has() {
    let mut s = with_palette(8, 8);
    // Black and white are palette entries 0 and 3; only the middle of the ramp is new.
    let r = apply(&mut s, json!([{ "op": "add_ramp", "from": "#000000", "to": "#ffffff", "steps": 3 }])).unwrap();
    assert_eq!(s.summary().palette, ["#000000", "#ff0000", "#00ff00", "#ffffff", "#808080"]);
    assert_eq!(serde_json::to_value(&r.created).unwrap(), json!([{ "kind": "palette_entries", "first": 4, "count": 1 }]));
    // A ramp that adds nothing creates nothing.
    let r = apply(&mut s, json!([{ "op": "add_ramp", "from": "#000000", "to": "#ffffff", "steps": 3 }])).unwrap();
    assert!(r.created.is_empty());
    assert_eq!(s.summary().palette_size, 5);
}

#[test]
fn read_colors_use_the_same_text_as_the_summary() {
    let mut s = with_palette(4, 4);
    apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#ff0000" }, { "op": "pixels", "target": target(), "points": [[1, 0]], "color": "#00ff0080" }])).unwrap();
    let req: ReadRequest = serde_json::from_value(json!({ "include": ["palette", "pixels"], "pixels": { "target": target() } })).unwrap();
    let read = s.read(&req).unwrap();
    assert_eq!(read.palette.unwrap(), PALETTE);
    let legend: Vec<String> = read.pixels.unwrap().legend.into_values().collect();
    assert_eq!(legend, ["#ff0000", "#00ff0080"]);
}

#[test]
fn drawing_reaches_the_whole_canvas_of_a_moved_cel() {
    let mut s = with_palette(8, 8);
    apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[1, 1]], "color": "#ff0000" }])).unwrap();
    apply(&mut s, json!([{ "op": "set_cel", "target": target(), "x": 3, "y": 2 }])).unwrap();
    // The cel now starts at (3, 2); (0, 0) used to be out of its reach.
    let r = apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#00ff00" }])).unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 0, 0), Rgba::new(0, 255, 0, 255));
    assert_eq!(px(&s, "Layer 1", 0, 4, 3), Rgba::new(255, 0, 0, 255), "the moved pixel stays where it was shown");
    assert_eq!(r.report.changes.len(), 1);
    assert_eq!(r.report.changes[0].pixels_changed, 1, "{:?}", r.report);
    assert!(r.report.notes.iter().all(|n| !n.contains("offset")), "{:?}", r.report.notes);

    // A cel with pixels pushed off the canvas keeps its offset, and the report says what was lost.
    apply(&mut s, json!([{ "op": "set_cel", "target": target(), "x": 6, "y": 0 }])).unwrap();
    let r = apply(&mut s, json!([{ "op": "pixels", "target": target(), "points": [[0, 7]], "color": "#00ff00" }])).unwrap();
    assert!(r.report.notes.iter().any(|n| n.contains("is offset by (6, 0)")), "{:?}", r.report.notes);
    let cel = s.document().cel(layer_id(&s, "Layer 1"), 0).unwrap();
    assert_eq!((cel.x, cel.y), (6, 0));
}

#[test]
fn text_past_the_canvas_is_noted() {
    let mut s = with_palette(16, 16);
    let r = apply(&mut s, json!([{ "op": "text", "target": target(), "x": 2, "y": 2, "text": "HELLO", "color": "#ffffff" }])).unwrap();
    assert!(r.report.notes.iter().any(|n| n.contains("The text at (2, 2) is 29x7 px and runs past the 16x16 canvas")), "{:?}", r.report.notes);
    let r = apply(&mut s, json!([{ "op": "text", "target": target(), "x": 0, "y": 9, "text": "HI", "color": "#ffffff" }])).unwrap();
    assert!(r.report.notes.iter().all(|n| !n.contains("runs past")), "{:?}", r.report.notes);
}

#[test]
fn lint_finds_edge_bumps_and_banding() {
    let mut s = with_palette(16, 16);
    // A block with one pixel sticking out of its top edge and one missing from its bottom edge.
    apply(&mut s, json!([
        { "op": "rect", "target": target(), "from": [2, 4], "to": [12, 9], "color": "#ffffff", "filled": true },
        { "op": "pixels", "target": target(), "points": [[6, 3]], "color": "#ffffff" },
        { "op": "erase", "target": target(), "points": [[8, 9]] }
    ])).unwrap();
    let lint = lint_of(&s);
    assert_eq!(lint.edge_bump_count, 2, "{:?}", lint.edge_bumps);
    let at: Vec<(i32, i32)> = lint.edge_bumps.iter().map(|p| (p.x, p.y)).collect();
    assert_eq!(at, [(6, 3), (8, 9)]);
    assert_eq!(lint.banding_count, 0);
    assert!(lint.notes.iter().any(|n| n.contains("bumps or notches")), "{:?}", lint.notes);

    // Three stripes of different colors with the same start and end.
    let mut s = with_palette(16, 16);
    apply(&mut s, json!([{ "op": "pixels_grid", "target": target(), "x": 2, "y": 2, "rows": ["wwwwww", "rrrrrr", "gggggg", "kkkkkkkk"], "legend": { "w": "#ffffff", "r": "#ff0000", "g": "#00ff00", "k": "#000000" } }])).unwrap();
    let lint = lint_of(&s);
    assert_eq!(lint.banding_count, 1, "{:?}", lint.banding);
    assert_eq!((lint.banding[0].x, lint.banding[0].y), (2, 2));

    // Staggered shading and a clean block raise neither.
    let mut s = with_palette(16, 16);
    apply(&mut s, json!([{ "op": "pixels_grid", "target": target(), "x": 2, "y": 2, "rows": [".wwww.", "wwrrrw", "wrrggg", "kkkkkk"], "legend": { "w": "#ffffff", "r": "#ff0000", "g": "#00ff00", "k": "#000000" } }])).unwrap();
    let lint = lint_of(&s);
    assert_eq!((lint.edge_bump_count, lint.banding_count, lint.pinhole_count), (0, 0, 0), "{:?} {:?}", lint.edge_bumps, lint.banding);
}

#[test]
fn lint_finds_interior_pinholes() {
    let mut s = with_palette(16, 16);
    apply(&mut s, json!([{
        "op": "pixels_grid",
        "target": target(),
        "x": 2,
        "y": 2,
        "rows": [
            "wwwww",
            "w.www",
            "www.w",
            "wwwww"
        ],
        "legend": { "w": "#ffffff" }
    }])).unwrap();
    let lint = lint_of(&s);
    assert_eq!(lint.pinhole_count, 2, "{:?}", lint.pinholes);
    let at: Vec<(i32, i32)> = lint.pinholes.iter().map(|p| (p.x, p.y)).collect();
    assert_eq!(at, [(3, 3), (5, 4)]);
    assert!(lint.notes.iter().any(|n| n.contains("pinhole")), "{:?}", lint.notes);
}

// ---- Regressions found by the second audit ----

fn drawn_bounds(s: &Session, layer: &str, frame: usize) -> Option<[i32; 4]> {
    let (w, h) = (s.document().width() as i32, s.document().height() as i32);
    let mut b: Option<[i32; 4]> = None;
    for y in 0..h {
        for x in 0..w {
            if px(s, layer, frame, x, y).a != 0 {
                b = Some(match b {
                    None => [x, y, x, y],
                    Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
                });
            }
        }
    }
    b
}

#[test]
fn indexed_sprites_hold_palette_colors_only() {
    let mut s = session(json!({ "width": 8, "height": 8, "color_mode": "indexed", "palette": PALETTE }));
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": target(), "from": [0, 0], "to": [1, 1], "color": "#fe0203", "filled": true },
            { "op": "rect", "target": target(), "from": [4, 4], "to": [5, 5], "color": "#ff000020", "filled": true }
        ]),
    )
    .unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 0, 0), Rgba::new(255, 0, 0, 255));
    assert_eq!(px(&s, "Layer 1", 0, 4, 4).a, 0);
}

#[test]
fn aseprite_files_keep_the_color_mode() {
    use sprite_core::codecs::aseprite::{decode_aseprite_with_warnings, encode_aseprite};
    for (mode, depth, color) in [("indexed", 8u16, "#ff0000"), ("grayscale", 16, "#808080"), ("rgba", 32, "#ff0000")] {
        let mut s = session(json!({ "width": 8, "height": 8, "color_mode": mode, "palette": PALETTE }));
        apply(&mut s, json!([{ "op": "rect", "target": target(), "from": [1, 1], "to": [3, 3], "color": color, "filled": true }])).unwrap();
        let before = px(&s, "Layer 1", 0, 2, 2);
        let bytes = encode_aseprite(s.document()).unwrap();
        assert_eq!(u16::from_le_bytes([bytes[12], bytes[13]]), depth, "{mode}");
        let (doc, _) = decode_aseprite_with_warnings("t", &bytes).unwrap();
        assert_eq!(doc.color_mode, s.document().color_mode, "{mode}");
        let id = doc.layers()[0].id;
        let cel = doc.cel(id, 0).unwrap();
        let buf = doc.cel_image_buffer(id, 0).unwrap().unwrap();
        assert_eq!(buf.get_pixel(2 - cel.x, 2 - cel.y), before, "{mode}");
    }
}

#[test]
fn a_locked_palette_change_recolors_the_art() {
    let mut s = with_palette(8, 8);
    apply(
        &mut s,
        json!([
            { "op": "set_palette_lock", "locked": true },
            { "op": "rect", "target": target(), "from": [0, 0], "to": [3, 3], "color": "#ff0000", "filled": true },
            { "op": "set_palette_color", "index": 1, "color": "#ee1111" }
        ]),
    )
    .unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 1, 1), Rgba::new(0xee, 0x11, 0x11, 255));
    assert_eq!(lint_of(&s).off_palette_count, 0);

    // Without the lock the art keeps its colors, and the result says so.
    let mut s = with_palette(8, 8);
    let r = apply(
        &mut s,
        json!([
            { "op": "rect", "target": target(), "from": [0, 0], "to": [3, 3], "color": "#ff0000", "filled": true },
            { "op": "set_palette_color", "index": 1, "color": "#ee1111" }
        ]),
    )
    .unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 1, 1), Rgba::new(255, 0, 0, 255));
    assert!(r.report.notes.iter().any(|n| n.contains("snap_to_palette")), "{:?}", r.report.notes);
}

#[test]
fn rotate_and_scale_turn_about_the_drawn_area() {
    let mut s = with_palette(32, 32);
    apply(&mut s, json!([{ "op": "rect", "target": target(), "from": [20, 4], "to": [26, 6], "color": "#ff0000", "filled": true }])).unwrap();
    apply(&mut s, json!([{ "op": "rotate", "target": target(), "degrees": 90 }])).unwrap();
    assert_eq!(drawn_bounds(&s, "Layer 1", 0), Some([22, 2, 24, 8]));

    let mut s = with_palette(32, 32);
    apply(&mut s, json!([{ "op": "rect", "target": target(), "from": [20, 4], "to": [23, 7], "color": "#ff0000", "filled": true }])).unwrap();
    apply(&mut s, json!([{ "op": "scale", "target": target(), "sx": 2.0, "sy": 2.0 }])).unwrap();
    assert_eq!(drawn_bounds(&s, "Layer 1", 0), Some([18, 2, 25, 9]));
}

#[test]
fn lint_sees_the_art_over_a_filled_background() {
    let mut s = with_palette(16, 16);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": target(), "from": [0, 0], "to": [15, 15], "color": "#ffffff", "filled": true },
            { "op": "add_layer", "name": "hero" },
            { "op": "rect", "target": { "layer": "hero", "frame": 0 }, "from": [4, 4], "to": [8, 8], "color": "#ff0000", "filled": true },
            { "op": "pixels", "target": { "layer": "hero", "frame": 0 }, "points": [[13, 13]], "color": "#123456" }
        ]),
    )
    .unwrap();
    let lint = lint_of(&s);
    assert_eq!(lint.isolated_pixel_count, 1, "{lint:?}");
    assert_eq!(lint.off_palette_count, 1, "{lint:?}");
}

#[test]
fn a_clean_strip_gives_each_frame_room() {
    let mut s = with_palette(16, 16);
    apply(&mut s, json!([{ "op": "add_frame" }, { "op": "add_frame" }, { "op": "add_frame" }])).unwrap();
    let opts: sprite_engine::render::PreviewOptions = serde_json::from_value(json!({ "frames": "all", "style": "clean" })).unwrap();
    let img = s.render(&opts).unwrap();
    // Four 16 px frames in a 2x2 grid at scale 16, with a number band over each.
    assert_eq!((img.width, img.height), (513, 555));
}

// ---- Shading and finishing ----

#[test]
fn shade_lights_the_top_left_and_darkens_the_far_side() {
    let mut s = with_palette(16, 16);
    apply(&mut s, json!([{ "op": "ellipse", "target": target(), "from": [2, 2], "to": [13, 13], "color": "#ff0000", "filled": true }, { "op": "shade", "target": target() }])).unwrap();
    let lum = |c: Rgba| c.to_oklab()[0];
    let base = lum(Rgba::new(255, 0, 0, 255));
    assert!(lum(px(&s, "Layer 1", 0, 5, 5)) > base, "lit side");
    assert!(lum(px(&s, "Layer 1", 0, 12, 10)) < base, "far side");
    assert_eq!(lint_of(&s).off_palette_count, 0, "new tones join the palette");
}

#[test]
fn finish_shades_and_outlines_every_frame() {
    let mut s = with_palette(16, 16);
    apply(
        &mut s,
        json!([
            { "op": "rect", "target": target(), "from": [4, 4], "to": [11, 11], "color": "#00ff00", "filled": true },
            { "op": "add_frame", "copy": true },
            { "op": "finish" }
        ]),
    )
    .unwrap();
    for frame in 0..2 {
        let outline = px(&s, "Layer 1", frame, 3, 8);
        assert_eq!(outline.a, 255, "frame {frame} outlined");
        assert!(outline.to_oklab()[0] < 0.35, "frame {frame} outline is dark");
        assert_ne!(px(&s, "Layer 1", frame, 4, 4), px(&s, "Layer 1", frame, 11, 11), "frame {frame} shaded");
    }
}

#[test]
fn finish_keeps_big_forms_smooth() {
    // 3 px texture clumps read as mottling on a big form, so a big disc gets smooth tone bands.
    let mut s = with_palette(96, 96);
    apply(&mut s, json!([{ "op": "ellipse", "target": target(), "from": [4, 4], "to": [91, 91], "color": "#c9a227", "filled": true }, { "op": "finish" }])).unwrap();
    let mut changes = 0;
    for y in 10..86 {
        for x in 10..85 {
            if px(&s, "Layer 1", 0, x, y).a != 0 && px(&s, "Layer 1", 0, x + 1, y).a != 0 && px(&s, "Layer 1", 0, x, y) != px(&s, "Layer 1", 0, x + 1, y) {
                changes += 1;
            }
        }
    }
    // Smooth bands cross each row only a few times.
    assert!(changes < 76 * 6, "{changes} tone changes across rows");
}

#[test]
fn finish_says_when_art_touches_the_canvas_edge() {
    let mut s = with_palette(16, 16);
    let r = apply(&mut s, json!([{ "op": "rect", "target": target(), "from": [0, 4], "to": [8, 15], "color": "#00ff00", "filled": true }, { "op": "finish" }])).unwrap();
    let note = r.report.notes.iter().find(|n| n.contains("touches the")).expect("edge note");
    assert!(note.contains("bottom, left"), "{note}");
    let mut s = with_palette(16, 16);
    let r = apply(&mut s, json!([{ "op": "rect", "target": target(), "from": [4, 4], "to": [11, 11], "color": "#00ff00", "filled": true }, { "op": "finish" }])).unwrap();
    assert!(!r.report.notes.iter().any(|n| n.contains("touches the")), "{:?}", r.report.notes);
}

#[test]
fn common_slips_in_ops_are_taken_as_meant() {
    let ops = sprite_engine::schema::parse_ops(
        r#"[{"op": "add_frame"}, {"op": "set_frame_duration", "frame": "\"all\"", "duration_ms": 120}, {"op": "rect", "target": {"layer": "Layer 1"}, "from": "[0, 0]", "to": [1, 1], "color": "\"transparent\""}]"#,
    )
    .unwrap();
    assert_eq!(ops.len(), 3);
    assert!(sprite_engine::schema::parse_ops(r#"[{"op": "set_frame_duration", "frames": "most", "duration_ms": 1}]"#).is_err());
}

#[test]
fn modes_that_need_a_palette_get_one_from_the_art_or_ask() {
    // Indexed mode takes the sprite's own colors when no palette was chosen.
    let mut s = session(json!({ "width": 4, "height": 4 }));
    let err = apply(&mut s, json!([{ "op": "set_color_mode", "mode": "indexed" }])).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
    let err = apply(&mut s, json!([{ "op": "set_palette_lock", "locked": true }])).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
    apply(&mut s, json!([
        { "op": "pixels", "target": target(), "points": [[0, 0]], "color": "#123456" },
        { "op": "pixels", "target": target(), "points": [[1, 0]], "color": "#fedcba" },
        { "op": "set_color_mode", "mode": "indexed" }
    ]))
    .unwrap();
    assert_eq!(px(&s, "Layer 1", 0, 0, 0).to_hex(false).to_lowercase(), "#123456");
    assert_eq!(px(&s, "Layer 1", 0, 1, 0).to_hex(false).to_lowercase(), "#fedcba");

    // Asking for those modes at creation still works without naming a palette.
    for spec in [json!({ "width": 4, "height": 4, "color_mode": "indexed" }), json!({ "width": 4, "height": 4, "palette_lock": true })] {
        assert!(session(spec).summary().palette_size > 2);
    }
}
