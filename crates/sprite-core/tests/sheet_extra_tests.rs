use serde_json::Value;
use sprite_core::{
    blend::BlendMode,
    canvas::CanvasBuffer,
    codecs::sheet::{
        blend_mode_name, export_spritesheet, export_view, shown_layers, AtlasJsonFormat, AtlasLayout,
        SpritesheetExportOptions,
    },
    color::Rgba,
    document::{ColorMode, Document, LayerId, PlaybackDirection, ReferenceImage, Slice, SliceKey},
    palette::Palette,
    userdata::{PropertyMap, PropertyValue, UserData},
};

fn property_map() -> PropertyMap {
    let mut m = PropertyMap::new();
    m.insert("b".into(), PropertyValue::Bool(true));
    m.insert("i8".into(), PropertyValue::Int8(-2));
    m.insert("u8".into(), PropertyValue::Uint8(3));
    m.insert("i16".into(), PropertyValue::Int16(-4));
    m.insert("u16".into(), PropertyValue::Uint16(5));
    m.insert("i32".into(), PropertyValue::Int32(-6));
    m.insert("u32".into(), PropertyValue::Uint32(7));
    m.insert("i64".into(), PropertyValue::Int64(-8));
    m.insert("u64".into(), PropertyValue::Uint64(9));
    m.insert("fixed".into(), PropertyValue::Fixed(65536 * 2 + 32768));
    m.insert("float".into(), PropertyValue::Float(1.5));
    m.insert("double".into(), PropertyValue::Double(0.123456789));
    m.insert("str".into(), PropertyValue::String("hi \"there\"".into()));
    m.insert("point".into(), PropertyValue::Point { x: 1, y: 2 });
    m.insert("vec".into(), PropertyValue::Vector(vec![PropertyValue::Int8(1)]));
    let mut nested = PropertyMap::new();
    nested.insert("k".into(), PropertyValue::Uint16(42));
    m.insert("map".into(), PropertyValue::Map(nested));
    m
}

fn make_doc() -> Document {
    let mut doc = Document::new("Hero", 8, 8, ColorMode::Rgba).unwrap();
    doc.set_frame_duration(0, 100).unwrap();
    doc.add_frame(200).unwrap();
    doc.add_frame(150).unwrap();

    let base = doc.layers()[0].id;
    doc.set_cel_pixel(base, 0, 2, 2, Rgba::new(255, 0, 0, 255)).unwrap();
    doc.set_cel_pixel(base, 1, 0, 0, Rgba::new(0, 255, 0, 255)).unwrap();
    doc.set_cel_pixel(base, 1, 7, 7, Rgba::new(0, 0, 255, 255)).unwrap();
    // Cel user data on frame 1.
    {
        let layer = doc.layer_mut(base).unwrap();
        layer.cels[1].user_data.text = Some("cel note".into());
        layer.cels[1].user_data.color = Some(Rgba::new(1, 2, 3, 4));
        layer.cels[1].user_data.properties.push(("".into(), property_map()));
        layer.cels[1].user_data.properties.push(("ext".into(), property_map()));
    }

    let top = doc.add_image_layer("top", None).unwrap();
    doc.set_cel_pixel(top, 0, 4, 4, Rgba::new(10, 200, 30, 255)).unwrap();
    doc.set_layer_blend_mode(top, BlendMode::Multiply).unwrap();
    doc.set_layer_opacity(top, 180).unwrap();
    {
        let layer = doc.layer_mut(top).unwrap();
        layer.user_data.text = Some("layer note".into());
        layer.user_data.color = Some(Rgba::new(9, 8, 7, 255));
        layer.user_data.properties.push(("".into(), property_map()));
    }

    let group = doc.add_group_layer("grp", None).unwrap();
    let child = doc.add_image_layer("child", Some(group)).unwrap();
    doc.set_cel_pixel(child, 0, 1, 1, Rgba::new(70, 80, 90, 255)).unwrap();
    doc.layer_mut(child).unwrap().cels[0].user_data.text = Some("child cel".into());
    doc.layer_mut(group).unwrap().user_data.text = Some("group note".into());

    let hidden = doc.add_image_layer("hidden", None).unwrap();
    doc.set_cel_pixel(hidden, 0, 6, 6, Rgba::new(200, 200, 200, 255)).unwrap();
    doc.set_layer_visible(hidden, false).unwrap();

    let reference = CanvasBuffer::new(8, 8).unwrap();
    doc.add_reference_layer("ref", ReferenceImage::new(reference)).unwrap();

    let walk = doc
        .add_frame_tag("walk", 0, 1, PlaybackDirection::Forward, Rgba::new(10, 20, 30, 255))
        .unwrap();
    doc.tag_mut(walk).unwrap().repeat = 3;
    doc.tag_mut(walk).unwrap().user_data.text = Some("tag note".into());
    doc.tag_mut(walk).unwrap().user_data.properties.push(("".into(), property_map()));
    doc.add_frame_tag("blink", 1, 2, PlaybackDirection::PingPong, Rgba::TRANSPARENT)
        .unwrap();
    doc.add_frame_tag("inner", 0, 0, PlaybackDirection::Reverse, Rgba::new(1, 1, 1, 255))
        .unwrap();
    doc.add_frame_tag("ppr", 2, 2, PlaybackDirection::PingPongReverse, Rgba::new(2, 2, 2, 255))
        .unwrap();

    let key = SliceKey {
        x: 1,
        y: 1,
        width: 4,
        height: 4,
        center: Some((2, 2, 1, 1)),
        pivot: Some((3, 3)),
    };
    doc.add_slice(Slice {
        id: 0,
        name: "first".into(),
        color: Rgba::new(12, 34, 56, 255),
        key: key.clone(),
        key_frame: 0,
        later_keys: vec![(
            2,
            SliceKey {
                x: 2,
                y: 2,
                width: 3,
                height: 3,
                center: Some((0, 0, 0, 0)),
                pivot: None,
            },
        )],
        user_data: UserData {
            text: Some("slice note".into()),
            ..Default::default()
        },
    })
    .unwrap();
    doc.add_slice(Slice {
        id: 0,
        name: "second".into(),
        color: Rgba::TRANSPARENT,
        key: SliceKey { center: None, pivot: None, ..key },
        key_frame: 1,
        later_keys: Vec::new(),
        user_data: UserData::default(),
    })
    .unwrap();
    doc
}

