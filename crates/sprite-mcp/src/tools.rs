//! MCP tool definitions, dereferenced JSON Schemas, and tool dispatch.
//!
//! Tool names, descriptions, op signatures, and error JSON match the hosted MCP server, adapted
//! for local disk paths (`import_file.path`, `.aseprite` paths on disk, and local `export` paths).

use crate::store::{LocalExportFile, LocalStore, StoreError, MAX_INLINE_BYTES, MAX_LABEL_CHARS, MAX_OPS};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Map, Value};
use sprite_engine::export::ExportOptions;
use sprite_engine::read::ReadRequest;
use sprite_engine::render::PreviewOptions;
use sprite_engine::schema::{engine_schema, parse_input, parse_ops};
use sprite_engine::session::{
    CreateSpec, ImportSpec, LayerKindName, PaletteFileFormat, SpriteSummary,
};
use std::collections::HashSet;
use std::sync::OnceLock;

pub const SERVER_NAME: &str = "sprite-engine";
pub const SERVER_VERSION: &str = "1.0.0";

pub const TOOL_NAMES: &[&str] = &[
    "create_sprite",
    "import_file",
    "apply_ops",
    "render_preview",
    "read_sprite",
    "undo",
    "redo",
    "export",
    "list_sprites",
    "delete_sprite",
];

pub const INSTRUCTIONS: &str = "Sprite Engine makes pixel art sprites and animations, saved as real .aseprite files on local disk.\nTypical session: create_sprite (or import_file with a local path), then apply_ops in small batches with preview set so you see each result, read_sprite when you need layer ids or exact pixels, undo when a batch looks wrong, and export to write aseprite, png, gif, sheet, or svg files.\nEvery tool except create_sprite, import_file, and list_sprites takes the sprite_id they return. Errors are tool results with code, message, and op_index: fix the call and retry.";

const OP_FAMILIES: &[(&str, &[&str], &str)] = &[
    (
        "layers",
        &[
            "add_layer",
            "rename_layer",
            "delete_layer",
            "move_layer",
            "set_layer",
            "duplicate_layer",
            "merge_down",
            "flatten",
        ],
        "kinds image, group, tilemap; set_layer changes visible, locked, opacity, blend_mode",
    ),
    (
        "frames and cels",
        &[
            "add_frame",
            "delete_frame",
            "set_frame_duration",
            "link_cels",
            "unlink_cel",
            "set_cel",
            "clear_cel",
        ],
        "frames is an index, a list, {\"from\", \"to\"}, {\"tag\"}, or \"all\"; add_frame copy: true duplicates the previous frame",
    ),
    (
        "tags and metadata",
        &["add_tag", "remove_tag", "set_user_data"],
        "from and to are inclusive; direction is forward, reverse, ping_pong, or ping_pong_reverse",
    ),
    (
        "drawing",
        &[
            "pixels",
            "pixels_grid",
            "line",
            "rect",
            "ellipse",
            "polygon",
            "curve",
            "fill",
            "gradient",
            "erase",
        ],
        "pixels_grid draws text rows through a legend; filled fills rect, ellipse, and polygon",
    ),
    (
        "selection",
        &[
            "select",
            "deselect",
            "invert_selection",
            "grow_selection",
            "shrink_selection",
        ],
        "shapes rect, ellipse, polygon, color, all; modes replace, add, subtract, intersect",
    ),
    (
        "transforms",
        &["move", "copy_to", "flip", "rotate", "scale", "clear"],
        "act on the selection, or the whole cel when nothing is selected",
    ),
    (
        "effects",
        &[
            "outline",
            "brightness_contrast",
            "hsv",
            "invert",
            "replace_color",
            "convolve",
            "despeckle",
        ],
        "touch opaque pixels only",
    ),
    (
        "palette",
        &[
            "set_palette",
            "set_palette_color",
            "sort_palette",
            "add_ramp",
            "quantize_palette",
        ],
        "presets endesga-32, pico-8, sweetie-16, db16, db32, gameboy, grayscale-16",
    ),
    (
        "whole sprite",
        &[
            "resize_canvas",
            "scale_sprite",
            "set_color_mode",
            "add_slice",
            "remove_slice",
        ],
        "color modes rgba, indexed, grayscale; slices mark hitboxes and 9-slices",
    ),
];

const FIELD_ORDER: &[&str] = &[
    "target", "layer", "object", "name", "frames", "x", "y", "from", "to", "control", "points",
    "rect", "at", "rows", "legend", "color", "colors", "width", "height",
];

