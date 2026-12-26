//! The engine's JSON Schema and the functions that parse agent JSON into engine inputs.
//!
//! `schema/engine.schema.json` at the repository root is generated from [`engine_schema_json`]
//! by `cargo run -p sprite-engine --bin gen_schema > schema/engine.schema.json`, and a test fails
//! when the committed file is stale. `sprite-mcp` builds its tool input schemas and op
//! descriptions from it.
//!
//! [`parse_ops`] and [`parse_input`] turn JSON text into engine inputs. Their errors are
//! `invalid_input` and name the failing field and the accepted forms, which plain serde errors
//! for values like `"layer"` or `"color"` (that take several shapes) do not.

use crate::{
    error::EngineError,
    export::ExportOptions,
    ops::Op,
    read::{ReadRequest, ReadResult},
    refs::{ColorRef, FrameSel, LayerRef},
    render::{PreviewOptions, RenderedImage},
    session::{ApplyResult, CreateSpec, ImportSpec, PaletteFileFormat, PasteSpec, PaletteSpec, SpriteSummary},
};
use schemars::{
    gen::{SchemaGenerator, SchemaSettings},
    schema::{InstanceType, Metadata, RootSchema, Schema, SchemaObject, SingleOrVec},
    visit::{visit_schema_object, Visitor},
};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::Value;
use std::sync::OnceLock;

/// The top-level definitions of the schema, inputs first, then outputs.
pub const DEFINITIONS: &[&str] = &[
    "Op",
    "CreateSpec",
    "ImportSpec",
    "PasteSpec",
    "PreviewOptions",
    "ReadRequest",
    "ExportOptions",
    "PaletteFileFormat",
    "ApplyResult",
    "SpriteSummary",
    "ReadResult",
    "RenderedImage",
    "EngineError",
];

const ROOT_DESCRIPTION: &str = "Inputs and outputs of the headless sprite engine. An edit is a JSON array of `Op` objects, each naming its operation in `\"op\"`; the batch applies atomically and returns an `ApplyResult`. A new sprite takes a `CreateSpec`, an imported file an `ImportSpec`, a preview image `PreviewOptions`, a read `ReadRequest` (returns `ReadResult`), and an export `ExportOptions`. Failures are `EngineError` objects `{ code, message, op_index?, details? }`. Unknown fields are rejected everywhere. Frame indexes start at 0, pixel coordinates are `[x, y]` with (0, 0) at the top left, and colors are `\"#rrggbb\"`, `\"#rrggbbaa\"`, `\"transparent\"`, or a palette entry `{ \"index\": n }`.";

/// The schema for `FrameSel::All`: only the string `"all"`.
pub(crate) fn all_keyword_schema(_: &mut SchemaGenerator) -> Schema {
    Schema::Object(SchemaObject {
        instance_type: Some(SingleOrVec::Single(Box::new(InstanceType::String))),
        enum_values: Some(vec![Value::from("all")]),
        ..Default::default()
    })
}

/// Replaces schemars' numeric formats (such as `uint8`), which strict validators reject as
/// unknown, with explicit bounds: `minimum` and `maximum` for 8 and 16 bit integers, `minimum`
/// 0 for wider unsigned ones (their documented ranges are far smaller than the type's).
struct NumericBounds;

impl Visitor for NumericBounds {
    fn visit_schema_object(&mut self, schema: &mut SchemaObject) {
        let range: Option<(f64, Option<f64>)> = match schema.format.as_deref() {
            Some("uint8") => Some((0.0, Some(f64::from(u8::MAX)))),
            Some("int8") => Some((f64::from(i8::MIN), Some(f64::from(i8::MAX)))),
            Some("uint16") => Some((0.0, Some(f64::from(u16::MAX)))),
            Some("int16") => Some((f64::from(i16::MIN), Some(f64::from(i16::MAX)))),
            Some("uint32" | "uint" | "uint64") => Some((0.0, None)),
            _ => None,
        };
        if let Some((min, max)) = range {
            let number = schema.number();
            number.minimum.get_or_insert(min);
            if let Some(max) = max {
                number.maximum.get_or_insert(max);
            }
        }
        if matches!(
            schema.format.as_deref(),
            Some("uint8" | "int8" | "uint16" | "int16" | "uint32" | "int32" | "uint" | "uint64" | "int" | "int64" | "float" | "double")
        ) {
            schema.format = None;
        }
        visit_schema_object(self, schema);
    }
}

