use serde_json::json;
use sprite_core::{canvas::CanvasBuffer, codecs::png_atlas::decode_png_canvas, color::Rgba};
use sprite_engine::{
    error::ErrorCode,
    ops::Op,
    read::{ReadRequest, ReadResult},
    render::{PreviewOptions, RenderedImage},
    session::{CreateSpec, Session},
};

fn ops(value: serde_json::Value) -> Vec<Op> {
    serde_json::from_value(value).expect("ops parse")
}

fn session(width: u32, height: u32) -> Session {
    let spec: CreateSpec = serde_json::from_value(json!({ "width": width, "height": height })).unwrap();
    Session::create(&spec).unwrap()
}

/// Renders a preview without rulers unless `opts` asks for them, so these tests can check exact
/// image geometry; the rulers have their own tests.
fn preview(s: &Session, mut opts: serde_json::Value) -> Result<(RenderedImage, CanvasBuffer), sprite_engine::EngineError> {
    if let Some(map) = opts.as_object_mut() {
        map.entry("rulers").or_insert(json!(false));
    }
    let opts: PreviewOptions = serde_json::from_value(opts).expect("preview options parse");
    let img = s.render(&opts)?;
    let decoded = decode_png_canvas(&img.png).expect("png decodes");
    assert_eq!((decoded.width(), decoded.height()), (img.width, img.height));
    Ok((img, decoded))
}

fn read(s: &Session, req: serde_json::Value) -> Result<ReadResult, sprite_engine::EngineError> {
    let req: ReadRequest = serde_json::from_value(req).expect("read request parse");
    s.read(&req)
}

fn layer_pixel(s: &Session, layer: &str, frame: usize, x: i32, y: i32) -> Rgba {
    let doc = s.document();
    let id = doc.layers().iter().find(|l| l.name == layer).unwrap().id;
    doc.cel_image_buffer(id, frame)
        .unwrap()
        .map_or(Rgba::TRANSPARENT, |b| b.get_pixel(x, y))
}

#[test]
fn read_grid_roundtrips_through_pixels_grid() {
    let mut s = session(12, 10);
    s.apply(
        &ops(json!([{
            "op": "pixels_grid", "target": { "layer": "Layer 1" }, "x": 2, "y": 1,
            "rows": [
                "#..o.",
                ".hh..",
                "o#h#s",
                "....s"
            ],
            "legend": { "#": "#102030", "o": "#ff8800", "h": "#ffffff80", "s": "#00ff0001" }
        }])),
        None,
    )
    .unwrap();
    let before = s.summary();
    let out = read(
        &s,
        json!({ "include": ["pixels"], "pixels": { "target": { "layer": "Layer 1" }, "region": { "x": 1, "y": 0, "w": 7, "h": 6 } } }),
    )
    .unwrap();
    assert_eq!(s.summary(), before, "read must not change the sprite");
    let grid = out.pixels.expect("pixels");
    assert_eq!((grid.x, grid.y, grid.w, grid.h), (1, 0, 7, 6));
    let rows = grid.rows.clone().expect("rows");
    assert!(grid.hex_rows.is_none());
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0], ".......");
    // First-seen order across rows: #102030 -> a, #ff8800 -> b, #ffffff80 -> c, #00ff0001 -> d.
    assert_eq!(rows[1], ".a..b..");
    assert_eq!(rows[2], "..cc...");
    assert_eq!(rows[3], ".bacad.");
    assert_eq!(grid.legend[&'a'], "#102030");
    assert_eq!(grid.legend[&'c'], "#ffffff80");
    assert_eq!(grid.legend.len(), 4);

    // Write the read output back as a pixels_grid on a blank layer.
    s.apply(&ops(json!([{ "op": "add_layer", "name": "copy" }])), None).unwrap();
    let legend: serde_json::Map<String, serde_json::Value> =
        grid.legend.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    s.apply(
        &ops(json!([{
            "op": "pixels_grid", "target": { "layer": "copy" }, "x": grid.x, "y": grid.y,
            "rows": rows, "legend": legend
        }])),
        None,
    )
    .unwrap();
    for y in 0..10 {
        for x in 0..12 {
            assert_eq!(layer_pixel(&s, "copy", 0, x, y), layer_pixel(&s, "Layer 1", 0, x, y), "pixel {x},{y}");
        }
    }
    // And reading the copy gives back the same grid.
    let again = read(
        &s,
        json!({ "include": ["pixels"], "pixels": { "target": { "layer": "copy" }, "region": { "x": 1, "y": 0, "w": 7, "h": 6 } } }),
    )
    .unwrap();
    assert_eq!(again.pixels.unwrap(), grid);
}