/// Returns the cached MCP `tools/list` payload.
pub fn tool_definitions() -> &'static Vec<Value> {
    static TOOLS: OnceLock<Vec<Value>> = OnceLock::new();
    TOOLS.get_or_init(build_tool_definitions)
}

fn build_tool_definitions() -> Vec<Value> {
    let root = serde_json::to_value(engine_schema()).unwrap_or(Value::Null);
    let defs = root
        .get("definitions")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let sprite_id_prop = json!({
        "type": "string",
        "description": "The sprite id (\"spr_\" followed by 22 characters) returned by create_sprite or import_file. list_sprites lists them."
    });

    let only_sprite_id = json!({
        "type": "object",
        "properties": { "sprite_id": sprite_id_prop },
        "required": ["sprite_id"],
        "additionalProperties": false
    });

    let preview_schema = deref_def(&defs, "PreviewOptions");
    let import_spec_schema = deref_def(&defs, "ImportSpec");
    let import_format_base = import_spec_schema
        .get("properties")
        .and_then(|p| p.get("format"))
        .cloned()
        .unwrap_or_else(|| json!({}));

    let mut import_format_no_desc = import_format_base.clone();
    if let Some(obj) = import_format_no_desc.as_object_mut() {
        obj.remove("description");
    }
    let import_format_desc = import_format_base
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("Import format.");

    let mut import_spec_props = import_spec_schema
        .get("properties")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    import_spec_props.insert(
        "format".into(),
        json!({
            "description": format!("{import_format_desc} Or \"palette_gpl\", \"palette_pal\", \"palette_hex\" with sprite_id to replace that sprite's palette."),
            "anyOf": [
                import_format_no_desc,
                { "type": "string", "enum": ["palette_gpl", "palette_pal", "palette_hex"] }
            ]
        }),
    );
    let mut import_spec_merged = import_spec_schema;
    if let Some(obj) = import_spec_merged.as_object_mut() {
        obj.insert("properties".into(), Value::Object(import_spec_props));
    }

    let create_schema = {
        let mut s = deref_def(&defs, "CreateSpec");
        if let Some(obj) = s.as_object_mut() {
            obj.insert("type".into(), json!("object"));
        }
        s
    };

    let import_schema = json!({
        "type": "object",
        "properties": {
            "path": {
                "type": "string",
                "description": "Local file path (absolute or relative to the working directory) to an .aseprite, .ase, PNG, GIF, sprite sheet, or palette file (up to 25 MB). Give this or data_base64, not both."
            },
            "data_base64": {
                "type": "string",
                "description": format!("The file in standard or URL-safe base64, at most {MAX_INLINE_BYTES} bytes once decoded. Give this or path, not both.")
            },
            "spec": import_spec_merged,
            "sprite_id": {
                "type": "string",
                "description": "Only with a palette format (palette_gpl, palette_pal, palette_hex): the sprite whose palette to replace."
            }
        },
        "additionalProperties": false
    });

    let apply_ops_schema = json!({
        "type": "object",
        "properties": {
            "sprite_id": sprite_id_prop,
            "ops": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_OPS,
                "description": "Operations, applied in order as one undo step. See the tool description for every op name.",
                "items": { "type": "object" }
            },
            "label": {
                "type": "string",
                "maxLength": MAX_LABEL_CHARS,
                "description": "A name for this undo step, such as \"draw sword\"."
            },
            "preview": {
                "description": "true for a default preview, or render_preview options. Recommended on every batch.",
                "anyOf": [{ "type": "boolean" }, preview_schema]
            }
        },
        "required": ["sprite_id", "ops"],
        "additionalProperties": false
    });

    let op_lines = build_op_family_lines(&defs);

    let specs: Vec<(&str, String, Value, bool, bool)> = vec![
        (
            "create_sprite",
            [
                "Creates a new sprite, saves it as a real .aseprite file on disk, and returns its sprite_id, which every other tool takes. Start here, or with import_file to open an existing file.",
                "The sprite starts with one frame (frame 0) and one image layer named \"Layer 1\".",
                "Fields: width and height (required, 1 to 1024 px), name, color_mode (\"rgba\" default, \"indexed\", \"grayscale\"), palette (a preset or a list of hex colors), background (fills frame 0 of the bottom layer, which is renamed \"Background\").",
                "Palette presets: \"endesga-32\" (default), \"pico-8\", \"sweetie-16\", \"db16\", \"db32\", \"gameboy\", \"grayscale-16\".",
                "Colors everywhere are \"#rgb\", \"#rrggbb\", \"#rrggbbaa\", \"transparent\", or a palette entry {\"index\": n}.",
                "Gotcha: in indexed mode a transparent entry is put at index 0 when the first palette color is opaque, so every palette color shifts up by one ({\"index\": 1} is then the first color). Check transparent_index in the summary before using index colors, or use hex colors.",
                "Example: {\"width\": 32, \"height\": 32, \"color_mode\": \"rgba\", \"palette\": \"pico-8\", \"background\": \"#1d2b53\", \"name\": \"hero\"}",
            ]
            .join("\n"),
            create_schema,
            false,
            false,
        ),
        (
            "import_file",
            [
                "Creates a new sprite from a file: .aseprite or .ase, PNG, GIF, or a PNG sprite sheet cut into equal frames. Opening an existing .aseprite file by local path edits it in place. Returns the sprite_id, path, summary, and warnings.",
                &format!("Give exactly one source: path (a local file path, up to 25 MB), or data_base64 (at most {} KB decoded).", MAX_INLINE_BYTES / 1024),
                "spec.filename names the sprite (folders and extension are dropped). spec.format: \"auto\" (default, detected from the bytes), \"aseprite\", \"png\", \"gif\", or {\"sheet\": {\"frame_width\", \"frame_height\", \"padding\", \"spacing\", \"columns\", \"rows\", \"max_frames\"}}.",
                "Gotcha: a PNG imports as a single frame. To split a strip or grid into frames, use the sheet format.",
                "Palette files are the one exception: spec.format \"palette_gpl\", \"palette_pal\", or \"palette_hex\" together with sprite_id replaces that sprite's palette as one undo step and creates nothing.",
                "Example: {\"path\": \"./assets/hero.aseprite\"}",
            ]
            .join("\n"),
            import_schema,
            false,
            false,
        ),
        (
            "apply_ops",
            [
                "Edits a sprite: applies a batch of operations as one undo step and atomically saves the .aseprite file. The batch is atomic (if any operation fails, none apply) and runs in order.",
                "Each item is {\"op\": \"<name>\", ...fields}. Most take target {\"layer\": <id or exact name>, \"frame\": <index, default 0>}. Points are [x, y] from the top left (0, 0); colors are hex strings, \"transparent\", or {\"index\": n}.",
                "Operations by family, as op(fields): required fields are plain, optional ones end in ?:",
                &op_lines.join("\n"),
                "Check your work: pass preview (true, or render_preview options such as {\"frames\": \"all\", \"scale\": 4}) to get a PNG of the result from the same call.",
                "Gotchas: drawing on a hidden or locked layer fails until set_layer makes it visible and unlocked. In pixels_grid, \".\" and space leave the pixel unchanged; map a character to \"transparent\" to erase. While a selection exists, drawing, effects, and transforms only touch selected pixels; deselect when done.",
                &format!("Errors are {{\"code\", \"message\", \"op_index\", \"details\"}}. At most {MAX_OPS} operations per batch."),
            ]
            .join("\n"),
            apply_ops_schema,
            false,
            false,
        ),
        (
            "render_preview",
            [
                "Renders the sprite to a PNG you can look at: one frame, a strip, or a grid of frames, scaled up with nearest neighbor. Previews are not stored on disk.",
                "Fields: frames (an index, a list, {\"from\", \"to\"}, {\"tag\": \"walk\"}, or \"all\"; default frame 0), layout (\"single\", \"strip\", \"grid\"), scale (1 to 16), checkerboard (default true), grid (default on at scale 4+), frame_labels, layers, include_hidden, onion ({\"prev\": n, \"next\": n}).",
                "Gotcha: frame_labels (default true in strip and grid) adds a band with each frame index above every frame and 1 px separators. Set frame_labels to false for exact sizes.",
            ]
            .join("\n"),
            with_sprite_id(&defs, "PreviewOptions", &[]),
            true,
            false,
        ),
        (
            "read_sprite",
            [
                "Reads a sprite as data: its structure (size, color mode, frames, layers, tags, selection), its palette, the pixels of one region, or its undo history.",
                "Fields: include (any of \"structure\", \"palette\", \"pixels\", \"history\"; default [\"structure\"]); pixels: {\"target\": {\"layer\", \"frame\"}, \"region\": {\"x\", \"y\", \"w\", \"h\"}, \"composite\"}.",
                "Regions are at most 64x64 px and default to the whole sprite when it is at most 64x64.",
                "Pixels come back as text rows plus a legend mapping each character to a color, with \".\" for transparent: the form pixels_grid accepts.",
            ]
            .join("\n"),
            with_sprite_id(&defs, "ReadRequest", &[]),
            true,
            false,
        ),
        (
            "undo",
            "Undoes the newest step on a sprite (one apply_ops batch or palette import) and updates its .aseprite file. Returns the label undone and the sprite summary.\nExample: {\"sprite_id\": \"spr_...\"}".into(),
            only_sprite_id.clone(),
            false,
            false,
        ),
        (
            "redo",
            "Redoes the step most recently undone with undo and updates its .aseprite file. Applying a new batch after undoing discards redo steps.\nExample: {\"sprite_id\": \"spr_...\"}".into(),
            only_sprite_id.clone(),
            false,
            false,
        ),
        (
            "export",
            [
                "Exports a sprite to local files in the exports folder and returns their absolute file paths and resource links.",
                "Formats: \"aseprite\" (the whole sprite), \"png\" (one PNG per frame), \"gif\" (one animation), \"sheet\" (a sprite sheet PNG plus JSON data identical to Aseprite --sheet --data), \"svg\" (one per frame).",
                "Fields: format (required), filename (base name without extension; default the sprite name), frames, layers, scale (1 to 16), and sheet for the \"sheet\" format.",
                "Gotcha: \"aseprite\" always holds every frame and layer at scale 1, so leave frames, layers, and scale out for it.",
            ]
            .join("\n"),
            with_sprite_id(&defs, "ExportOptions", &["format"]),
            false,
            false,
        ),
        (
            "list_sprites",
            "Lists tracked local sprites, most recently used first: sprite_id, name, path, width, height, frames, layers, created_at, and last_used_at.\nExample: {}".into(),
            json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            true,
            false,
        ),
        (
            "delete_sprite",
            "Removes a sprite and its undo history. Also deletes its .aseprite file if sprite-engine created it (never deletes files imported from an existing local .aseprite path).\nExample: {\"sprite_id\": \"spr_...\"}".into(),
            only_sprite_id,
            false,
            true,
        ),
    ];

    specs
        .into_iter()
        .map(|(name, description, input_schema, read_only, destructive)| {
            json!({
                "name": name,
                "description": description,
                "inputSchema": input_schema,
                "annotations": {
                    "readOnlyHint": read_only,
                    "destructiveHint": destructive,
                    "openWorldHint": false
                }
            })
        })
        .collect()
}