/// The engine's JSON Schema (draft-07) with every input and output type under `definitions`.
pub fn engine_schema() -> RootSchema {
    let mut gen = SchemaSettings::draft07().into_generator();
    gen.subschema_for::<Op>();
    gen.subschema_for::<CreateSpec>();
    gen.subschema_for::<ImportSpec>();
    gen.subschema_for::<PasteSpec>();
    gen.subschema_for::<PreviewOptions>();
    gen.subschema_for::<ReadRequest>();
    gen.subschema_for::<ExportOptions>();
    gen.subschema_for::<PaletteFileFormat>();
    gen.subschema_for::<ApplyResult>();
    gen.subschema_for::<SpriteSummary>();
    gen.subschema_for::<ReadResult>();
    gen.subschema_for::<RenderedImage>();
    gen.subschema_for::<EngineError>();
    let mut root = RootSchema {
        meta_schema: gen.settings().meta_schema.clone(),
        schema: SchemaObject {
            metadata: Some(Box::new(Metadata {
                title: Some("Sprite engine".into()),
                description: Some(ROOT_DESCRIPTION.into()),
                ..Default::default()
            })),
            ..Default::default()
        },
        definitions: gen.take_definitions(),
    };
    NumericBounds.visit_root_schema(&mut root);
    root
}

/// [`engine_schema`] as pretty-printed JSON with a trailing newline, exactly as committed in
/// `schema/engine.schema.json`.
pub fn engine_schema_json() -> String {
    let mut text = serde_json::to_string_pretty(&engine_schema()).unwrap_or_default();
    text.push('\n');
    text
}

fn cached_schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::to_value(engine_schema()).unwrap_or(Value::Null))
}

/// The accepted forms of a value that can take several shapes, by its type name.
fn accepted_forms(type_name: &str) -> Option<&'static str> {
    Some(match type_name {
        "LayerRef" => "a layer is a number id (such as 3) or an exact layer name string (such as \"body\")",
        "ColorRef" => "a color is \"#rgb\", \"#rrggbb\", \"#rrggbbaa\", \"transparent\", or a palette entry {\"index\": n} with n from 0 to 255",
        "FrameSel" => "frames are a frame index (such as 2), a list of indexes (such as [0, 2]), a range {\"from\": 0, \"to\": 3}, a tag {\"tag\": \"walk\"}, or \"all\"",
        "PaletteSpec" => "a palette is a preset name string (such as \"pico-8\") or a list of 1 to 256 hex color strings (such as [\"#000000\", \"#ffffff\"])",
        _ => return None,
    })
}

/// Whether `value` deserializes as the multi-shape type named `type_name`.
fn matches_type(type_name: &str, value: &Value) -> bool {
    fn ok<T: DeserializeOwned>(value: &Value) -> bool {
        T::deserialize(value).is_ok()
    }
    match type_name {
        "LayerRef" => ok::<LayerRef>(value),
        "ColorRef" => ok::<ColorRef>(value),
        "FrameSel" => ok::<FrameSel>(value),
        "PaletteSpec" => ok::<PaletteSpec>(value),
        _ => true,
    }
}

/// The multi-shape type named in a serde "did not match any variant of untagged enum X" error.
fn untagged_type(message: &str) -> Option<&str> {
    let rest = message.split("untagged enum ").nth(1)?;
    let name = rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next()?;
    accepted_forms(name).map(|_| name)
}