#[test]
fn read_respects_cel_offset_and_composite() {
    let mut s = session(4, 4);
    s.apply(
        &ops(json!([
            { "op": "pixels", "target": { "layer": "Layer 1" }, "points": [[1, 1]], "color": "#ff0000" },
            { "op": "set_cel", "target": { "layer": "Layer 1" }, "x": 1, "y": 0 },
            { "op": "add_layer", "name": "top" },
            { "op": "pixels", "target": { "layer": "top" }, "points": [[0, 0]], "color": "#0000ff" }
        ])),
        None,
    )
    .unwrap();
    // Canvas pixel (2, 1) holds the red pixel after the offset.
    let layer = read(&s, json!({ "include": ["pixels"], "pixels": { "target": { "layer": "Layer 1" } } }))
        .unwrap()
        .pixels
        .unwrap();
    assert_eq!(layer.rows.unwrap(), vec!["....", "..a.", "....", "...."]);
    let comp = read(
        &s,
        json!({ "include": ["pixels"], "pixels": { "target": { "layer": "top" }, "composite": true } }),
    )
    .unwrap()
    .pixels
    .unwrap();
    assert_eq!(comp.rows.unwrap(), vec!["a...", "..b.", "....", "...."]);
    assert_eq!(comp.legend[&'a'], "#0000ff");
    assert_eq!(comp.legend[&'b'], "#ff0000");
}

#[test]
fn read_over_62_colors_uses_hex_rows() {
    let mut s = session(8, 8);
    let points: Vec<serde_json::Value> = (0..64)
        .map(|i| {
            json!({ "op": "pixels", "target": { "layer": "Layer 1" }, "points": [[i % 8, i / 8]],
                "color": format!("#{:02x}{:02x}40", i * 4, 255 - i * 4) })
        })
        .collect();
    s.apply(&ops(json!(points)), None).unwrap();
    let grid = read(&s, json!({ "include": ["pixels"], "pixels": { "target": { "layer": "Layer 1" } } }))
        .unwrap()
        .pixels
        .unwrap();
    assert!(grid.rows.is_none());
    assert!(grid.legend.is_empty());
    let hex = grid.hex_rows.expect("hex rows");
    assert_eq!(hex.len(), 8);
    assert!(hex.iter().all(|r| r.len() == 8));
    assert_eq!(hex[0][1], "#04fb40");
    assert_eq!(hex[7][7], format!("#{:02x}{:02x}40", 63 * 4, 255 - 63 * 4));

    // 62 colors still fit in a legend.
    let mut s = session(8, 8);
    let points: Vec<serde_json::Value> = (0..62)
        .map(|i| {
            json!({ "op": "pixels", "target": { "layer": "Layer 1" }, "points": [[i % 8, i / 8]],
                "color": format!("#{:02x}0000", i * 4 + 1) })
        })
        .collect();
    s.apply(&ops(json!(points)), None).unwrap();
    let grid = read(&s, json!({ "include": ["pixels"], "pixels": { "target": { "layer": "Layer 1" } } }))
        .unwrap()
        .pixels
        .unwrap();
    let rows = grid.rows.unwrap();
    assert_eq!(rows[0], "abcdefgh");
    assert_eq!(rows[3], "yzABCDEF");
    assert_eq!(rows[7], "456789..");
    assert_eq!(grid.legend.len(), 62);
}