/// Calls one MCP tool and returns an MCP `CallToolResult` JSON object (`{ content, isError? }`).
pub fn call_tool(store: &mut LocalStore, name: &str, args: Value) -> Value {
    let result = dispatch_tool(store, name, args);
    match result {
        Ok(value) => value,
        Err(err) => json!({
            "content": [{ "type": "text", "text": err.to_json().to_string() }],
            "isError": true
        }),
    }
}

fn dispatch_tool(store: &mut LocalStore, name: &str, args: Value) -> Result<Value, StoreError> {
    let obj = args
        .as_object()
        .ok_or_else(|| StoreError::invalid_input("Tool arguments must be a JSON object."))?;

    match name {
        "create_sprite" => {
            let spec: CreateSpec = parse_input(&Value::Object(obj.clone()).to_string())?;
            let created = store.create_sprite(&spec)?;
            Ok(text_result(&[
                format!("Created sprite {}.", created.sprite_id),
                format!("File: {}", created.path.display()),
                format!("Sprite: {}", summary_line(&created.summary)),
                "Next: draw with apply_ops, with preview set to see the result.".into(),
            ]))
        }
        "import_file" => handle_import(store, obj),
        "apply_ops" => handle_apply_ops(store, obj),
        "render_preview" => handle_render_preview(store, obj),
        "read_sprite" => handle_read_sprite(store, obj),
        "undo" => {
            check_only_sprite_id(obj)?;
            let id = sprite_id_of(obj)?;
            let out = store.undo(&id)?;
            let head = if out.changed {
                format!("Undid \"{}\".", out.label.unwrap_or_default())
            } else {
                "Nothing to undo.".into()
            };
            let mut lines = Vec::new();
            if out.reloaded_from_disk {
                lines.push("Note: reloaded external edits from the .aseprite file on disk as a new undo step.".into());
            }
            lines.push(head);
            lines.push(format!("Sprite: {}", summary_line(&out.summary)));
            Ok(text_result(&lines))
        }
        "redo" => {
            check_only_sprite_id(obj)?;
            let id = sprite_id_of(obj)?;
            let out = store.redo(&id)?;
            let head = if out.changed {
                format!("Redid \"{}\".", out.label.unwrap_or_default())
            } else {
                "Nothing to redo.".into()
            };
            let mut lines = Vec::new();
            if out.reloaded_from_disk {
                lines.push("Note: reloaded external edits from the .aseprite file on disk.".into());
            }
            lines.push(head);
            lines.push(format!("Sprite: {}", summary_line(&out.summary)));
            Ok(text_result(&lines))
        }
        "export" => handle_export(store, obj),
        "list_sprites" => {
            if !obj.is_empty() {
                return Err(StoreError::invalid_input(
                    "list_sprites takes no arguments.",
                ));
            }
            let sprites = store.list_sprites();
            let text = serde_json::to_string_pretty(&json!({ "sprites": sprites }))
                .map_err(|e| StoreError::internal(format!("Could not serialize sprites: {e}")))?;
            Ok(text_result(&[text]))
        }
        "delete_sprite" => {
            check_only_sprite_id(obj)?;
            let id = sprite_id_of(obj)?;
            let removed_file = store.delete_sprite(&id)?;
            let mut lines = vec![format!("Deleted sprite {id}.")];
            if let Some(p) = removed_file {
                lines.push(format!("Removed file: {}", p.display()));
            }
            Ok(text_result(&lines))
        }
        _ => Err(StoreError::invalid_input(format!(
            "Unknown tool \"{name}\". The tools are: {}.",
            TOOL_NAMES.join(", ")
        ))),
    }
}