/// Walks `value` alongside `schema`, collecting the paths where a value that should be the
/// definition `type_name` does not parse as it. Used for operations, whose internal `"op"` tag
/// hides field paths from serde.
fn find_bad_values(schema: &Value, value: &Value, type_name: &str, path: &str, depth: usize, out: &mut Vec<String>) {
    if depth > 32 || out.len() >= 8 {
        return;
    }
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        let name = reference.trim_start_matches("#/definitions/");
        if name == type_name {
            if !matches_type(type_name, value) && !out.iter().any(|p| p == path) {
                out.push(path.to_owned());
            }
        } else if let Some(def) = cached_schema()["definitions"].get(name) {
            find_bad_values(def, value, type_name, path, depth + 1, out);
        }
        return;
    }
    for list in ["allOf", "anyOf", "oneOf"] {
        let subs = schema.get(list).and_then(Value::as_array);
        // `null` for an optional field is valid, so it is never the bad value.
        if list != "allOf" && value.is_null() && subs.into_iter().flatten().any(|s| s["type"] == "null") {
            return;
        }
        for sub in subs.into_iter().flatten() {
            find_bad_values(sub, value, type_name, path, depth + 1, out);
        }
    }
    let join = |key: &str| if path.is_empty() { key.to_owned() } else { format!("{path}.{key}") };
    if let Value::Object(fields) = value {
        let props = schema.get("properties").and_then(Value::as_object);
        for (key, field) in fields {
            match props.and_then(|p| p.get(key)) {
                Some(sub) => find_bad_values(sub, field, type_name, &join(key), depth + 1, out),
                None => {
                    if let Some(extra) = schema.get("additionalProperties").filter(|s| s.is_object()) {
                        find_bad_values(extra, field, type_name, &join(key), depth + 1, out);
                    }
                }
            }
        }
    }
    if let (Value::Array(items), Some(item_schema)) = (value, schema.get("items")) {
        for (i, item) in items.iter().enumerate() {
            let sub = match item_schema {
                Value::Array(tuple) => match tuple.get(i) {
                    Some(s) => s,
                    None => continue,
                },
                s => s,
            };
            find_bad_values(sub, item, type_name, &format!("{path}[{i}]"), depth + 1, out);
        }
    }
}

/// Resolves a `$ref` to its definition, or returns the schema itself.
fn resolve_ref(schema: &Value) -> &Value {
    match schema.get("$ref").and_then(Value::as_str) {
        Some(r) => cached_schema()["definitions"]
            .get(r.trim_start_matches("#/definitions/"))
            .unwrap_or(&Value::Null),
        None => schema,
    }
}

/// Whether `value` has a JSON type (and, for numbers, a range) that `schema` allows at its own
/// level, without looking inside objects or arrays.
fn shape_ok(schema: &Value, value: &Value, depth: usize) -> bool {
    if depth > 32 {
        return true;
    }
    let schema = resolve_ref(schema);
    for list in ["anyOf", "oneOf"] {
        if let Some(alts) = schema.get(list).and_then(Value::as_array) {
            if !alts.iter().any(|a| shape_ok(a, value, depth + 1)) {
                return false;
            }
        }
    }
    if let Some(all) = schema.get("allOf").and_then(Value::as_array) {
        if !all.iter().all(|a| shape_ok(a, value, depth + 1)) {
            return false;
        }
    }
    let type_matches = |t: &str| match t {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        _ => true,
    };
    let typed = match schema.get("type") {
        Some(Value::String(t)) => type_matches(t),
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).any(type_matches),
        _ => true,
    };
    if !typed {
        return false;
    }
    if let Some(n) = value.as_f64() {
        if schema.get("minimum").and_then(Value::as_f64).is_some_and(|m| n < m)
            || schema.get("maximum").and_then(Value::as_f64).is_some_and(|m| n > m)
        {
            return false;
        }
    }
    if let (Some(allowed), false) = (schema.get("enum").and_then(Value::as_array), value.is_null()) {
        if !allowed.contains(value) {
            return false;
        }
    }
    true
}

