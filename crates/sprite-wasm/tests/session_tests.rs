use sprite_wasm::EngineSession;

#[test]
fn interactive_stroke_preview_commit_undo_and_fx_preview() {
    let mut session = EngineSession::new("Hero", 16, 16, "rgba").expect("valid session");

    let stroke_cfg = serde_json::json!({
        "tool": "line",
        "brushSize": 1,
        "brushShape": "Square",
        "pixelPerfect": true,
        "ink": "Simple",
        "primary": "#FF3366FF",
        "secondary": "#00000000",
        "useSecondary": false,
        "shadingRamp": []
    })
    .to_string();

    // Begin line at (2, 2), drag to (6, 2), then adjust live to (2, 6) before releasing!
    session.begin_pointer(2, 2, &stroke_cfg, false).unwrap();
    session.continue_pointer(6, 2, false).unwrap();
    // Mid-drag preview has pixel at (5, 2)
    let mid_rgba = session.render_viewport_rgba(false);
    assert_eq!(mid_rgba[(2 * 16 + 5) * 4 + 3], 255);

    // Move endpoint to (2, 6): old preview pixel at (5, 2) MUST be cleared cleanly!
    session.continue_pointer(2, 6, false).unwrap();
    let adjusted_rgba = session.render_viewport_rgba(false);
    assert_eq!(adjusted_rgba[(2 * 16 + 5) * 4 + 3], 0);
    assert_eq!(adjusted_rgba[(5 * 16 + 2) * 4 + 3], 255);

    session.end_pointer().unwrap();

    // Preview Outline FX non-destructively, then apply it
    let fx_json = serde_json::json!({
        "type": "outline",
        "color": "#112233FF",
        "matrix": "Cross4"
    })
    .to_string();
    let preview = session.preview_fx_rgba(&fx_json, "cel").unwrap();
    assert_eq!(preview[(2 * 16 + 1) * 4 + 3], 255);
    // Underlying doc hasn't been mutated yet
    assert_eq!(session.render_viewport_rgba(false)[(2 * 16 + 1) * 4 + 3], 0);

    session.apply_fx(&fx_json, "cel").unwrap();
    assert_eq!(session.render_viewport_rgba(false)[(2 * 16 + 1) * 4 + 3], 255);

    // Undo Outline FX, then Undo Line Stroke -> canvas empty!
    assert!(session.undo());
    assert_eq!(session.render_viewport_rgba(false)[(2 * 16 + 1) * 4 + 3], 0);
    assert_eq!(session.render_viewport_rgba(false)[(5 * 16 + 2) * 4 + 3], 255);
    assert!(session.undo());
    assert_eq!(session.render_viewport_rgba(false)[(5 * 16 + 2) * 4 + 3], 0);
    assert!(session.redo());
    assert_eq!(session.render_viewport_rgba(false)[(5 * 16 + 2) * 4 + 3], 255);
}

#[test]
fn selection_floating_rotsprite_and_aseprite_roundtrip() {
    let mut session = EngineSession::new("Sword", 16, 16, "rgba").expect("valid session");
    let pen_cfg = serde_json::json!({
        "tool": "pencil",
        "brushSize": 2,
        "brushShape": "Square",
        "pixelPerfect": false,
        "ink": "Simple",
        "primary": "#00EEAAFF",
        "secondary": "#00000000",
        "useSecondary": false,
        "shadingRamp": []
    })
    .to_string();
    session.begin_pointer(4, 4, &pen_cfg, false).unwrap();
    session.end_pointer().unwrap();

    // Select rect -> cut -> translate -> commit
    let sel_cfg = serde_json::json!({
        "tool": "select_rect",
        "selectionMode": "Replace"
    })
    .to_string();
    session.begin_pointer(3, 3, &sel_cfg, false).unwrap();
    session.continue_pointer(7, 7, false).unwrap();
    session.end_pointer().unwrap();

    session.cut_selection().unwrap();
    session.update_floating_transform(8, 8, 1.0, 1.0, 0.0, "RotSprite").unwrap();
    session.commit_floating().unwrap();

    let rgba = session.render_viewport_rgba(false);
    assert!(rgba.iter().skip(3).step_by(4).any(|&a| a == 255));

    // Export .aseprite and reload into a fresh EngineSession
    let ase = session.export_aseprite().unwrap();
    let loaded = EngineSession::from_file_bytes("Sword.aseprite", &ase).unwrap();
    let state: serde_json::Value = serde_json::from_str(&loaded.get_state_json()).unwrap();
    assert_eq!(state["width"], 16);
    assert_eq!(state["height"], 16);
}

#[test]
fn snap_to_grid_snaps_shapes_and_slices_to_tile_cells() {
    let mut session = EngineSession::new("SnapGrid", 16, 16, "rgba").unwrap();
    session.document_mut().grid.tile_grid_visible = true;
    session.document_mut().grid.snap_to_grid = true;
    session.document_mut().grid.grid_width = 8;
    session.document_mut().grid.grid_height = 8;

    let rect_cfg = serde_json::json!({
        "tool": "filled_rect",
        "brushSize": 1,
        "primary": "#FF0000FF"
    })
    .to_string();

    // Drag inside first cell (2, 3) -> second cell (10, 5): snaps to x=0..=15, y=0..=7
    session.begin_pointer(2, 3, &rect_cfg, false).unwrap();
    session.continue_pointer(10, 5, false).unwrap();
    session.end_pointer().unwrap();

    let rgba = session.render_viewport_rgba(false);
    assert_eq!(rgba[3], 255);
    assert_eq!(rgba[(7 * 16 + 15) * 4 + 3], 255);
    assert_eq!(rgba[(8 * 16) * 4 + 3], 0);

    // Slice tool also snaps to grid
    let slice_cfg = serde_json::json!({ "tool": "slice" }).to_string();
    session.begin_pointer(9, 9, &slice_cfg, false).unwrap();
    session.continue_pointer(11, 12, false).unwrap();
    session.end_pointer().unwrap();
    let st: serde_json::Value = serde_json::from_str(&session.get_state_json()).unwrap();
    assert_eq!(st["slices"][0]["x"], 8);
    assert_eq!(st["slices"][0]["y"], 8);
    assert_eq!(st["slices"][0]["width"], 8);
    assert_eq!(st["slices"][0]["height"], 8);
}