fn handle_import(store: &mut LocalStore, obj: &Map<String, Value>) -> Result<Value, StoreError> {
    for k in obj.keys() {
        if !matches!(k.as_str(), "path" | "data_base64" | "spec" | "sprite_id") {
            return Err(StoreError::invalid_input(format!(
                "Unknown field \"{k}\" in import_file."
            )));
        }
    }
    let path = match obj.get("path") {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(Value::Null) | None => None,
        Some(_) => return Err(StoreError::invalid_input("\"path\" must be a string.")),
    };
    let data_base64 = match obj.get("data_base64") {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(Value::Null) | None => None,
        Some(_) => return Err(StoreError::invalid_input("\"data_base64\" must be a string.")),
    };
    let target_sprite_id = match obj.get("sprite_id") {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(Value::Null) | None => None,
        Some(_) => return Err(StoreError::invalid_input("\"sprite_id\" must be a string.")),
    };

    let (spec, palette_format) = match obj.get("spec") {
        None | Some(Value::Null) => (ImportSpec::default(), None),
        Some(Value::Object(spec_obj)) => {
            let pfmt = match spec_obj.get("format").and_then(Value::as_str) {
                Some("palette_gpl") => Some(PaletteFileFormat::Gpl),
                Some("palette_pal") => Some(PaletteFileFormat::Pal),
                Some("palette_hex") => Some(PaletteFileFormat::Hex),
                _ => None,
            };
            if pfmt.is_some() {
                (ImportSpec::default(), pfmt)
            } else {
                let parsed: ImportSpec = parse_input(&Value::Object(spec_obj.clone()).to_string())?;
                (parsed, None)
            }
        }
        Some(_) => return Err(StoreError::invalid_input("\"spec\" must be an object.")),
    };

    let imported = store.import_file(path, data_base64, spec, palette_format, target_sprite_id)?;
    let mut lines = Vec::new();
    if imported.reloaded_from_disk {
        lines.push("Note: reloaded external edits from the .aseprite file on disk as a new undo step.".into());
    }
    if imported.palette_replaced {
        lines.push(format!(
            "Replaced the palette of sprite {} (one undo step).",
            imported.sprite_id
        ));
    } else {
        lines.push(format!("Imported as sprite {}.", imported.sprite_id));
    }
    lines.push(format!("File: {}", imported.path.display()));
    lines.push(format!("Sprite: {}", summary_line(&imported.summary)));
    if !imported.warnings.is_empty() {
        lines.push(format!("Warnings: {}", imported.warnings.join(" ")));
    }
    Ok(text_result(&lines))
}