/// Walks `value` alongside `schema`, collecting the paths of values whose JSON type or range the
/// schema does not allow (such as a string where a number belongs). Used to name the field in
/// plain serde errors inside operations.
fn find_mismatches(schema: &Value, value: &Value, path: &str, depth: usize, out: &mut Vec<(String, String)>) {
    if depth > 32 || out.len() >= 8 {
        return;
    }
    if !shape_ok(schema, value, 0) {
        if !path.is_empty() && !out.iter().any(|(p, _)| p == path) {
            let mut got = value.to_string();
            if got.len() > 40 {
                let cut = (0..=40).rev().find(|&i| got.is_char_boundary(i)).unwrap_or(0);
                got.truncate(cut);
                got.push_str("...");
            }
            out.push((path.to_owned(), format!("{path} must be {}, got {got}", expected_form(schema, 0))));
        }
        return;
    }
    let schema = resolve_ref(schema);
    for list in ["allOf", "anyOf", "oneOf"] {
        for sub in schema.get(list).and_then(Value::as_array).into_iter().flatten() {
            // Only look inside alternatives this value could be.
            if list == "allOf" || shape_ok(sub, value, 0) {
                find_mismatches(sub, value, path, depth + 1, out);
            }
        }
    }
    let join = |key: &str| if path.is_empty() { key.to_owned() } else { format!("{path}.{key}") };
    if let Value::Object(fields) = value {
        let props = schema.get("properties").and_then(Value::as_object);
        for (key, field) in fields {
            let sub = props
                .and_then(|p| p.get(key))
                .or_else(|| schema.get("additionalProperties").filter(|s| s.is_object()));
            if let Some(sub) = sub {
                find_mismatches(sub, field, &join(key), depth + 1, out);
            }
        }
    }
    if let (Value::Array(items), Some(item_schema)) = (value, schema.get("items")) {
        for (i, item) in items.iter().enumerate() {
            let sub = match item_schema {
                Value::Array(tuple) => match tuple.get(i) {
                    Some(s) => s,
                    None => continue,
                },
                s => s,
            };
            find_mismatches(sub, item, &format!("{path}[{i}]"), depth + 1, out);
        }
    }
}