#[test]
fn read_region_over_64_errors() {
    let s = session(100, 100);
    let err = read(
        &s,
        json!({ "include": ["pixels"], "pixels": { "target": { "layer": "Layer 1" }, "region": { "x": 0, "y": 0, "w": 65, "h": 10 } } }),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded, "{err:?}");
    // No region on a sprite larger than 64x64 asks for one.
    let err = read(&s, json!({ "include": ["pixels"], "pixels": { "target": { "layer": "Layer 1" } } })).unwrap_err();
    assert_eq!(err.code, ErrorCode::LimitExceeded);
    assert!(err.message.contains("region"), "{}", err.message);
    // A region off the canvas, an empty region, and pixels without a spec are invalid.
    for bad in [
        json!({ "include": ["pixels"], "pixels": { "target": { "layer": "Layer 1" }, "region": { "x": 90, "y": 0, "w": 20, "h": 4 } } }),
        json!({ "include": ["pixels"], "pixels": { "target": { "layer": "Layer 1" }, "region": { "x": -1, "y": 0, "w": 2, "h": 2 } } }),
        json!({ "include": ["pixels"], "pixels": { "target": { "layer": "Layer 1" }, "region": { "x": 0, "y": 0, "w": 0, "h": 2 } } }),
        json!({ "include": ["pixels"] }),
    ] {
        let err = read(&s, bad.clone()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "{bad}: {err:?}");
    }
    let err = read(&s, json!({ "pixels": { "target": { "layer": "nope" }, "region": { "x": 0, "y": 0, "w": 2, "h": 2 } } }))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::LayerNotFound);
    let err = read(&s, json!({ "pixels": { "target": { "layer": "Layer 1", "frame": 3 }, "region": { "x": 0, "y": 0, "w": 2, "h": 2 } } }))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::FrameOutOfRange);
}

#[test]
fn read_structure_and_palette_with_transparent_index() {
    let spec: CreateSpec = serde_json::from_value(
        json!({ "width": 4, "height": 4, "color_mode": "indexed", "palette": ["#000", "#ffffff"] }),
    )
    .unwrap();
    let s = Session::create(&spec).unwrap();
    let out = read(&s, json!({ "include": ["structure", "palette"] })).unwrap();
    let summary = out.summary.unwrap();
    assert_eq!(summary.transparent_index, Some(0));
    assert_eq!(out.transparent_index, Some(0));
    assert_eq!(out.palette.unwrap(), vec!["#00000000", "#000000", "#ffffff"]);
    assert!(out.pixels.is_none());

    // RGBA sprites have no transparent index; the default include is the structure.
    let s = session(4, 4);
    let out = read(&s, json!({})).unwrap();
    assert!(out.summary.unwrap().transparent_index.is_none());
    assert!(out.palette.is_none() && out.transparent_index.is_none());
    let as_json = serde_json::to_value(read(&s, json!({ "include": ["palette"] })).unwrap()).unwrap();
    // No palette was chosen, so it holds only the transparent placeholder.
    assert_eq!(as_json["palette"], json!(["#00000000"]));
    assert!(as_json.get("transparent_index").is_none());
}

#[test]
fn preview_default_scale_fits_512() {
    let cases = [((32, 32), 16), ((100, 40), 5), ((512, 8), 1), ((600, 10), 1), ((33, 1), 15)];
    for ((w, h), scale) in cases {
        let s = session(w, h);
        let (img, _) = preview(&s, json!({})).unwrap();
        assert_eq!(img.scale, scale, "{w}x{h}");
        assert_eq!((img.width, img.height), (w * scale as u32, h * scale as u32), "{w}x{h}");
        assert_eq!(img.frames, vec![0]);
    }
}