fn handle_apply_ops(store: &mut LocalStore, obj: &Map<String, Value>) -> Result<Value, StoreError> {
    for k in obj.keys() {
        if !matches!(k.as_str(), "sprite_id" | "ops" | "label" | "preview") {
            return Err(StoreError::invalid_input(format!(
                "Unknown field \"{k}\" in apply_ops."
            )));
        }
    }
    let id = sprite_id_of(obj)?;
    let ops_val = obj
        .get("ops")
        .ok_or_else(|| StoreError::invalid_input("\"ops\" is required and must be an array."))?;
    let ops = parse_ops(&ops_val.to_string())?;
    let label = match obj.get("label") {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(Value::Null) | None => None,
        Some(_) => return Err(StoreError::invalid_input("\"label\" must be a string.")),
    };
    let preview_opts: Option<PreviewOptions> = match obj.get("preview") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(PreviewOptions::default()),
        Some(val @ Value::Object(_)) => Some(parse_input(&val.to_string())?),
        Some(_) => {
            return Err(StoreError::invalid_input(
                "\"preview\" must be a boolean or a PreviewOptions object.",
            ))
        }
    };

    let outcome = store.apply_ops(&id, &ops, label, preview_opts.as_ref())?;
    let mut lines = Vec::new();
    if outcome.reloaded_from_disk {
        lines.push("Note: reloaded external edits from the .aseprite file on disk as a new undo step.".into());
    }
    let label_str = label.map(|l| format!(" \"{l}\"")).unwrap_or_default();
    let n = outcome.result.applied;
    lines.push(format!(
        "Applied {n} operation{} as one undo step{label_str}.",
        if n == 1 { "" } else { "s" }
    ));
    if !outcome.result.created.is_empty() {
        let created_json = serde_json::to_string(&outcome.result.created).unwrap_or_default();
        lines.push(format!("Created: {created_json}"));
    }
    lines.push(format!("File: {}", outcome.path.display()));
    lines.push(format!("Sprite: {}", summary_line(&outcome.result.summary)));

    let mut content = Vec::new();
    if let Some(img) = outcome.preview {
        content.push(json!({
            "type": "image",
            "data": STANDARD.encode(&img.png),
            "mimeType": "image/png"
        }));
        lines.push(preview_line(&img));
    } else if let Some(perr) = outcome.preview_error {
        let err_json = StoreError::from(perr).to_json();
        lines.push(format!(
            "The edit was applied, but the preview failed: {err_json}"
        ));
    } else {
        lines.push("No preview requested. Pass preview: true (or render_preview options) to see the result.".into());
    }
    content.push(json!({ "type": "text", "text": lines.join("\n") }));
    Ok(json!({ "content": content }))
}