/// The JSON a schema accepts, in a few words: `"square" | "round"`, `integer 1..=64`,
/// `{ "size": integer 1..=64, "shape"?: ... }`. Nested objects past the first level are `{...}`.
fn expected_form(schema: &Value, depth: usize) -> String {
    let schema = resolve_ref(schema);
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        return values.iter().map(Value::to_string).collect::<Vec<_>>().join(" | ");
    }
    for list in ["oneOf", "anyOf"] {
        if let Some(alts) = schema.get(list).and_then(Value::as_array) {
            let mut forms: Vec<String> = Vec::new();
            for alt in alts.iter().filter(|a| a["type"] != "null") {
                let form = expected_form(alt, depth);
                if !forms.contains(&form) {
                    forms.push(form);
                }
            }
            let all_enums = alts.iter().all(|a| resolve_ref(a).get("enum").is_some() || a["type"] == "null");
            return forms.join(if all_enums { " | " } else { " or " });
        }
    }
    if let Some([one]) = schema.get("allOf").and_then(Value::as_array).map(Vec::as_slice) {
        return expected_form(one, depth);
    }
    let kind = match schema.get("type") {
        Some(Value::String(t)) => t.as_str(),
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).find(|t| *t != "null").unwrap_or("value"),
        _ => "value",
    };
    match kind {
        "integer" | "number" => {
            let bound = |key: &str| schema.get(key).and_then(Value::as_f64).map(|n| format!("{n}"));
            match (bound("minimum"), bound("maximum")) {
                (Some(lo), Some(hi)) => format!("{kind} {lo}..={hi}"),
                (Some(lo), None) if lo != "0" => format!("{kind} >= {lo}"),
                _ => kind.to_owned(),
            }
        }
        "string" => "a string".to_owned(),
        "boolean" => "true or false".to_owned(),
        "array" => match schema.get("items") {
            Some(Value::Array(tuple)) if depth < 2 => {
                format!("[{}]", tuple.iter().map(|t| expected_form(t, depth + 1)).collect::<Vec<_>>().join(", "))
            }
            Some(item) if item.is_object() && depth < 2 => {
                let form = expected_form(item, depth + 1);
                // A fixed-length list, such as a point.
                match (schema.get("minItems").and_then(Value::as_u64), schema.get("maxItems").and_then(Value::as_u64)) {
                    (Some(min), Some(max)) if min == max && (1..=4).contains(&min) => format!("[{}]", vec![form; min as usize].join(", ")),
                    _ => format!("[{form}, ...]"),
                }
            }
            _ => "[...]".to_owned(),
        },
        "object" => {
            let Some(props) = schema.get("properties").and_then(Value::as_object).filter(|_| depth < 1) else {
                return "{...}".to_owned();
            };
            let required: Vec<&str> = schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            let fields: Vec<String> = props
                .iter()
                .map(|(k, v)| format!("\"{k}\"{}: {}", if required.contains(&k.as_str()) { "" } else { "?" }, expected_form(v, depth + 1)))
                .collect();
            format!("{{ {} }}", fields.join(", "))
        }
        _ => "a value".to_owned(),
    }
}

/// The schema of the operation named `name`, from the `Op` definition.
fn op_variant_schema(name: &str) -> Option<&'static Value> {
    cached_schema()["definitions"]["Op"]["oneOf"]
        .as_array()?
        .iter()
        .find(|v| v["properties"]["op"]["enum"][0] == name)
}

/// Removes serde_json's " at line N column M" suffix, which points into the caller's text rather
/// than at a field.
fn strip_position(message: &str) -> &str {
    match message.rfind(" at line ") {
        Some(i) if message[i..].contains(" column ") => &message[..i],
        _ => message,
    }
}

/// Parses a JSON array of operations. Failures are `invalid_input` with `op_index` set to the
/// failing operation and a message naming the operation, the field, and the accepted forms.
pub fn parse_ops(json: &str) -> Result<Vec<Op>, EngineError> {
    let value: Value = serde_json::from_str(json)
        .map_err(|e| EngineError::invalid(format!("Operations are not valid JSON: {e}")))?;
    let Value::Array(list) = value else {
        return Err(EngineError::invalid(
            "Operations must be a JSON array of operation objects, such as [{\"op\": \"add_frame\"}]",
        ));
    };
    list.iter()
        .enumerate()
        .map(|(i, item)| {
            Op::deserialize(item).or_else(|_| {
                // Other ways to write the same thing are taken as meant, and so are common slips.
                let item = &with_aliases(item);
                Op::deserialize(item).or_else(|e| {
                    repaired(item)
                        .and_then(|fixed| Op::deserialize(&with_aliases(&fixed)).ok())
                        .ok_or_else(|| op_error(i, item, &e.to_string()))
                })
            })
        })
        .collect()
}