fn export(doc: &Document, opts: SpritesheetExportOptions) -> (Value, u32, u32, Vec<u8>) {
    let art = export_spritesheet(doc, &opts).expect("export succeeds");
    let json: Value = serde_json::from_str(&art.metadata_json).expect("valid JSON");
    (json, art.width, art.height, art.png_bytes)
}

#[test]
fn default_export_writes_hash_metadata_layers_tags_slices_and_properties() {
    let doc = make_doc();
    let opts = SpritesheetExportOptions::default();
    let (json, width, height, png) = export(&doc, opts.clone());
    assert_eq!(png[..8], [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    assert!(width >= 8 && height >= 8);
    let frames = json["frames"].as_object().unwrap();
    assert!(frames.contains_key("Hero 0.aseprite"), "{:?}", frames.keys().collect::<Vec<_>>());
    assert!(frames.contains_key("Hero 1.aseprite"));
    assert!(frames.contains_key("Hero 2.aseprite"));
    let frame0 = &frames["Hero 0.aseprite"];
    assert_eq!(frame0["duration"], 100);
    assert_eq!(frame0["trimmed"], false);
    assert_eq!(json["meta"]["app"], "sprite-engine");
    assert_eq!(json["meta"]["image"], "sheet.png");
    assert_eq!(json["meta"]["format"], "RGBA8888");
    assert_eq!(json["meta"]["scale"], "1");
    let tags = json["meta"]["frameTags"].as_array().unwrap();
    let names: Vec<&str> = tags.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["walk", "inner", "blink", "ppr"]);
    assert_eq!(tags[0]["repeat"], "3");
    assert_eq!(tags[3]["direction"], "pingpong_reverse");
    let layers = json["meta"]["layers"].as_array().unwrap();
    let layer_names: Vec<&str> = layers.iter().map(|l| l["name"].as_str().unwrap()).collect();
    assert_eq!(layer_names, vec!["Layer 1", "top", "grp", "child", "ref"]);
    let top = &layers[1];
    assert_eq!(top["opacity"], 180);
    assert_eq!(top["blendMode"], "multiply");
    assert_eq!(top["data"], "layer note");
    assert_eq!(top["color"], "#090807ff");
    assert!(top["properties"].is_object());
    let child = &layers[3];
    assert_eq!(child["group"], "grp");
    let grp = &layers[2];
    assert!(grp.get("opacity").is_none());
    assert!(grp["cels"].is_array());
    let base = &layers[0];
    assert!(base["cels"].is_array());
    let slices = json["meta"]["slices"].as_array().unwrap();
    assert_eq!(slices.len(), 2);
    assert_eq!(slices[0]["name"], "second");
    let first = &slices[1];
    assert_eq!(first["name"], "first");
    assert_eq!(first["data"], "slice note");
    assert!(first["keys"].as_array().unwrap().len() >= 1);
    assert_eq!(first["keys"][0]["center"]["w"], 1);
    assert_eq!(first["keys"][0]["pivot"]["x"], 3);
}

#[test]
fn layouts_trim_padding_extrude_scale_and_array_json() {
    let doc = make_doc();
    for layout in [
        AtlasLayout::HorizontalStrip,
        AtlasLayout::VerticalStrip,
        AtlasLayout::Rows { columns: 2 },
        AtlasLayout::Columns { rows: 2 },
        AtlasLayout::Packed,
    ] {
        let opts = SpritesheetExportOptions {
            layout,
            json_format: AtlasJsonFormat::Array,
            trim: true,
            border_padding: 1,
            shape_padding: 1,
            inner_padding: 1,
            extrude: true,
            scale: 2,
            frames: Some(vec![0, 2, 2]),
            image_name: "atlas.png".into(),
            ..Default::default()
        };
        let art = export_spritesheet(&doc, &opts).expect("layout export works");
        let json: Value = serde_json::from_str(&art.metadata_json).unwrap();
        let frames = json["frames"].as_array().unwrap();
        assert_eq!(frames.len(), 2, "{layout:?}");
        assert_eq!(frames[0]["filename"], "Hero 0.aseprite");
        assert_eq!(frames[0]["trimmed"], true);
        assert_eq!(json["meta"]["image"], "atlas.png");
        assert!(art.width > 0 && art.height > 0);
    }
}

#[test]
fn split_tags_layers_and_layer_selection_naming() {
    let doc = make_doc();
    let (json, _, _, _) = export(&doc, SpritesheetExportOptions {
        split_tags: true,
        ..Default::default()
    });
    let frames = json["frames"].as_object().unwrap();
    assert!(frames.contains_key("Hero #walk 0.aseprite"), "{:?}", frames.keys().collect::<Vec<_>>());
    assert!(frames.contains_key("Hero #walk 1.aseprite"));
    assert!(frames.contains_key("Hero #blink 0.aseprite")); // frame 1 is blink frame 0

    let (json, _, _, _) = export(&doc, SpritesheetExportOptions {
        split_layers: true,
        ..Default::default()
    });
    let frames = json["frames"].as_object().unwrap();
    assert!(frames.contains_key("Hero (Layer 1) 0.aseprite"), "{:?}", frames.keys().collect::<Vec<_>>());
    assert!(frames.contains_key("Hero (top) 0.aseprite"));
    assert!(frames.contains_key("Hero (child) 0.aseprite"));
    assert_eq!(frames.len(), 12); // 4 visible non-group layers (including reference) x 3 frames

    let top_id = doc.layers().iter().find(|l| l.name == "top").unwrap().id;
    let opts = SpritesheetExportOptions {
        layers: Some(vec![top_id]),
        ..Default::default()
    };
    let (json, _, _, _) = export(&doc, opts);
    let frames = json["frames"].as_object().unwrap();
    assert!(frames.contains_key("Hero (top) 0.aseprite"), "{:?}", frames.keys().collect::<Vec<_>>());
    let layers = json["meta"]["layers"].as_array().unwrap();
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0]["name"], "top");

    // Selecting a group renders its children but lists only the group.
    let group_id = doc.layers().iter().find(|l| l.name == "grp").unwrap().id;
    let view = export_view(&doc, Some(&[group_id])).unwrap();
    assert!(view.layer(group_id).unwrap().visible);
    let shown = shown_layers(&doc, Some(&[group_id])).unwrap();
    let shown_names: Vec<&str> = doc.layers().iter().zip(shown).filter(|(_, s)| *s).map(|(l, _)| l.name.as_str()).collect();
    assert_eq!(shown_names, vec!["grp", "child"]);
    let (json, _, _, _) = export(&doc, SpritesheetExportOptions {
        layers: Some(vec![group_id]),
        ..Default::default()
    });
    let layers = json["meta"]["layers"].as_array().unwrap();
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0]["name"], "grp");
    // Selecting the hidden layer still exports it.
    let hidden_id = doc.layers().iter().find(|l| l.name == "hidden").unwrap().id;
    export(&doc, SpritesheetExportOptions { layers: Some(vec![hidden_id]), ..Default::default() }).0
        .get("frames").unwrap();
}