#[test]
fn fx_and_flip_deduplicate_linked_cels_and_support_frame_scope() {
    let mut session = EngineSession::new("LinkedFx", 8, 8, "rgba").unwrap();
    let pen_cfg = serde_json::json!({
        "tool": "pencil",
        "brushSize": 1,
        "primary": "#204080FF"
    })
    .to_string();
    session.begin_pointer(1, 1, &pen_cfg, false).unwrap();
    session.end_pointer().unwrap();

    // Add frame 1 and link cel (0, 1) on Layer 1
    session.document_mut().add_frame(100).unwrap();
    session.document_mut().link_cels(1, &[0, 1]).unwrap();

    // Invert across all_frames: linked cel must be inverted ONCE (not twice back to #204080FF!)
    let invert_json = serde_json::json!({ "type": "invert" }).to_string();
    session.apply_fx(&invert_json, "all_frames").unwrap();
    assert_eq!(session.sample_color(1, 1, false), "#DFBF7FFF");

    // Flip sprite horizontally: linked cel must be flipped ONCE (pixel moves from x=1 to x=6)
    session.flip(true, "sprite").unwrap();
    assert_eq!(session.sample_color(1, 1, false), "#00000000");
    assert_eq!(session.sample_color(6, 1, false), "#DFBF7FFF");

    // Add second layer on frame 0 and test "frame" FX scope
    session.document_mut().active_frame = 0;
    let l2 = session.document_mut().add_image_layer("Layer 2", None).unwrap();
    session.document_mut().active_layer_id = l2;
    session.begin_pointer(2, 2, &pen_cfg, false).unwrap();
    session.end_pointer().unwrap();

    session.apply_fx(&invert_json, "frame").unwrap();
    // Both Layer 1 (at 6,1) and Layer 2 (at 2,2) on frame 0 were inverted!
    assert_eq!(session.sample_color(6, 1, true), "#204080FF");
    assert_eq!(session.sample_color(2, 2, true), "#DFBF7FFF");
}

#[test]
fn floating_selection_nearest_serialization_locked_commit_cancel_and_move_tool() {
    let mut session = EngineSession::new("FloatLifecycle", 8, 8, "rgba").unwrap();
    let pen_cfg = serde_json::json!({
        "tool": "pencil",
        "brushSize": 1,
        "primary": "#FFAA00FF"
    })
    .to_string();
    session.begin_pointer(2, 2, &pen_cfg, false).unwrap();
    session.end_pointer().unwrap();

    // Select (2,2) and drag with Move tool -> lifts selection and moves to (5, 5)
    let sel_cfg = serde_json::json!({ "tool": "select_rect", "selectionMode": "Replace" }).to_string();
    session.begin_pointer(2, 2, &sel_cfg, false).unwrap();
    session.end_pointer().unwrap();

    let move_cfg = serde_json::json!({ "tool": "move" }).to_string();
    session.begin_pointer(2, 2, &move_cfg, false).unwrap();
    session.continue_pointer(5, 5, false).unwrap();
    session.end_pointer().unwrap();

    // Update rotation algorithm to Nearest -> get_state_json must report "Nearest"
    session
        .update_floating_transform(5, 5, 1.0, 1.0, 0.0, "Nearest")
        .unwrap();
    let st: serde_json::Value = serde_json::from_str(&session.get_state_json()).unwrap();
    assert_eq!(st["floating"]["algorithm"], "Nearest");

    // Lock active layer -> commit_floating must fail WITHOUT losing floating selection!
    session.document_mut().set_layer_locked(1, true).unwrap();
    assert!(session.commit_floating().is_err());
    let st_after_err: serde_json::Value = serde_json::from_str(&session.get_state_json()).unwrap();
    assert!(st_after_err["floating"].is_object());

    // Cancel floating -> restores lifted pixel back to original (2, 2) cleanly!
    session.cancel_floating();
    session.document_mut().set_layer_locked(1, false).unwrap();
    assert_eq!(session.sample_color(2, 2, true), "#FFAA00FF");
    assert_eq!(session.sample_color(5, 5, true), "#00000000");

    // Whole-cel move without selection shifts pixel inside buffer keeping cel.x == 0, cel.y == 0
    session.begin_pointer(2, 2, &move_cfg, false).unwrap();
    session.continue_pointer(4, 3, false).unwrap();
    session.end_pointer().unwrap();
    assert_eq!(session.sample_color(4, 3, false), "#FFAA00FF");
    let st_moved: serde_json::Value = serde_json::from_str(&session.get_state_json()).unwrap();
    assert_eq!(st_moved["layers"][0]["cels"][0]["x"], 0);
    assert_eq!(st_moved["layers"][0]["cels"][0]["y"], 0);
}