/// `item` with the accepted alternative spellings written the schema's way: `layer`, `frame`, and
/// `frames` beside an operation's other fields in place of `target`, a layer alone as `target`,
/// and `x`, `y`, `w`, `h` (or `width`, `height`) in place of `from` and `to` on `rect` and
/// `ellipse`. Anything ambiguous, such as both spellings at once, is left for the error to name.
fn with_aliases(item: &Value) -> Value {
    let mut out = item.clone();
    let Some(obj) = out.as_object_mut() else { return out };
    let Some(name) = obj.get("op").and_then(Value::as_str).map(str::to_owned) else { return out };
    let Some(props) = op_variant_schema(&name).map(|s| &s["properties"]) else { return out };

    if props.get("target").is_some() {
        if let Some(layer @ (Value::String(_) | Value::Number(_))) = obj.get("target").cloned() {
            obj.insert("target".into(), serde_json::json!({ "layer": layer }));
        }
        if props.get("layer").is_none() && obj.contains_key("layer") && !obj.contains_key("target") {
            let mut target = serde_json::Map::new();
            for key in ["layer", "frame", "frames"] {
                // Some operations have their own `frames`, which stays where it is.
                if props.get(key).is_none() {
                    if let Some(v) = obj.remove(key) {
                        target.insert(key.into(), v);
                    }
                }
            }
            obj.insert("target".into(), Value::Object(target));
        }
    }

    if matches!(name.as_str(), "rect" | "ellipse") && !obj.contains_key("from") && !obj.contains_key("to") {
        let int = |keys: &[&str]| {
            let mut given = keys.iter().filter_map(|k| obj.get(*k));
            let value = given.next().and_then(Value::as_i64);
            if given.next().is_some() { None } else { value }
        };
        let size = (int(&["w", "width"]), int(&["h", "height"]));
        if let (Some(x), Some(y), (Some(w), Some(h))) = (int(&["x"]), int(&["y"]), size) {
            let corner = (x.checked_add(w - 1), y.checked_add(h - 1));
            if let (true, (Some(x1), Some(y1))) = (w >= 1 && h >= 1, corner) {
                for key in ["x", "y", "w", "h", "width", "height"] {
                    obj.remove(key);
                }
                obj.insert("from".into(), serde_json::json!([x, y]));
                obj.insert("to".into(), serde_json::json!([x1, y1]));
            }
        }
    }
    out
}

/// Other words for an operation, for finding it by what someone would call it.
pub const OP_SYNONYMS: &[(&str, &[&str])] = &[
    ("add_layer", &["new", "create", "group", "folder"]),
    ("delete_layer", &["remove"]),
    ("move_layer", &["reorder", "order", "raise", "lower", "front", "back", "behind"]),
    ("set_layer", &["hide", "show", "visibility", "transparency", "lock", "blend"]),
    ("merge_down", &["combine", "join"]),
    ("flatten", &["combine", "merge"]),
    ("add_frame", &["animation", "animate", "new", "create", "keyframe"]),
    ("delete_frame", &["remove"]),
    ("set_frame_duration", &["speed", "timing", "fps", "delay", "slow", "fast"]),
    ("link_cels", &["share", "reuse"]),
    ("set_cel", &["offset", "position"]),
    ("add_tag", &["animation", "loop", "name", "sequence"]),
    ("pixels", &["dot", "point", "plot", "draw", "pencil"]),
    ("pixels_grid", &["bitmap", "ascii", "map", "draw", "rows"]),
    ("line", &["stroke", "draw"]),
    ("rect", &["rectangle", "square", "box", "block", "draw"]),
    ("ellipse", &["circle", "oval", "round", "disc", "disk", "ring", "draw"]),
    ("polygon", &["triangle", "diamond", "shape", "star", "hexagon", "draw"]),
    ("curve", &["arc", "bezier", "bend", "draw"]),
    ("ribbon", &["taper", "tapered", "thick", "stroke", "limb", "tail", "draw"]),
    ("fill", &["bucket", "flood", "paint"]),
    ("gradient", &["blend", "fade", "dither"]),
    ("text", &["font", "letters", "words", "write", "label"]),
    ("erase", &["rub", "remove", "delete", "eraser", "cut"]),
    ("select", &["wand", "marquee", "region", "mask"]),
    ("move", &["shift", "translate", "nudge", "offset"]),
    ("copy_to", &["duplicate", "paste", "clone"]),
    ("flip", &["mirror", "reflect", "reverse"]),
    ("rotate", &["turn", "spin", "angle"]),
    ("scale", &["resize", "enlarge", "shrink", "bigger", "smaller", "stretch"]),
    ("clear", &["empty", "delete", "remove", "wipe"]),
    ("outline", &["border", "edge", "stroke", "contour"]),
    ("brightness_contrast", &["lighten", "darken", "brighter", "darker"]),
    ("hsv", &["hue", "saturation", "tint", "recolor"]),
    ("invert", &["negative"]),
    ("replace_color", &["recolor", "swap", "change"]),
    ("convolve", &["blur", "sharpen", "emboss", "filter"]),
    ("despeckle", &["noise", "stray", "cleanup", "clean"]),
    ("shade", &["shadow", "shading", "highlight", "light", "lighting"]),
    ("finish", &["shadow", "shading", "outline"]),
    ("set_palette", &["colors", "swatches", "preset"]),
    ("set_palette_color", &["swatch"]),
    ("add_ramp", &["shades", "tones", "blend"]),
    ("quantize_palette", &["reduce", "limit", "fewer"]),
    ("snap_to_palette", &["match", "nearest"]),
    ("resize_canvas", &["crop", "extend", "pad", "bigger", "smaller", "size"]),
    ("scale_sprite", &["resize", "enlarge", "shrink", "bigger", "smaller", "size"]),
    ("set_color_mode", &["convert", "indexed", "grayscale", "greyscale"]),
    ("add_slice", &["hitbox", "hit", "nine", "region", "pivot"]),
];