#[test]
fn custom_filename_formats_placeholders_and_arguments() {
    let doc = make_doc();
    let top_id = doc.layers().iter().find(|l| l.name == "top").unwrap().id;
    let (json, _, _, _) = export(&doc, SpritesheetExportOptions {
        layers: Some(vec![top_id]),
        split_tags: true,
        filename_format: Some("{title}-{layer}-{group}-{tag}-{outertag}-{frame01}-{tagframe01}-{duration}-{nope}-{".into()),
        ..Default::default()
    });
    let frames = json["frames"].as_object().unwrap();
    let key = frames.keys().find(|k| k.contains("walk-walk")).expect("walk frame name");
    assert_eq!(key, "Hero-top--walk-walk-01-01-100-{nope}-{");

    // Unclosed brace and every layer placeholder path.
    let art = export_spritesheet(&doc, &SpritesheetExportOptions {
        split_layers: true,
        filename_format: Some("{title} ({layer}/{group}) {frame}{tagframe}".into()),
        ..Default::default()
    })
    .unwrap();
    let json: Value = serde_json::from_str(&art.metadata_json).unwrap();
    assert!(json["frames"].as_object().unwrap().keys().any(|k| k.contains("Hero (child/grp) 0")));
}

#[test]
fn indexed_export_and_rgba_fallback() {
    let mut doc = Document::new("Idx", 4, 4, ColorMode::Indexed { transparent_index: 0 }).unwrap();
    doc.palette = Palette::from_colors("p", vec![Rgba::new(255, 0, 0, 255), Rgba::new(0, 0, 255, 255)]);
    let layer = doc.layers()[0].id;
    doc.set_cel_pixel(layer, 0, 1, 1, Rgba::new(255, 0, 0, 255)).unwrap();
    let (json, _, _, png) = export(&doc, SpritesheetExportOptions::default());
    assert_eq!(json["meta"]["format"], "I8");
    assert_eq!(png[..4], [0x89, b'P', b'N', b'G']);

    // A color outside the palette forces the RGBA path.
    doc.palette_lock = false;
    doc.set_cel_pixel(layer, 0, 2, 2, Rgba::new(0, 0, 255, 255)).unwrap();
    doc.palette = Palette::from_colors("p", vec![Rgba::new(255, 0, 0, 255)]);
    let (json, _, _, _) = export(&doc, SpritesheetExportOptions::default());
    assert_eq!(json["meta"]["format"], "RGBA8888");
}

