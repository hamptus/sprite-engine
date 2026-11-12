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
    let preview = session.preview_fx_rgba(&fx_json).unwrap();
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