/// Operations that `word` is another name for, in schema order.
pub fn ops_called(word: &str) -> Vec<&'static str> {
    let word = word.to_ascii_lowercase();
    OP_SYNONYMS.iter().filter(|(_, words)| words.contains(&word.as_str())).map(|(op, _)| *op).collect()
}

/// `item` with common slips fixed, when any were found: a value quoted twice (`"\"all\""`),
/// a list or number sent as a string (`"[0, 2]"`), and `frame` where only `frames` is taken.
fn repaired(item: &Value) -> Option<Value> {
    fn fix(v: &Value) -> Value {
        match v {
            Value::String(s) => {
                let t = s.trim();
                if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
                    return Value::String(t[1..t.len() - 1].to_owned());
                }
                if (t.starts_with('[') && t.ends_with(']')) || (!t.is_empty() && t.chars().all(|c| c.is_ascii_digit())) {
                    if let Ok(parsed) = serde_json::from_str::<Value>(t) {
                        return parsed;
                    }
                }
                v.clone()
            }
            Value::Array(a) => Value::Array(a.iter().map(fix).collect()),
            Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), fix(v))).collect()),
            other => other.clone(),
        }
    }
    let mut fixed = fix(item);
    if let Some(obj) = fixed.as_object_mut() {
        let takes_frames = obj
            .get("op")
            .and_then(Value::as_str)
            .and_then(op_variant_schema)
            .is_some_and(|s| s["properties"].get("frames").is_some() && s["properties"].get("frame").is_none());
        if takes_frames && !obj.contains_key("frames") {
            if let Some(f) = obj.remove("frame") {
                obj.insert("frames".into(), f);
            }
        }
    }
    (fixed != *item).then_some(fixed)
}