#[test]
fn blend_mode_names_cover_every_variant() {
    for (mode, name) in [
        (BlendMode::Normal, "normal"), (BlendMode::Multiply, "multiply"),
        (BlendMode::Screen, "screen"), (BlendMode::Overlay, "overlay"),
        (BlendMode::Darken, "darken"), (BlendMode::Lighten, "lighten"),
        (BlendMode::ColorDodge, "color_dodge"), (BlendMode::ColorBurn, "color_burn"),
        (BlendMode::HardLight, "hard_light"), (BlendMode::SoftLight, "soft_light"),
        (BlendMode::Difference, "difference"), (BlendMode::Exclusion, "exclusion"),
        (BlendMode::Hue, "hsl_hue"), (BlendMode::Saturation, "hsl_saturation"),
        (BlendMode::Color, "hsl_color"), (BlendMode::Luminosity, "hsl_luminosity"),
        (BlendMode::Addition, "addition"), (BlendMode::Subtract, "subtract"),
        (BlendMode::Divide, "divide"),
    ] {
        assert_eq!(blend_mode_name(mode), name);
    }
}

#[test]
fn export_validation_errors() {
    let doc = make_doc();
    let bad = |opts: SpritesheetExportOptions| export_spritesheet(&doc, &opts).unwrap_err();

    assert!(format!("{}", bad(SpritesheetExportOptions { scale: 0, ..Default::default() })).contains("scale"));
    assert!(format!("{}", bad(SpritesheetExportOptions { scale: 33, ..Default::default() })).contains("scale"));
    assert!(format!("{}", bad(SpritesheetExportOptions { layout: AtlasLayout::Rows { columns: 0 }, ..Default::default() })).contains("column"));
    assert!(format!("{}", bad(SpritesheetExportOptions { layout: AtlasLayout::Columns { rows: 0 }, ..Default::default() })).contains("row"));
    assert!(format!("{}", bad(SpritesheetExportOptions { border_padding: u32::MAX, ..Default::default() })).contains("border_padding"));
    assert!(format!("{}", bad(SpritesheetExportOptions { shape_padding: u32::MAX, ..Default::default() })).contains("shape_padding"));
    assert!(format!("{}", bad(SpritesheetExportOptions { inner_padding: u32::MAX, ..Default::default() })).contains("inner_padding"));
    assert!(format!("{}", bad(SpritesheetExportOptions { filename_format: Some("x".repeat(300)), ..Default::default() })).contains("filename_format"));
    assert!(format!("{}", bad(SpritesheetExportOptions { frames: Some(vec![99]), ..Default::default() })).contains("frame"));
    assert!(format!("{}", bad(SpritesheetExportOptions { frames: Some(vec![]), ..Default::default() })).contains("No frames"));
    assert!(format!("{}", bad(SpritesheetExportOptions { tag_id: Some(999), ..Default::default() })).contains("Tag"));
    assert!(format!("{}", bad(SpritesheetExportOptions { layers: Some(vec![999]), ..Default::default() })).to_lowercase().contains("layer"));
    let walk_id = doc.tags().iter().find(|t| t.name == "walk").unwrap().id;
    assert!(format!("{}", bad(SpritesheetExportOptions { tag_id: Some(walk_id), frames: Some(vec![2]), ..Default::default() })).contains("Nothing to export"));

    // A name longer than the limit is rejected.
    let mut long_doc = Document::new("A".repeat(900), 4, 4, ColorMode::Rgba).unwrap();
    long_doc.add_frame(100).unwrap();
    let err = export_spritesheet(&long_doc, &SpritesheetExportOptions {
        filename_format: Some("{title}{title}".into()),
        ..Default::default()
    })
    .unwrap_err();
    assert!(format!("{err}").contains("names may be at most"), "{err}");
}

