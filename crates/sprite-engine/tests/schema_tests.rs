//! The committed JSON Schema, its descriptions, the documented examples, and the parse functions
//! that turn agent JSON into engine inputs with helpful errors.

use serde_json::Value;
use sprite_engine::{
    error::ErrorCode,
    export::ExportOptions,
    read::ReadRequest,
    render::PreviewOptions,
    schema::{engine_schema, engine_schema_json, parse_input, parse_ops, DEFINITIONS},
    session::{CreateSpec, ImportSpec, Session},
};
use std::path::{Path, PathBuf};

fn committed_schema_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/engine.schema.json")
}

fn schema_value() -> Value {
    serde_json::to_value(engine_schema()).unwrap()
}

fn examples() -> Vec<(PathBuf, Value)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/examples");
    let mut out: Vec<(PathBuf, Value)> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            let value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            (p, value)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn committed_schema_is_current() {
    let committed = std::fs::read_to_string(committed_schema_path()).unwrap_or_default();
    assert!(
        committed == engine_schema_json(),
        "schema/engine.schema.json is stale; run `cargo run -p sprite-engine --bin gen_schema > schema/engine.schema.json`"
    );
}

#[test]
fn schema_has_the_documented_definitions() {
    let schema = schema_value();
    let defs = schema["definitions"].as_object().unwrap();
    for name in [
        "Op",
        "CreateSpec",
        "ImportSpec",
        "PreviewOptions",
        "ReadRequest",
        "ExportOptions",
        "EngineError",
        "SpriteSummary",
    ] {
        assert!(defs.contains_key(name), "missing definition {name}");
        assert!(DEFINITIONS.contains(&name), "{name} is not listed in DEFINITIONS");
    }
    for name in DEFINITIONS {
        assert!(defs.contains_key(*name), "DEFINITIONS lists {name} but the schema lacks it");
    }
    // Two Rust types with one name would get a numbered definition such as `Bounds2`.
    for name in defs.keys() {
        assert!(!name.ends_with(|c: char| c.is_ascii_digit()), "ambiguous definition name {name}");
    }
}

#[test]
fn every_op_variant_has_description() {
    let schema = schema_value();
    let variants = schema["definitions"]["Op"]["oneOf"].as_array().unwrap();
    assert_eq!(variants.len(), 62);
    for v in variants {
        let name = &v["properties"]["op"]["enum"][0];
        let desc = v["description"].as_str().unwrap_or_default();
        assert!(desc.len() > 10, "op {name} has no description");
        for (field, prop) in v["properties"].as_object().unwrap() {
            if field != "op" {
                assert!(prop["description"].is_string(), "op {name} field {field} has no description");
            }
        }
    }
}

/// Every definition, every field, and every variant carries a description, so an agent reading
/// the schema cold learns what each value means.
#[test]
fn every_definition_field_and_variant_has_description() {
    let schema = schema_value();
    let mut missing = Vec::new();
    for (name, def) in schema["definitions"].as_object().unwrap() {
        if !def["description"].is_string() {
            missing.push(name.to_string());
        }
        if def["enum"].as_array().is_some_and(|e| e.len() > 1) {
            missing.push(format!("{name} variants (bare enum list)"));
        }
        for list in ["oneOf", "anyOf"] {
            for (i, variant) in def[list].as_array().into_iter().flatten().enumerate() {
                if !variant["description"].is_string() {
                    missing.push(format!("{name} {list}[{i}]"));
                }
                // An externally tagged variant `{ "rect": {...} }` is described on the outer
                // object; its fields are one level down.
                let props = variant["properties"].as_object();
                match props.filter(|p| p.len() == 1 && variant["required"].as_array().is_some_and(|r| r.len() == 1)) {
                    Some(wrapper) if variant["properties"].get("op").is_none() => {
                        let (key, inner) = wrapper.iter().next().unwrap();
                        check_properties(&format!("{name} {list}[{i}].{key}"), inner, &mut missing);
                    }
                    _ => check_properties(&format!("{name} {list}[{i}]"), variant, &mut missing),
                }
            }
        }
        check_properties(name, def, &mut missing);
    }
    assert!(missing.is_empty(), "missing descriptions: {missing:#?}");
}