fn handle_render_preview(
    store: &mut LocalStore,
    obj: &Map<String, Value>,
) -> Result<Value, StoreError> {
    let id = sprite_id_of(obj)?;
    let mut opts_obj = obj.clone();
    opts_obj.remove("sprite_id");
    let opts: PreviewOptions = if opts_obj.is_empty() {
        PreviewOptions::default()
    } else {
        parse_input(&Value::Object(opts_obj).to_string())?
    };
    let (img, summary, reloaded) = store.render_preview(&id, &opts)?;
    let mut lines = Vec::new();
    if reloaded {
        lines.push("Note: reloaded external edits from the .aseprite file on disk as a new undo step.".into());
    }
    lines.push(preview_line(&img));
    lines.push(format!("Sprite: {}", summary_line(&summary)));
    Ok(json!({
        "content": [
            {
                "type": "image",
                "data": STANDARD.encode(&img.png),
                "mimeType": "image/png"
            },
            {
                "type": "text",
                "text": lines.join("\n")
            }
        ]
    }))
}

fn handle_read_sprite(
    store: &mut LocalStore,
    obj: &Map<String, Value>,
) -> Result<Value, StoreError> {
    let id = sprite_id_of(obj)?;
    let mut req_obj = obj.clone();
    req_obj.remove("sprite_id");
    let req: ReadRequest = parse_input(&Value::Object(req_obj).to_string())?;
    let (result, _reloaded) = store.read_sprite(&id, &req)?;
    let text = serde_json::to_string_pretty(&result)
        .map_err(|e| StoreError::internal(format!("Could not serialize ReadResult: {e}")))?;
    Ok(text_result(&[text]))
}

fn handle_export(store: &mut LocalStore, obj: &Map<String, Value>) -> Result<Value, StoreError> {
    let id = sprite_id_of(obj)?;
    let mut opts_obj = obj.clone();
    opts_obj.remove("sprite_id");
    let opts: ExportOptions = parse_input(&Value::Object(opts_obj).to_string())?;
    let (files, reloaded) = store.export_sprite(&id, &opts)?;
    let mut lines = Vec::new();
    if reloaded {
        lines.push("Note: reloaded external edits from the .aseprite file on disk as a new undo step.".into());
    }
    lines.push(export_text(&files));

    let mut content = vec![json!({ "type": "text", "text": lines.join("\n") })];
    for f in files {
        content.push(json!({
            "type": "resource_link",
            "uri": format!("file://{}", f.path.display()),
            "name": f.name,
            "mimeType": f.mime,
            "description": format!("{} bytes at {}", f.size, f.path.display())
        }));
    }
    Ok(json!({ "content": content }))
}