fn op_error(index: usize, item: &Value, raw: &str) -> EngineError {
    let raw = strip_position(raw);
    let name = item.get("op").and_then(Value::as_str);
    let label = match name {
        Some(n) => format!("Operation {index} ({n})"),
        None => format!("Operation {index}"),
    };
    let message = if !item.is_object() {
        format!("{label} must be an object with an \"op\" field, such as {{\"op\": \"add_frame\"}}")
    } else if let Some(unknown) = name.filter(|n| op_variant_schema(n).is_none()) {
        let names: Vec<&str> = cached_schema()["definitions"]["Op"]["oneOf"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v["properties"]["op"]["enum"][0].as_str())
            .collect();
        let nearest = ops_called(unknown).first().copied().or_else(|| {
            let near = names.iter().map(|n| (edit_distance(unknown, n), *n)).min();
            near.filter(|(d, _)| *d <= 3 || *d * 2 <= unknown.len()).map(|(_, n)| n)
        });
        let hint = nearest.map(|n| format!(" Did you mean \"{n}\"?")).unwrap_or_default();
        format!("Operation {index}: there is no operation \"{unknown}\".{hint} The operations are: {}", names.join(", "))
    } else if let Some(type_name) = untagged_type(raw) {
        let forms = accepted_forms(type_name).unwrap_or_default();
        let mut paths = Vec::new();
        if let Some(schema) = name.and_then(op_variant_schema) {
            find_bad_values(schema, item, type_name, "", 0, &mut paths);
        }
        match paths.as_slice() {
            [] => format!("{label}: invalid value: {forms}"),
            [one] => format!("{label}: invalid value at {one}: {forms}"),
            many => format!("{label}: invalid values at {}: {forms}", many.join(", ")),
        }
    } else {
        let mut paths = Vec::new();
        if let Some(schema) = name.and_then(op_variant_schema) {
            find_mismatches(schema, item, "", 0, &mut paths);
        }
        if paths.is_empty() {
            format!("{label}: {}", plain_serde(raw))
        } else {
            let list: Vec<&str> = paths.iter().map(|(_, m)| m.as_str()).collect();
            format!("{label}: {}", list.join("; "))
        }
    };
    EngineError::invalid(message).at_op(index)
}

/// Edits (insert, delete, replace) that turn `a` into `b`.
fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (prev + usize::from(ca != cb)).min(row[j] + 1).min(row[j + 1] + 1);
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// A serde message without Rust type names: "expected struct BrushSpec" becomes "expected an
/// object".
fn plain_serde(raw: &str) -> String {
    let mut out = raw.to_owned();
    for (kind, plain) in [("struct ", "an object"), ("enum ", "one of its allowed values"), ("variant identifier", "an operation name")] {
        if let Some(i) = out.find(&format!("expected {kind}")) {
            let start = i + "expected ".len();
            let end = if kind.ends_with(' ') {
                let name_start = start + kind.len();
                out[name_start..].find(|c: char| !c.is_ascii_alphanumeric() && c != '_').map_or(out.len(), |n| name_start + n)
            } else {
                start + kind.len()
            };
            out.replace_range(start..end, plain);
        }
    }
    out
}

/// Parses one JSON input, such as a `CreateSpec`, `ImportSpec`, `PreviewOptions`,
/// `ReadRequest`, or `ExportOptions`. Failures are `invalid_input` with a message naming the
/// path of the failing field (such as `layers[1]`) and, for values that take several shapes,
/// the accepted forms.
pub fn parse_input<T: DeserializeOwned>(json: &str) -> Result<T, EngineError> {
    let mut de = serde_json::Deserializer::from_str(json);
    let result: Result<T, _> = serde_path_to_error::deserialize(&mut de);
    let value = result.map_err(|e| {
        let path = e.path().to_string();
        let raw = e.inner().to_string();
        let raw = strip_position(&raw);
        let at = if path.is_empty() || path == "." { String::new() } else { format!(" at {path}") };
        match untagged_type(raw).and_then(accepted_forms) {
            Some(forms) => EngineError::invalid(format!("Invalid value{at}: {forms}")),
            // Untagged values report shape errors as syntax errors; text that parses is valid JSON.
            None if (e.inner().is_syntax() || e.inner().is_eof()) && serde_json::from_str::<Value>(json).is_err() => {
                EngineError::invalid(format!("Input is not valid JSON: {}", e.inner()))
            }
            None => EngineError::invalid(format!("Invalid input{at}: {}", plain_serde(raw))),
        }
    })?;
    de.end().map_err(|e| EngineError::invalid(format!("Input is not valid JSON: {e}")))?;
    Ok(value)
}