#[test]
fn preview_scale_8_is_exact_nearest_neighbor() {
    let mut s = session(4, 3);
    s.apply(
        &ops(json!([{
            "op": "pixels_grid", "target": { "layer": "Layer 1" }, "x": 0, "y": 0,
            "rows": ["abcd", "efgh", "ijkl"],
            "legend": {
                "a": "#ff0000", "b": "#00ff00", "c": "#0000ff", "d": "#ffff00",
                "e": "#00ffff", "f": "#ff00ff", "g": "#123456", "h": "#654321",
                "i": "#ffffff", "j": "#000000", "k": "#808000", "l": "#008080"
            }
        }])),
        None,
    )
    .unwrap();
    let (img, out) = preview(&s, json!({ "scale": 8 })).unwrap();
    assert_eq!((img.width, img.height, img.scale), (32, 24, 8));
    let src = s.document().composite_frame(0, false);
    let mut grid_pixels = 0;
    for y in 0..24 {
        for x in 0..32 {
            let want = src.get_pixel(x / 8, y / 8);
            let got = out.get_pixel(x, y);
            if (x % 8 == 0 && x > 0) || (y % 8 == 0 && y > 0) {
                // Grid line: mid gray at 40% over the pixel, so it differs but stays opaque.
                assert_eq!(got.a, 255);
                let expect = |c: u8| (c as i32 + (128 - c as i32) * 102 / 255) as u8;
                assert_eq!(got, Rgba::new(expect(want.r), expect(want.g), expect(want.b), 255), "grid {x},{y}");
                grid_pixels += 1;
            } else {
                assert_eq!(got, want, "pixel {x},{y}");
            }
        }
    }
    assert!(grid_pixels > 0);

    // Without the grid every pixel is exact.
    let (_, out) = preview(&s, json!({ "scale": 8, "grid": false })).unwrap();
    for y in 0..24 {
        for x in 0..32 {
            assert_eq!(out.get_pixel(x, y), src.get_pixel(x / 8, y / 8));
        }
    }
}

#[test]
fn preview_checkerboard_shows_transparency() {
    let s = session(4, 4);
    let (_, out) = preview(&s, json!({ "scale": 8, "grid": false })).unwrap();
    // Squares of scale / 2 = 4 output pixels, light first.
    assert_eq!(out.get_pixel(0, 0), Rgba::new(0xd8, 0xd8, 0xd8, 255));
    assert_eq!(out.get_pixel(4, 0), Rgba::new(0xb0, 0xb0, 0xb0, 255));
    assert_eq!(out.get_pixel(4, 4), Rgba::new(0xd8, 0xd8, 0xd8, 255));
    let (_, out) = preview(&s, json!({ "scale": 8, "grid": false, "checkerboard": false })).unwrap();
    assert_eq!(out.get_pixel(0, 0), Rgba::TRANSPARENT);
}