fn sprite_id_of(obj: &Map<String, Value>) -> Result<String, StoreError> {
    match obj.get("sprite_id") {
        Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
        _ => Err(StoreError::invalid_input(
            "sprite_id is required: the id (\"spr_...\") returned by create_sprite or import_file. list_sprites lists them.",
        )),
    }
}

fn check_only_sprite_id(obj: &Map<String, Value>) -> Result<(), StoreError> {
    for k in obj.keys() {
        if k != "sprite_id" {
            return Err(StoreError::invalid_input(format!(
                "Unknown field \"{k}\"; only \"sprite_id\" is accepted."
            )));
        }
    }
    Ok(())
}

fn text_result(lines: &[String]) -> Value {
    json!({
        "content": [{ "type": "text", "text": lines.join("\n") }]
    })
}

fn preview_line(img: &sprite_engine::render::RenderedImage) -> String {
    let frames = if img.frames.len() == 1 {
        format!("frame {}", img.frames[0])
    } else {
        let joined: Vec<String> = img.frames.iter().map(usize::to_string).collect();
        format!("frames {}", joined.join(", "))
    };
    format!(
        "Preview: {frames} as a {}x{} PNG at scale {}.",
        img.width, img.height, img.scale
    )
}

fn export_text(files: &[LocalExportFile]) -> String {
    let mut lines = vec![format!(
        "Exported {} file{}:",
        files.len(),
        if files.len() == 1 { "" } else { "s" }
    )];
    for f in files {
        lines.push(format!(
            "- {} ({}, {} bytes): {}",
            f.name,
            f.mime,
            f.size,
            f.path.display()
        ));
    }
    lines.join("\n")
}

pub fn summary_line(s: &SpriteSummary) -> String {
    let layers: Vec<String> = s
        .layers
        .iter()
        .map(|l| {
            let mut flags = vec![format!("id {}", l.id)];
            let kind = match l.kind {
                LayerKindName::Image => "",
                LayerKindName::Group => "group",
                LayerKindName::Tilemap => "tilemap",
                LayerKindName::Reference => "reference",
            };
            if !kind.is_empty() {
                flags.push(kind.into());
            }
            if !l.visible {
                flags.push("hidden".into());
            }
            if l.locked {
                flags.push("locked".into());
            }
            format!("{} ({})", l.name, flags.join(", "))
        })
        .collect();
    let tags = if s.tags.is_empty() {
        "none".into()
    } else {
        s.tags
            .iter()
            .map(|t| {
                let dir = serde_json::to_value(t.direction)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "forward".into());
                format!("{} {}-{} {}", t.name, t.from, t.to, dir)
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let color_mode = serde_json::to_value(s.color_mode)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "rgba".into());
    let transparent = s
        .transparent_index
        .map(|i| format!(" (transparent index {i})"))
        .unwrap_or_default();
    let mut parts = vec![
        format!("{}x{} {color_mode}", s.width, s.height),
        format!(
            "{} frame{}",
            s.frames,
            if s.frames == 1 { "" } else { "s" }
        ),
        format!("layers: {}", layers.join(", ")),
        format!("tags: {tags}"),
        format!("palette {} colors{transparent}", s.palette_size),
    ];
    if let Some(ref sel) = s.selection {
        parts.push(format!(
            "selection {}x{} at {},{}",
            sel.width, sel.height, sel.x, sel.y
        ));
    }
    parts.join(", ")
}

// ---- Schema dereferencing & op signature helpers -------------------------------------------

fn deref_def(defs: &Map<String, Value>, name: &str) -> Value {
    let mut stack = Vec::new();
    deref_node(
        defs,
        &json!({ "$ref": format!("#/definitions/{name}") }),
        &mut stack,
    )
}

fn deref_node(defs: &Map<String, Value>, node: &Value, stack: &mut Vec<String>) -> Value {
    match node {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| deref_node(defs, item, stack))
                .collect(),
        ),
        Value::Object(map) => {
            let mut merged = Map::new();
            if let Some(ref_str) = map.get("$ref").and_then(Value::as_str) {
                let target_name = ref_str.trim_start_matches("#/definitions/");
                if !stack.iter().any(|s| s == target_name) {
                    if let Some(target) = defs.get(target_name) {
                        stack.push(target_name.to_owned());
                        if let Value::Object(base) = deref_node(defs, target, stack) {
                            for (k, v) in base {
                                merged.insert(k, v);
                            }
                        }
                        stack.pop();
                    }
                }
            }
            for (k, v) in map {
                if k != "$ref" {
                    merged.insert(k.clone(), deref_node(defs, v, stack));
                }
            }
            Value::Object(merged)
        }
        other => other.clone(),
    }
}