#[test]
fn export_pixel_limit_is_enforced() {
    let mut doc = Document::new("Huge", 1024, 1024, ColorMode::Rgba).unwrap();
    for _ in 0..511 {
        doc.add_frame(100).unwrap();
    }
    let err = export_spritesheet(&doc, &SpritesheetExportOptions { trim: true, ..Default::default() }).unwrap_err();
    assert!(format!("{err}").to_lowercase().contains("limit") || format!("{err}").contains("512"), "{err}");
}

#[test]
fn shown_layers_and_export_view_rules() {
    let doc = make_doc();
    let layer_id = |name: &str| -> LayerId { doc.layers().iter().find(|l| l.name == name).unwrap().id };
    let err = shown_layers(&doc, Some(&[99999])).unwrap_err();
    assert!(format!("{err}").to_lowercase().contains("layer"));
    let all_shown = shown_layers(&doc, None).unwrap();
    assert_eq!(all_shown.len(), doc.layers().len());
    let child = layer_id("child");
    let group = layer_id("grp");
    let shown = shown_layers(&doc, Some(&[child])).unwrap();
    let group_pos = doc.layers().iter().position(|l| l.id == group).unwrap();
    let child_pos = doc.layers().iter().position(|l| l.id == child).unwrap();
    assert!(shown[group_pos] && shown[child_pos]);
    let view = export_view(&doc, None).unwrap();
    // Reference layers are listed but hidden in the view.
    let ref_pos = doc.layers().iter().position(|l| l.name == "ref").unwrap();
    assert!(!view.layers()[ref_pos].visible);
}