#[test]
fn preview_strip_of_tag_has_expected_width() {
    let mut s = session(16, 16);
    s.apply(
        &ops(json!([
            { "op": "add_frame" }, { "op": "add_frame" }, { "op": "add_frame" }, { "op": "add_frame" },
            { "op": "add_tag", "name": "walk", "from": 1, "to": 3 },
            { "op": "pixels", "target": { "layer": "Layer 1", "frame": 2 }, "points": [[0, 0]], "color": "#ff0000" }
        ])),
        None,
    )
    .unwrap();
    // 3 cells of 32 px, two 1 px separators, a 7 px label band (label scale 1) above each cell.
    let (img, out) = preview(&s, json!({ "frames": { "tag": "walk" }, "layout": "strip", "scale": 2 })).unwrap();
    assert_eq!(img.frames, vec![1, 2, 3]);
    assert_eq!((img.width, img.height), (3 * 32 + 2, 32 + 7));
    // Frame 2 is the second cell: x from 33, y from 7.
    assert_eq!(out.get_pixel(33, 7), Rgba::new(255, 0, 0, 255));
    assert_eq!(out.get_pixel(32, 20), Rgba::new(0x40, 0x40, 0x40, 255), "separator");
    assert_eq!(out.get_pixel(0, 0), Rgba::new(0x20, 0x20, 0x20, 255), "label band");
    // Frame number "1" in the first band: glyph column 1 at x = 1 + 1, rows from y = 1.
    assert_eq!(out.get_pixel(2, 1), Rgba::new(0xf0, 0xf0, 0xf0, 255), "label digit");

    let (img, _) = preview(&s, json!({ "frames": { "tag": "walk" }, "layout": "strip", "scale": 2, "frame_labels": false })).unwrap();
    assert_eq!((img.width, img.height), (96, 32));

    // Grid layout: 5 frames in 3 columns and 2 rows.
    let (img, _) = preview(&s, json!({ "frames": "all", "layout": "grid", "scale": 1, "frame_labels": false })).unwrap();
    assert_eq!((img.width, img.height), (48, 32));
    assert_eq!(img.frames, vec![0, 1, 2, 3, 4]);
    let (img, _) = preview(&s, json!({ "frames": "all", "scale": 1 })).unwrap();
    assert_eq!((img.width, img.height), (3 * 16 + 2, 2 * (16 + 7) + 1), "several frames default to grid");

    // Default scale for a strip keeps the whole image within 512.
    let (img, _) = preview(&s, json!({ "frames": "all", "layout": "strip" })).unwrap();
    assert!(img.width <= 512 && img.height <= 512, "{}x{}", img.width, img.height);
    assert_eq!(img.scale, 6);

    let err = preview(&s, json!({ "frames": [0, 1], "layout": "single" })).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn preview_layer_isolation_hides_other_layers() {
    let mut s = session(2, 1);
    s.apply(
        &ops(json!([
            { "op": "pixels", "target": { "layer": "Layer 1" }, "points": [[0, 0], [1, 0]], "color": "#ff0000" },
            { "op": "add_layer", "name": "top" },
            { "op": "pixels", "target": { "layer": "top" }, "points": [[1, 0]], "color": "#0000ff" },
            { "op": "add_layer", "name": "ghost" },
            { "op": "pixels", "target": { "layer": "ghost" }, "points": [[0, 0]], "color": "#00ff00" },
            { "op": "set_layer", "layer": "ghost", "visible": false }
        ])),
        None,
    )
    .unwrap();
    let base = json!({ "scale": 1, "checkerboard": false });
    let with = |extra: serde_json::Value| {
        let mut o = base.clone();
        o.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        o
    };
    let (_, out) = preview(&s, base.clone()).unwrap();
    assert_eq!(out.get_pixel(0, 0), Rgba::new(255, 0, 0, 255));
    assert_eq!(out.get_pixel(1, 0), Rgba::new(0, 0, 255, 255));

    let (_, out) = preview(&s, with(json!({ "layers": ["top"] }))).unwrap();
    assert_eq!(out.get_pixel(0, 0), Rgba::TRANSPARENT);
    assert_eq!(out.get_pixel(1, 0), Rgba::new(0, 0, 255, 255));

    // An isolated layer renders even when hidden.
    let (_, out) = preview(&s, with(json!({ "layers": ["ghost"] }))).unwrap();
    assert_eq!(out.get_pixel(0, 0), Rgba::new(0, 255, 0, 255));
    assert_eq!(out.get_pixel(1, 0), Rgba::TRANSPARENT);

    let (_, out) = preview(&s, with(json!({ "include_hidden": true }))).unwrap();
    assert_eq!(out.get_pixel(0, 0), Rgba::new(0, 255, 0, 255));

    // The session's document is untouched.
    assert!(!s.document().layers().iter().find(|l| l.name == "ghost").unwrap().visible);

    let err = preview(&s, with(json!({ "layers": ["nope"] }))).unwrap_err();
    assert_eq!(err.code, ErrorCode::LayerNotFound);
}

#[test]
fn preview_isolated_group_renders_children() {
    let mut s = session(2, 1);
    s.apply(
        &ops(json!([
            { "op": "pixels", "target": { "layer": "Layer 1" }, "points": [[0, 0]], "color": "#ff0000" },
            { "op": "add_layer", "name": "g", "kind": "group" },
            { "op": "add_layer", "name": "child", "parent": "g" },
            { "op": "pixels", "target": { "layer": "child" }, "points": [[1, 0]], "color": "#00ff00" }
        ])),
        None,
    )
    .unwrap();
    let (_, out) = preview(&s, json!({ "scale": 1, "checkerboard": false, "layers": ["g"] })).unwrap();
    assert_eq!(out.get_pixel(0, 0), Rgba::TRANSPARENT);
    assert_eq!(out.get_pixel(1, 0), Rgba::new(0, 255, 0, 255));
    // Isolating a child of a hidden group still shows it.
    s.apply(&ops(json!([{ "op": "set_layer", "layer": "g", "visible": false }])), None).unwrap();
    let (_, out) = preview(&s, json!({ "scale": 1, "checkerboard": false, "layers": ["child"] })).unwrap();
    assert_eq!(out.get_pixel(1, 0), Rgba::new(0, 255, 0, 255));
}

#[test]
fn preview_onion_tints_neighbors() {
    let mut s = session(3, 1);
    s.apply(
        &ops(json!([
            { "op": "add_frame" }, { "op": "add_frame" },
            { "op": "pixels", "target": { "layer": "Layer 1", "frame": 0 }, "points": [[0, 0]], "color": "#ffffff" },
            { "op": "pixels", "target": { "layer": "Layer 1", "frame": 1 }, "points": [[1, 0]], "color": "#ffffff" },
            { "op": "pixels", "target": { "layer": "Layer 1", "frame": 2 }, "points": [[2, 0]], "color": "#ffffff" }
        ])),
        None,
    )
    .unwrap();
    let (img, out) = preview(
        &s,
        json!({ "frames": 1, "scale": 1, "checkerboard": false, "onion": { "prev": 1, "next": 1 } }),
    )
    .unwrap();
    assert_eq!(img.frames, vec![1]);
    // Previous frame: 50% mix with #ff2020 at alpha 96. Next frame: 50% mix with #2060ff at alpha 96.
    assert_eq!(out.get_pixel(0, 0), Rgba::new(255, 143, 143, 96));
    assert_eq!(out.get_pixel(2, 0), Rgba::new(143, 175, 255, 96));
    assert_eq!(out.get_pixel(1, 0), Rgba::new(255, 255, 255, 255));

    // Farther ghosts are fainter (alpha 96 / step); frames past the ends are skipped.
    let (_, out) = preview(
        &s,
        json!({ "frames": 2, "scale": 1, "checkerboard": false, "onion": { "prev": 2, "next": 3 } }),
    )
    .unwrap();
    assert_eq!(out.get_pixel(0, 0), Rgba::new(255, 143, 143, 48));
    assert_eq!(out.get_pixel(1, 0), Rgba::new(255, 143, 143, 96));
    assert_eq!(out.get_pixel(2, 0), Rgba::new(255, 255, 255, 255));

    let err = preview(&s, json!({ "onion": { "prev": 9, "next": 0 } })).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn preview_over_2048_uses_the_largest_scale_that_fits() {
    let s = session(256, 256);
    let (img, _) = preview(&s, json!({ "scale": 16 })).unwrap();
    assert_eq!((img.width, img.height, img.scale, img.reduced_from), (2048, 2048, 8, Some(16)));
    let (img, _) = preview(&s, json!({ "scale": 8 })).unwrap();
    assert_eq!((img.width, img.height, img.reduced_from), (2048, 2048, None));
    assert_eq!(preview(&s, json!({ "scale": 0 })).unwrap_err().code, ErrorCode::InvalidInput);
    // Past the largest scale there is, small sprites get that scale.
    let (img, _) = preview(&session(8, 8), json!({ "scale": 1000, "style": "clean" })).unwrap();
    assert_eq!((img.width, img.scale, img.reduced_from), (128, 16, Some(1000)));

    // Even scale 1 cannot fit three 1024 px frames side by side.
    let mut s = session(1024, 8);
    s.apply(&ops(json!([{ "op": "add_frame" }, { "op": "add_frame" }])), None).unwrap();
    for opts in [json!({ "frames": "all", "layout": "strip" }), json!({ "frames": "all", "layout": "strip", "scale": 4 })] {
        let err = preview(&s, opts).unwrap_err();
        assert_eq!(err.code, ErrorCode::LimitExceeded);
    }
    let (img, _) = preview(&s, json!({ "frames": "all", "layout": "grid", "frame_labels": false })).unwrap();
    assert_eq!((img.width, img.height), (2048, 16));
}

#[test]
fn render_metadata_serializes_without_png() {
    let s = session(4, 4);
    let img = s.render(&serde_json::from_value(json!({})).unwrap()).unwrap();
    let v = serde_json::to_value(&img).unwrap();
    assert!(v.get("png").is_none());
    // 4 px at scale 16, plus the default 7 px left ruler.
    assert_eq!(v["width"], 71);
    assert_eq!(v["rulers"], true);
    assert_eq!(v["frames"], json!([0]));
}

fn run_example(name: &str) -> (Session, serde_json::Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/examples").join(name);
    let value: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut s = Session::create(&serde_json::from_value(value["create"].clone()).unwrap()).unwrap();
    s.apply(&ops(value["ops"].clone()), None).unwrap();
    (s, value)
}

#[test]
fn examples_produce_expected_output() {
    let (s, value) = run_example("read_region.json");
    let out = read(&s, value["read"].clone()).unwrap();
    assert!(out.summary.is_some() && out.palette.is_some());
    let grid = out.pixels.unwrap();
    assert_eq!(grid.rows.unwrap(), vec![".aaaa.", "aababa", "aaaaaa", "abaaba", ".abba."]);
    assert_eq!(grid.legend[&'a'], "#ffec27");
    assert_eq!(grid.legend[&'b'], "#000000");

    let (s, value) = run_example("preview_tag_strip.json");
    let (img, _) = preview(&s, value["preview"].clone()).unwrap();
    assert_eq!(img.frames, vec![0, 1, 2]);
    // Cells of 128 px, label scale 3 (21 px band), two separators.
    assert_eq!((img.width, img.height), (3 * 128 + 2, 128 + 21));
}

#[test]
fn walk_cycle_strip_preview_is_compact() {
    let example: serde_json::Value =
        serde_json::from_str(include_str!("examples/walk_cycle_ops.json")).unwrap();
    let spec: CreateSpec = serde_json::from_value(example["create"].clone()).unwrap();
    let mut s = Session::create(&spec).unwrap();
    s.apply(&ops(example["ops"].clone()), None).unwrap();
    for opts in [
        json!({ "frames": { "tag": "walk" }, "layout": "strip", "scale": 4 }),
        json!({ "frames": { "tag": "walk" }, "layout": "strip", "scale": 4, "frame_labels": false, "checkerboard": false }),
    ] {
        let (img, decoded) = preview(&s, opts.clone()).unwrap();
        // The RGBA encoding used before (and still used by exports) of the same pixels.
        let before = sprite_core::codecs::png_atlas::encode_png_canvas(&decoded, 1).unwrap().len();
        let after = img.png.len();
        println!("walk strip {opts}: {before} bytes as RGBA, {after} bytes compact");
        assert!(after * 4 < before, "{opts}: {after} bytes is not much smaller than {before}");
    }
}

#[test]
fn read_accepts_history_but_leaves_it_to_the_service() {
    let s = session(4, 4);
    let result = read(&s, json!({ "include": ["structure", "history"] })).unwrap();
    assert!(result.summary.is_some());
    assert!(result.history.is_none());
    let text = serde_json::to_string(&result).unwrap();
    assert!(!text.contains("history"), "{text}");
}