fn with_sprite_id(defs: &Map<String, Value>, def_name: &str, extra_required: &[&str]) -> Value {
    let schema = deref_def(defs, def_name);
    let mut props = Map::new();
    props.insert(
        "sprite_id".into(),
        json!({
            "type": "string",
            "description": "The sprite id (\"spr_\" followed by 22 characters) returned by create_sprite or import_file. list_sprites lists them."
        }),
    );
    if let Some(existing) = schema.get("properties").and_then(Value::as_object) {
        for (k, v) in existing {
            props.insert(k.clone(), v.clone());
        }
    }
    let mut required = vec![Value::String("sprite_id".into())];
    for r in extra_required {
        required.push(Value::String((*r).into()));
    }
    json!({
        "type": "object",
        "properties": Value::Object(props),
        "required": required,
        "additionalProperties": false
    })
}

fn build_op_family_lines(defs: &Map<String, Value>) -> Vec<String> {
    let variants = defs
        .get("Op")
        .and_then(|o| o.get("oneOf"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let sig = |name: &str| op_signature(&variants, name);
    let mut listed: HashSet<&str> = HashSet::new();
    let mut lines = Vec::new();
    for (family, ops, hint) in OP_FAMILIES {
        for op in *ops {
            listed.insert(*op);
        }
        let sigs: Vec<String> = ops.iter().map(|op| sig(op)).collect();
        let mut chars = hint.chars();
        let cap_hint = match chars.next() {
            Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
            None => String::new(),
        };
        lines.push(format!("- {family}: {}. {cap_hint}.", sigs.join(", ")));
    }
    let mut other = Vec::new();
    for v in &variants {
        if let Some(name) = v
            .pointer("/properties/op/enum/0")
            .and_then(Value::as_str)
        {
            if !listed.contains(name) {
                other.push(sig(name));
            }
        }
    }
    if !other.is_empty() {
        lines.push(format!("- other: {}.", other.join(", ")));
    }
    lines
}

fn op_signature(variants: &[Value], name: &str) -> String {
    let Some(variant) = variants.iter().find(|v| {
        v.pointer("/properties/op/enum/0")
            .and_then(Value::as_str)
            == Some(name)
    }) else {
        return format!("{name}()");
    };
    let Some(props) = variant.get("properties").and_then(Value::as_object) else {
        return format!("{name}()");
    };
    let required: HashSet<&str> = variant
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    let rank = |field: &str| {
        FIELD_ORDER
            .iter()
            .position(|f| *f == field)
            .unwrap_or(FIELD_ORDER.len())
    };
    let mut req_fields: Vec<&str> = props
        .keys()
        .map(String::as_str)
        .filter(|k| *k != "op" && required.contains(*k))
        .collect();
    let mut opt_fields: Vec<&str> = props
        .keys()
        .map(String::as_str)
        .filter(|k| *k != "op" && !required.contains(*k))
        .collect();
    req_fields.sort_by_key(|f| rank(f));
    opt_fields.sort_by_key(|f| rank(f));

    let label = |field: &str, mark: &str| {
        let is_rect_area = props.get(field).is_some_and(references_rect_area);
        if is_rect_area {
            format!("{field}{mark}: {{x,y,w,h}} | {{from,to}}")
        } else {
            format!("{field}{mark}")
        }
    };

    let mut parts = Vec::new();
    for f in req_fields {
        parts.push(label(f, ""));
    }
    for f in opt_fields {
        parts.push(label(f, "?"));
    }
    format!("{name}({})", parts.join(", "))
}

fn references_rect_area(field: &Value) -> bool {
    if field.get("$ref").and_then(Value::as_str) == Some("#/definitions/RectArea") {
        return true;
    }
    if let Some(any_of) = field.get("anyOf").and_then(Value::as_array) {
        return any_of
            .iter()
            .any(|v| v.get("$ref").and_then(Value::as_str) == Some("#/definitions/RectArea"));
    }
    false
}