fn check_properties(owner: &str, schema: &Value, missing: &mut Vec<String>) {
    for (field, prop) in schema["properties"].as_object().into_iter().flatten() {
        if field == "op" || field == "kind" && prop.get("enum").is_some() {
            continue;
        }
        if !prop["description"].is_string() {
            missing.push(format!("{owner}.{field}"));
        }
    }
}

#[test]
fn frame_sel_all_is_only_the_keyword() {
    let schema = schema_value();
    let variants = schema["definitions"]["FrameSel"]["anyOf"].as_array().unwrap();
    let strings: Vec<&Value> = variants.iter().filter(|v| v["type"] == "string").collect();
    assert_eq!(strings.len(), 1);
    assert_eq!(strings[0]["enum"], serde_json::json!(["all"]));
}

#[test]
fn integer_fields_carry_their_ranges() {
    let schema = schema_value();
    let set_layer = schema["definitions"]["Op"]["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["properties"]["op"]["enum"][0] == "set_layer")
        .unwrap();
    let opacity = &set_layer["properties"]["opacity"];
    assert_eq!(opacity["minimum"], 0.0);
    assert_eq!(opacity["maximum"], 255.0);
    assert!(opacity.get("format").is_none(), "non-standard formats break strict validators");
    assert!(!engine_schema_json().contains("\"format\": \""), "no non-standard formats anywhere");
}

#[test]
fn descriptions_follow_the_writing_rules() {
    let text = engine_schema_json();
    assert!(!text.contains('\u{2014}'), "no em dashes");
    // Doc comment lines are joined into one paragraph, never hard wrapped.
    let schema = schema_value();
    let mut stack = vec![&schema];
    while let Some(v) = stack.pop() {
        match v {
            Value::Object(map) => {
                if let Some(Value::String(d)) = map.get("description") {
                    assert!(!d.contains('\n'), "hard-wrapped description: {d}");
                }
                stack.extend(map.values());
            }
            Value::Array(list) => stack.extend(list),
            _ => {}
        }
    }
}

struct Validator {
    schemas: boon::Schemas,
    compiler: boon::Compiler,
}

impl Validator {
    fn new() -> Self {
        let mut compiler = boon::Compiler::new();
        compiler.add_resource("file:///engine.schema.json", schema_value()).unwrap();
        Validator { schemas: boon::Schemas::new(), compiler }
    }

    fn check(&mut self, def: &str, instance: &Value) -> Result<(), String> {
        let idx = self
            .compiler
            .compile(&format!("file:///engine.schema.json#/definitions/{def}"), &mut self.schemas)
            .map_err(|e| format!("{e:#}"))?;
        self.schemas.validate(instance, idx).map_err(|e| format!("{e:#}"))
    }
}

/// Every example validates against the schema (what MCP clients see) and parses with the
/// engine's parse functions (what the engine runs). Applying them is covered by
/// `ops_deserialize_from_documented_json`.
#[test]
fn every_example_validates_and_deserializes() {
    let mut v = Validator::new();
    let all = examples();
    assert!(all.len() >= 10);
    for (path, value) in &all {
        let p = path.display();
        for key in value.as_object().unwrap().keys() {
            assert!(
                ["description", "create", "ops", "preview", "read", "export", "import"].contains(&key.as_str()),
                "{p}: unknown key {key}"
            );
        }
        assert!(value["description"].is_string(), "{p}: no description");
        let text = |k: &str| value[k].to_string();
        if value.get("create").is_some() {
            v.check("CreateSpec", &value["create"]).unwrap_or_else(|e| panic!("{p}: {e}"));
            parse_input::<CreateSpec>(&text("create")).unwrap_or_else(|e| panic!("{p}: {e}"));
        }
        if let Some(list) = value["ops"].as_array() {
            for (i, op) in list.iter().enumerate() {
                v.check("Op", op).unwrap_or_else(|e| panic!("{p} op {i}: {e}"));
            }
            assert_eq!(parse_ops(&text("ops")).unwrap_or_else(|e| panic!("{p}: {e}")).len(), list.len());
        }
        if value.get("preview").is_some() {
            v.check("PreviewOptions", &value["preview"]).unwrap_or_else(|e| panic!("{p}: {e}"));
            parse_input::<PreviewOptions>(&text("preview")).unwrap_or_else(|e| panic!("{p}: {e}"));
        }
        if value.get("read").is_some() {
            v.check("ReadRequest", &value["read"]).unwrap_or_else(|e| panic!("{p}: {e}"));
            parse_input::<ReadRequest>(&text("read")).unwrap_or_else(|e| panic!("{p}: {e}"));
        }
        if value.get("export").is_some() {
            v.check("ExportOptions", &value["export"]).unwrap_or_else(|e| panic!("{p}: {e}"));
            parse_input::<ExportOptions>(&text("export")).unwrap_or_else(|e| panic!("{p}: {e}"));
        }
        if value.get("import").is_some() {
            v.check("ImportSpec", &value["import"]).unwrap_or_else(|e| panic!("{p}: {e}"));
            parse_input::<ImportSpec>(&text("import")).unwrap_or_else(|e| panic!("{p}: {e}"));
        }
    }
    for name in ["create_32x32.json", "walk_cycle_ops.json", "select_and_outline.json", "export_sheet.json", "preview_tag_strip.json"] {
        assert!(all.iter().any(|(p, _)| p.ends_with(name)), "missing example {name}");
    }
}

/// The schema rejects what serde rejects, so a client that checks the schema cannot send input the engine refuses.
#[test]
fn schema_rejects_malformed_input() {
    let mut v = Validator::new();
    let bad_ops = [
        serde_json::json!({ "op": "add_frame", "duration": 10 }),
        serde_json::json!({ "op": "no_such_op" }),
        serde_json::json!({ "op": "set_frame_duration", "frames": "most", "duration_ms": 5 }),
        serde_json::json!({ "op": "set_layer", "layer": "a", "opacity": 300 }),
        serde_json::json!({ "op": "pixels", "target": { "layer": true }, "points": [[0, 0]], "color": "#000000" }),
        serde_json::json!({ "op": "rect", "target": { "layer": "a" }, "from": [0, 0], "to": [1, 1], "color": { "idx": 1 } }),
    ];
    for op in bad_ops {
        assert!(v.check("Op", &op).is_err(), "schema accepted {op}");
        assert!(parse_ops(&serde_json::json!([op]).to_string()).is_err(), "engine accepted {op}");
    }
    assert!(v.check("CreateSpec", &serde_json::json!({ "width": 8 })).is_err());
    assert!(v.check("CreateSpec", &serde_json::json!({ "width": 8, "height": 8, "palette": 3 })).is_err());
}

#[test]
fn walk_cycle_example_is_a_real_walk_cycle() {
    let (_, value) = examples().into_iter().find(|(p, _)| p.ends_with("walk_cycle_ops.json")).unwrap();
    let mut s = Session::create(&parse_input::<CreateSpec>(&value["create"].to_string()).unwrap()).unwrap();
    assert_eq!((s.summary().width, s.summary().height), (32, 32));
    let ops = parse_ops(&value["ops"].to_string()).unwrap();
    let grids: Vec<usize> = ops
        .iter()
        .filter_map(|op| match op {
            sprite_engine::Op::PixelsGrid { target, .. } => Some(target.frame),
            _ => None,
        })
        .collect();
    assert_eq!(grids, vec![0, 1, 2, 3], "one pixels_grid per frame");
    assert!(ops.iter().any(|op| matches!(op, sprite_engine::Op::SetFrameDuration { .. })));
    let (result, _) = s.apply(&ops, None).unwrap();
    let summary = result.summary;
    assert_eq!(summary.frames, 4);
    assert!(summary.layers.iter().any(|l| l.name == "hero"), "character on its own layer");
    let tag = summary.tags.iter().find(|t| t.name == "walk").unwrap();
    assert_eq!((tag.from, tag.to), (0, 3));
    // Each frame draws a different pose.
    let frames: Vec<Vec<u8>> = (0..4)
        .map(|f| {
            let req = parse_input::<ReadRequest>(
                &serde_json::json!({ "include": ["pixels"], "pixels": { "target": { "layer": "hero", "frame": f } } }).to_string(),
            )
            .unwrap();
            serde_json::to_vec(&s.read(&req).unwrap().pixels).unwrap()
        })
        .collect();
    for a in 0..4 {
        for b in a + 1..4 {
            assert_ne!(frames[a], frames[b], "frames {a} and {b} are identical");
        }
    }
    // The feet stay on the same row in every frame, so the character walks instead of hopping.
    let lowest_row = |f: usize| {
        let req = parse_input::<ReadRequest>(
            &serde_json::json!({ "include": ["pixels"], "pixels": { "target": { "layer": "hero", "frame": f } } }).to_string(),
        )
        .unwrap();
        let rows = s.read(&req).unwrap().pixels.unwrap().rows.unwrap();
        rows.iter().rposition(|r| r.chars().any(|c| c != '.')).unwrap()
    };
    let feet: Vec<usize> = (0..4).map(lowest_row).collect();
    assert_eq!(feet, vec![26; 4], "feet rows per frame");
}

fn invalid(result: Result<impl std::fmt::Debug, sprite_engine::EngineError>) -> sprite_engine::EngineError {
    let err = result.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput, "{err:?}");
    err
}

#[test]
fn parse_ops_explains_untagged_values_with_their_path() {
    let err = invalid(parse_ops(
        r##"[{ "op": "add_frame" }, { "op": "pixels", "target": { "layer": true }, "points": [[0, 0]], "color": "#000000" }]"##,
    ));
    assert_eq!(err.op_index, Some(1));
    assert!(err.message.contains("target.layer"), "{}", err.message);
    assert!(err.message.contains("pixels"), "{}", err.message);
    assert!(err.message.contains("number id") && err.message.contains("name string"), "{}", err.message);
    assert!(!err.message.contains("untagged"), "{}", err.message);

    let err = invalid(parse_ops(r#"[{ "op": "fill", "target": { "layer": 1 }, "at": [0, 0], "color": { "idx": 2 } }]"#));
    assert_eq!(err.op_index, Some(0));
    assert!(err.message.contains("color"), "{}", err.message);
    for form in ["#rrggbb", "#rrggbbaa", "transparent", "\"index\""] {
        assert!(err.message.contains(form), "{form} missing: {}", err.message);
    }

    let err = invalid(parse_ops(r#"[{ "op": "delete_frame", "frames": { "first": 1 } }]"#));
    assert!(err.message.contains("frames"), "{}", err.message);
    for form in ["list", "\"from\"", "\"tag\"", "\"all\""] {
        assert!(err.message.contains(form), "{form} missing: {}", err.message);
    }

    let err = invalid(parse_ops(
        r##"[{ "op": "pixels", "target": { "layer": 1 }, "points": [[0, 0]], "color": "#000000", "ink": { "shading": { "ramp": ["#000000", 7], "direction": "lighten" } } }]"##,
    ));
    assert!(err.message.contains("ink.shading.ramp[1]"), "{}", err.message);

    // `null` in an optional field is valid, so only the real mistake is named.
    let err = invalid(parse_ops(r#"[{ "op": "move_layer", "layer": true, "parent": null, "index": 0 }]"#));
    assert!(err.message.contains("invalid value at layer:"), "{}", err.message);
}

#[test]
fn parse_ops_names_the_field_of_plain_type_errors() {
    let grid = r##"[{ "op": "pixels_grid", "target": { "layer": 1 }, "x": "five", "y": 0, "rows": ["#"], "legend": { "#": "#000000" } }]"##;
    let err = invalid(parse_ops(grid));
    assert_eq!(err.op_index, Some(0));
    // The message says what JSON the field takes and what it got, with no Rust type names.
    assert!(err.message.contains("x must be integer, got \"five\""), "{}", err.message);
    assert!(!err.message.contains("i32"), "{}", err.message);

    let err = invalid(parse_ops(r##"[{ "op": "add_frame" }, { "op": "line", "target": { "layer": 1, "frame": "first" }, "from": [0, 0], "to": [1, 1], "color": "#000000" }]"##));
    assert_eq!(err.op_index, Some(1));
    assert!(err.message.contains("target.frame must be integer, got \"first\""), "{}", err.message);

    let err = invalid(parse_ops(r#"[{ "op": "set_layer", "layer": 1, "opacity": 300 }]"#));
    assert!(err.message.contains("opacity must be integer 0..=255, got 300"), "{}", err.message);

    let err = invalid(parse_ops(r##"[{ "op": "polygon", "target": { "layer": 1 }, "points": [[0, 0], [1, true]], "color": "#000000" }]"##));
    assert!(err.message.contains("points[1][1] must be integer, got true"), "{}", err.message);

    let err = invalid(parse_ops(r#"[{ "op": "select", "shape": { "rect": { "x": 0, "y": 0, "w": "four", "h": 4 } } }]"#));
    assert!(err.message.contains("shape.rect.w must be integer"), "{}", err.message);
}

#[test]
fn schema_carries_documented_ranges_and_color_pattern() {
    let mut v = Validator::new();
    let ok = |v: &mut Validator, def: &str, x: Value| v.check(def, &x).is_ok();
    assert!(!ok(&mut v, "Op", serde_json::json!({ "op": "set_frame_duration", "frames": 0, "duration_ms": 0 })));
    assert!(ok(&mut v, "Op", serde_json::json!({ "op": "set_frame_duration", "frames": 0, "duration_ms": 65535 })));
    assert!(!ok(&mut v, "CreateSpec", serde_json::json!({ "width": 0, "height": 8 })));
    assert!(!ok(&mut v, "CreateSpec", serde_json::json!({ "width": 1025, "height": 8 })));
    assert!(ok(&mut v, "CreateSpec", serde_json::json!({ "width": 1024, "height": 1 })));
    assert!(!ok(&mut v, "BrushSpec", serde_json::json!({ "size": 65 })));
    assert!(!ok(&mut v, "ExportOptions", serde_json::json!({ "format": "png", "scale": 17 })));
    assert!(!ok(&mut v, "PreviewOptions", serde_json::json!({ "scale": 0 })));
    assert!(ok(&mut v, "PreviewOptions", serde_json::json!({ "scale": 20 })));
    for json in [serde_json::json!("array"), serde_json::json!("none"), serde_json::json!(false)] {
        assert!(ok(&mut v, "ExportOptions", serde_json::json!({ "format": "sheet", "sheet": { "json": json } })), "{json}");
    }
    for good in ["#abc", "#A1B2C3", "#a1b2c3d4", "transparent", "Transparent"] {
        assert!(ok(&mut v, "ColorRef", Value::from(good)), "{good}");
    }
    for bad in ["red", "#12", "#gggggg", "abc", "#1234567"] {
        assert!(!ok(&mut v, "ColorRef", Value::from(bad)), "{bad}");
    }
}

#[test]
fn parse_ops_reports_other_mistakes_with_the_op() {
    let err = invalid(parse_ops(r#"[{ "op": "add_frame", "duration": 10 }]"#));
    assert_eq!(err.op_index, Some(0));
    assert!(err.message.contains("add_frame") && err.message.contains("duration"), "{}", err.message);

    let err = invalid(parse_ops(r#"[{ "op": "add_frame" }, { "op": "paint" }]"#));
    assert_eq!(err.op_index, Some(1));
    assert!(err.message.contains("paint") && err.message.contains("add_layer"), "{}", err.message);

    let err = invalid(parse_ops(r#"[{ "name": "x" }]"#));
    assert!(err.message.contains("op"), "{}", err.message);

    let err = invalid(parse_ops(r#"{ "op": "add_frame" }"#));
    assert!(err.message.contains("array"), "{}", err.message);
    assert_eq!(err.op_index, None);

    invalid(parse_ops("[{ not json"));
    assert_eq!(parse_ops("[]").unwrap().len(), 0);
}

#[test]
fn parse_input_explains_untagged_values_with_their_path() {
    let err = invalid(parse_input::<CreateSpec>(r#"{ "width": 8, "height": 8, "palette": 3 }"#));
    assert!(err.message.contains("palette"), "{}", err.message);
    assert!(err.message.contains("preset") && err.message.contains("hex"), "{}", err.message);
    assert_eq!(err.op_index, None);

    let err = invalid(parse_input::<PreviewOptions>(r#"{ "layers": ["a", false] }"#));
    assert!(err.message.contains("layers[1]"), "{}", err.message);
    assert!(err.message.contains("number id"), "{}", err.message);

    let err = invalid(parse_input::<ExportOptions>(r#"{ "format": "png", "frames": [0, "x"] }"#));
    assert!(err.message.contains("frames"), "{}", err.message);

    let err = invalid(parse_input::<CreateSpec>(r#"{ "width": 8, "height": 8, "colour_mode": "rgba" }"#));
    assert!(err.message.contains("colour_mode"), "{}", err.message);

    let err = invalid(parse_input::<CreateSpec>(r#"{ "width": 8 }"#));
    assert!(err.message.contains("height"), "{}", err.message);
}


#[test]
fn other_spellings_of_a_target_and_a_box_mean_the_same() {
    let parse = |v: Value| parse_ops(&Value::Array(vec![v]).to_string());
    let same = |a: Value, b: Value| assert_eq!(parse(a.clone()).unwrap_or_else(|e| panic!("{a}: {e:?}")), parse(b).unwrap());
    use serde_json::json;
    let rect = json!({ "op": "rect", "target": { "layer": "a", "frame": 2 }, "from": [1, 2], "to": [4, 6], "color": "#ff0000" });
    same(json!({ "op": "rect", "layer": "a", "frame": 2, "x": 1, "y": 2, "w": 4, "h": 5, "color": "#ff0000" }), rect.clone());
    same(json!({ "op": "rect", "target": { "layer": "a", "frame": 2 }, "x": 1, "y": 2, "width": 4, "height": 5, "color": "#ff0000" }), rect);
    same(
        json!({ "op": "ellipse", "target": "a", "x": -1, "y": 0, "w": 1, "h": 1, "color": "#ff0000" }),
        json!({ "op": "ellipse", "target": { "layer": "a" }, "from": [-1, 0], "to": [-1, 0], "color": "#ff0000" }),
    );
    // An op's own `frames` is not taken for the target's.
    same(
        json!({ "op": "shade", "layer": "a", "frames": [0, 1] }),
        json!({ "op": "shade", "target": { "layer": "a" }, "frames": [0, 1] }),
    );
    // text has its own x and y.
    same(
        json!({ "op": "text", "layer": "a", "x": 1, "y": 2, "text": "A", "color": "#ff0000" }),
        json!({ "op": "text", "target": { "layer": "a" }, "x": 1, "y": 2, "text": "A", "color": "#ff0000" }),
    );
    // Both spellings at once, an empty box, or a missing side is still an error.
    for bad in [
        json!({ "op": "rect", "layer": "a", "from": [0, 0], "to": [1, 1], "x": 0, "y": 0, "w": 2, "h": 2, "color": "#ff0000" }),
        json!({ "op": "rect", "layer": "a", "target": { "layer": "b" }, "from": [0, 0], "to": [1, 1], "color": "#ff0000" }),
        json!({ "op": "rect", "layer": "a", "x": 0, "y": 0, "w": 0, "h": 2, "color": "#ff0000" }),
        json!({ "op": "rect", "layer": "a", "x": 0, "y": 0, "w": 2, "color": "#ff0000" }),
        json!({ "op": "rect", "layer": "a", "x": 0, "y": 0, "w": 2, "width": 3, "h": 2, "color": "#ff0000" }),
    ] {
        assert_eq!(parse(bad.clone()).unwrap_err().code, ErrorCode::InvalidInput, "{bad}");
    }
    // The real mistake is named, not the spelling.
    let err = parse(json!({ "op": "rect", "layer": "a", "x": 0, "y": 0, "w": 2, "h": 2, "color": 5 })).unwrap_err();
    assert!(err.message.contains("color") && !err.message.contains("unknown field"), "{}", err.message);
}

#[test]
fn every_synonym_belongs_to_a_real_op() {
    let schema = schema_value();
    let names: Vec<&str> =
        schema["definitions"]["Op"]["oneOf"].as_array().unwrap().iter().filter_map(|v| v["properties"]["op"]["enum"][0].as_str()).collect();
    for (op, _) in sprite_engine::schema::OP_SYNONYMS {
        assert!(names.contains(op), "{op}");
    }
}
