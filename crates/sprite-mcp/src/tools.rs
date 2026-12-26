//! MCP tool definitions, dereferenced JSON Schemas, and tool dispatch.
//!
//! Tool inputs use local disk paths (`import_file.path`, `.aseprite` paths on disk, and local `export` paths).

use crate::store::{ImportRequest, LocalExportFile, LocalStore, StoreError, MAX_INLINE_BYTES, MAX_LABEL_CHARS, MAX_OPS};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Map, Value};
use sprite_core::canvas::CanvasBuffer;
use sprite_core::codecs::png_atlas::{decode_png_canvas, encode_png_compact};
use sprite_core::color::Rgba;
use sprite_engine::export::ExportOptions;
use sprite_engine::lint::EditReport;
use sprite_engine::read::{ReadInclude, ReadRequest};
use sprite_engine::render::PreviewOptions;
use sprite_engine::schema::{engine_schema, ops_called, parse_input, parse_ops};
use sprite_engine::session::{
    ColorModeSpec, CreateSpec, ImportSpec, LayerKindName, PaletteFileFormat, PasteSpec, SpriteSummary,
};
use std::collections::HashSet;
use std::sync::OnceLock;

pub const SERVER_NAME: &str = "sprite-engine";
pub const SERVER_VERSION: &str = "1.2.0";

pub const TOOL_NAMES: &[&str] = &[
    "create_sprite",
    "import_file",
    "apply_ops",
    "render_preview",
    "read_sprite",
    "inspect_reference",
    "describe",
    "undo",
    "redo",
    "export",
    "list_sprites",
    "delete_sprite",
];

/// The drawing method, shared by the server instructions and the tool descriptions, because some
/// clients never show a model the instructions.
macro_rules! drawing_method {
    () => {
        concat!(
            "This is a drawing tool, not a style: you choose the look, palette, size, and method.\n",
            "Available approaches (mix freely): shapes/curves/tapered `ribbon` strokes, `pixels_grid` (mode \"overlay\"|\"replace\"|\"replace_cel\", optional `center_x` to center horizontally, optional shared `legend`), `shade` (auto or explicit `ramps`), `outline` (`style`: \"solid\"|\"color\"|\"dark\"; omit `target` for all visible unlocked image layers), and `finish` (one-step shade + outline).\n",
            "`ops_jsonc` (inline) and `ops_path` (file) accept JSONC (//, #, /* */ comments, trailing commas, unquoted object keys; `#` inside strings like hex colors is preserved), either an ops array or a full request object (width/height/palette/sprite_id/legend/ops/label/preview/export). Pass `preview: {\"both\": true, \"reference_path\": \"...\"}` for a single y-aligned [inspect | clean | reference] triptych PNG plus per-layer bounds, uneven row-width warnings, and a 1-line Lint summary.\n",
        )
    };
}

pub const INSTRUCTIONS: &str = concat!(
    "Sprite Engine makes pixel art sprites and animations, saved as real .aseprite files on local disk. Sprites survive a server restart; the undo history does not.\n",
    drawing_method!(),
    "Every tool except create_sprite, import_file, and list_sprites takes the sprite_id they return. Errors are tool results with code, message, and op_index: fix the call and retry. All core API signatures are summarized below (no need to dump tools/list unless using an unlisted op). create_sprite/apply_ops automatically report per-layer bounds (x/cx/y/cy), uneven pixels_grid row widths, all missing legend chars in one error, and a 1-line Lint summary.\n",
    "Tools (full schemas in tools/list):\n",
    "- create_sprite: {width, height, name?, layers?: [name,...], color_mode?, palette?, palette_lock?, background?, ops?, ops_path?, ops_jsonc?, legend?, label?, preview?, export?} (starts with \"Layer 1\" [id 1] unless layers is given; ops_path/ops_jsonc may hold the entire request object; rolled back on error)\n",
    "- apply_ops: {sprite_id, ops | ops_path | ops_jsonc, legend?, label?, dry_run?, preview?, export?} (dry_run: true validates, previews, and lints without saving; preview accepts reference_path [PNG/JPG/WebP] + optional reference_crop / reference_cell for sprite sheets)\n",
    "- render_preview: {sprite_id, frames?, layout?, scale?, style? (\"inspect\"|\"clean\"), background?, rulers?, grid?, checkerboard?, frame_labels?, layers?, include_hidden?, onion?, reference_path?, reference_crop?, reference_cell?}\n",
    "- read_sprite: {sprite_id, include?: [\"structure\"|\"palette\"|\"pixels\"|\"lint\"|\"history\"], pixels?: {target, region?, composite?}}\n",
    "- inspect_reference: {path (PNG/JPG/WebP), crop?: {x,y,w,h}, cell?: {cols,rows,col,row}, target_size?: [w,h], sample_points?: [[x,y],...], grid_overlay?: bool} (read-only: slices sheets in-memory, returns bbox/ratios, optional target_size fit + 8-band silhouette widths, pixel-art stride, hue-grouped dark->light color ramps, optional eyedropper & ruler PNG; never imports pixels)\n",
    "- describe: {op?, family?, query?} (query finds ops by plain words such as \"circle\"; op gives exact fields; no fields lists families and workflow recipes)\n",
    "- undo / redo: {sprite_id, steps?: 1..50} | delete_sprite: {sprite_id}\n",
    "- list_sprites: {}\n",
    "- export: {sprite_id, format (\"png\"|\"gif\"|\"sheet\"|\"aseprite\"|\"svg\"), filename? (base name without extension), frames?, layers?, scale?, sheet?}\n",
    "Core ops (points [x,y]; color \"#rrggbb\"|\"#rrggbbaa\"|\"transparent\"|{\"index\":n}; target {\"layer\":name|id,\"frame\"?,\"frames\"?}, or give layer/frame directly; rect and ellipse also take x,y,w,h):\n",
    "- layers: add_layer(name, kind?, index?, parent?), rename_layer(layer, name), delete_layer(layer), move_layer(layer, index, parent?, to_root?), set_layer(layer, blend_mode?, locked?, opacity?, visible?), duplicate_layer(layer), merge_down(layer), flatten()\n",
    "- drawing: pixels(target, points, color, brush?, ink?, symmetry?, tiled?), pixels_grid(target, x?, y, center_x?, rows, legend?, mode?: \"overlay\"|\"replace\"|\"replace_cel\", flip_x?, brush?, ink?, symmetry?, tiled?) [legend is remembered per sprite across batches], line(target, from, to, color, ...), rect(target, from, to, color, filled?, ...), ellipse(target, from, to, color, filled?, ...), polygon(target, points, color, filled?, ...), curve(target, from, to, control, color, ...), ribbon(target, nodes: [[x,y,r],...], color, ...), fill(target, at, color, contiguous?, tolerance?, sample?), gradient(target, from, to, colors: [c1,c2], kind?, dither?, overwrite?, selection_only?), erase(target, points?|rect?, ...), clear(target)\n",
    "- transforms & select: move(target, dx, dy, region?), copy_to(target, to, dx?, dy?), flip(target, axis), rotate(target, degrees, algorithm?), scale(target, sx, sy), select(shape, mode?), deselect()\n",
    "- effects: outline(target?, targets?, style?: \"solid\"|\"color\"|\"dark\", color?, matrix?: \"cross\"|\"square\", place?: \"outside\"|\"inside\", skip_existing?, frames?), shade(target, light?, by?: \"parts\"|\"whole\", ramps?: [[dark,...,light],...], frames?), finish(layer?, light?, outline?), replace_color(target, from, to, tolerance?, frames?)"
);

/// Every operation, grouped for the `apply_ops` description. A test keeps this in step with the
/// `Op` variants in the engine schema.
pub const OP_FAMILIES: &[(&str, &[&str], &str)] = &[
    (
        "layers",
        &["add_layer", "rename_layer", "delete_layer", "move_layer", "set_layer", "duplicate_layer", "merge_down", "flatten"],
        "index 0 is the bottom layer; merge_down merges a layer into the one below",
    ),
    (
        "frames and cels",
        &["add_frame", "delete_frame", "set_frame_duration", "link_cels", "unlink_cel", "set_cel", "clear_cel"],
        "add_frame copy: true duplicates the previous frame; link_cels makes frames share one image",
    ),
    ("tags and metadata", &["add_tag", "remove_tag", "set_user_data"], "from and to are inclusive frame indexes"),
    (
        "drawing",
        &["pixels", "pixels_grid", "line", "rect", "ellipse", "polygon", "curve", "ribbon", "fill", "gradient", "text", "erase"],
        "pixels_grid draws text rows through a legend (mode \"replace\" also erases under blank cells; \"replace_cel\" clears the cel or selection first then draws non-blank cells); filled fills rect, ellipse, and polygon; gradient fills the whole cel or the selection and refuses to cover existing pixels without overwrite: true; text draws a built-in pixel font (ASCII; \"5x7\" is 6 px per character and 9 px per line, \"3x5\" is 4 px per character and 6 px per line, capitals and digits only)",
    ),
    (
        "selection",
        &["select", "deselect", "invert_selection", "grow_selection", "shrink_selection"],
        "the color shape selects like a magic wand",
    ),
    (
        "transforms",
        &["move", "copy_to", "flip", "rotate", "scale", "clear"],
        "act on the selection, or the whole cel when nothing is selected; with nothing selected, rotate and scale work on the drawn area and keep its center in place, so a part turns or resizes where it stands (scale with a selection keeps its top-left corner)",
    ),
    (
        "effects",
        &["outline", "brightness_contrast", "hsv", "invert", "replace_color", "convolve", "despeckle", "shade", "finish"],
        "touch opaque pixels only",
    ),
    (
        "palette",
        &["set_palette", "set_palette_color", "sort_palette", "add_ramp", "quantize_palette", "snap_to_palette", "set_palette_lock"],
        "presets endesga-32, pico-8, sweetie-16, db16, db32, gameboy, grayscale-16; add_ramp appends a blend between two colors and skips colors the palette already has; snap_to_palette recolors existing pixels to the nearest palette color; set_palette_lock snaps everything drawn from then on; with the lock on, set_palette, set_palette_color, and quantize_palette also recolor the existing art",
    ),
    (
        "whole sprite",
        &["resize_canvas", "scale_sprite", "set_color_mode", "add_slice", "remove_slice"],
        "scale_sprite method \"dominant\" shrinks without inventing colors; slices mark hitboxes and 9-slices",
    ),
];

/// Workflow recipes, each with the words that find it in a `describe` query.
pub const RECIPES: &[(&str, &str)] = &[
    (
        "Reference-guided character (zero external scripts): inspect_reference({path, cell?, target_size: [64,64], grid_overlay: true}) -> create_sprite({width:64, height:64, palette, ops, preview: {both:true, reference_path, reference_cell?}}) -> refine with apply_ops until Lint is clean.",
        "reference image photo picture character trace match copy",
    ),
    (
        "Multi-frame animation: draw Frame 0 across named body-part layers -> add_frame(copy: true) + move/pixels_grid per frame -> add_tag(name, from, to) -> render_preview({frames: \"all\", layout: \"strip\", scale: 2, style: \"clean\"}).",
        "animation animate frame walk run cycle idle loop jump attack motion legs arms",
    ),
    (
        "Safe experimentation: pass dry_run: true to apply_ops to inspect changed bounds, lint, and preview before committing; undo({sprite_id, steps: N}) rolls back N batches cleanly.",
        "dry run test try experiment undo revert mistake rollback",
    ),
];

/// Fields listed first in signatures, in this order; the rest follow in schema order.
const FIELD_ORDER: &[&str] = &[
    "target", "layer", "object", "kind", "name", "frame", "frames", "x", "y", "w", "h", "size", "shape", "from", "to",
    "control", "points", "rect", "at", "rows", "legend", "color", "colors", "width", "height",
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

    let mut preview_keys: Map<String, Value> = preview_schema
        .get("properties")
        .and_then(Value::as_object)
        .map(|props| props.keys().map(|k| (k.clone(), json!({}))).collect())
        .unwrap_or_default();
    preview_keys.insert("both".into(), json!({ "type": "boolean" }));
    preview_keys.insert("reference_path".into(), json!({ "type": "string" }));
    preview_keys.insert("reference_crop".into(), json!({ "type": "object" }));
    preview_keys.insert("reference_cell".into(), json!({ "type": "object" }));
    let preview_param_schema = json!({
        "description": "true for a default inspect preview, \"both\" for inspect (grid+rulers) and clean previews, or an object of render_preview options plus optional both (bool), reference_path (local PNG/JPG/WebP shown side-by-side), and optional reference_crop / reference_cell.",
        "anyOf": [
            { "type": "boolean" },
            { "type": "string", "enum": ["both"] },
            { "type": "object", "properties": Value::Object(preview_keys.clone()), "additionalProperties": false }
        ]
    });
    let create_schema = {
        let mut s = deref_def(&defs, "CreateSpec");
        if let Some(obj) = s.as_object_mut() {
            obj.insert("type".into(), json!("object"));
            obj.remove("required");
            if let Some(props) = obj.get_mut("properties").and_then(Value::as_object_mut) {
                props.insert("layers".into(), json!({ "type": "array", "items": { "type": "string" } }));
                props.insert("ops".into(), json!({ "type": "array", "items": { "type": "object" } }));
                props.insert("ops_path".into(), json!({ "type": "string" }));
                props.insert("ops_jsonc".into(), json!({ "type": "string" }));
                props.insert("legend".into(), json!({ "type": "object", "additionalProperties": true }));
                props.insert("label".into(), json!({ "type": "string", "maxLength": MAX_LABEL_CHARS }));
                props.insert("preview".into(), preview_param_schema.clone());
                props.insert("export".into(), json!({ "type": "object", "description": "Optional export options (same as export tool) run after the batch succeeds." }));
            }
        }
        s
    };
    let render_preview_schema = {
        let mut s = with_sprite_id(&defs, "PreviewOptions", &[]);
        if let Some(props) = s.get_mut("properties").and_then(Value::as_object_mut) {
            props.insert(
                "reference_path".into(),
                json!({
                    "type": "string",
                    "description": "Optional local PNG/JPG/WebP path placed side-by-side (never imported)."
                }),
            );
            props.insert(
                "reference_crop".into(),
                json!({ "type": "object", "description": "Optional {x, y, w, h} crop on reference_path." }),
            );
            props.insert(
                "reference_cell".into(),
                json!({ "type": "object", "description": "Optional {cols, rows, col, row} 0-indexed sheet cell on reference_path." }),
            );
        }
        s
    };
    let mut paste_schema = deref_def(&defs, "PasteSpec");
    if let Some(obj) = paste_schema.as_object_mut() {
        obj.insert(
            "description".into(),
            json!("With sprite_id: the new layer's name, the frame the source's first frame lands on, and the canvas x and y of its top-left corner. All optional."),
        );
    }

    let import_schema = json!({
        "type": "object",
        "properties": {
            "path": {
                "type": "string",
                "description": "Local file path (absolute or relative to the working directory) to an .aseprite, .ase, PNG, GIF, sprite sheet, or palette file (up to 25 MB). Give exactly one of path, data_base64, and from_sprite_id."
            },
            "data_base64": {
                "type": "string",
                "description": format!("The file in standard or URL-safe base64, at most {MAX_INLINE_BYTES} bytes once decoded.")
            },
            "from_sprite_id": {
                "type": "string",
                "description": "Another sprite to copy into sprite_id as a new layer, in place of a file."
            },
            "spec": import_spec_merged,
            "sprite_id": {
                "type": "string",
                "description": "An existing sprite to add to: the source becomes a new top layer (or, with a palette format, replaces its palette). Omit to create a new sprite."
            },
            "as_layer": paste_schema,
            "preview": {
                "description": "true for a default preview of the sprite after the import, or an object of render_preview options.",
                "anyOf": [
                    { "type": "boolean" },
                    { "type": "object", "properties": Value::Object(preview_keys.clone()), "additionalProperties": false }
                ]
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
                "description": "Operations, applied in order as one undo step. Give exactly one of ops or ops_path.",
                "items": { "type": "object" }
            },
            "ops_path": {
                "type": "string",
                "description": "JSON/JSONC file (<=10 MB): ops array or full request object."
            },
            "ops_jsonc": {
                "type": "string",
                "description": "Inline JSONC string: ops array or full request object."
            },
            "legend": {
                "type": "object",
                "description": "Optional shared character-to-color map inherited by any pixels_grid op in this batch that omits legend (per-op keys override matching shared keys).",
                "additionalProperties": true
            },
            "label": {
                "type": "string",
                "maxLength": MAX_LABEL_CHARS,
                "description": "A name for this undo step, such as \"draw sword\"."
            },
            "dry_run": {
                "type": "boolean",
                "description": "If true, simulates the batch on an in-memory clone and returns diff, bounds, lint, and optional preview without modifying the sprite, disk file, or undo history."
            },
            "preview": preview_param_schema,
            "export": { "type": "object", "description": "Optional export options run after the batch succeeds." }
        },
        "additionalProperties": false
    });

    let op_lines = op_family_lines(&defs);
    let shared_line = shared_forms_line(&defs);

    let specs: Vec<(&str, String, Value, bool, bool)> = vec![
        (
            "create_sprite",
            [
                "Creates a new sprite (.aseprite on disk) and returns its sprite_id. Starts with frame 0 and \"Layer 1\".",
                r#"Fields: width, height (1..1024), name?, color_mode? ("rgba"|"indexed"|"grayscale"), palette? (preset or [hex...]), palette_lock?, background?, ops?, ops_path?, legend?, label?, preview?, export?."#,
                "Optional ops/ops_path runs atomically right after creation (rolled back on error); preview and export also work without ops. Without palette, an rgba sprite has none and takes any color. Presets: \"endesga-32\", \"pico-8\", \"sweetie-16\", \"db16\", \"db32\", \"gameboy\", \"grayscale-16\". Indexed mode inserts transparent at index 0 if the first color is opaque.",
                "Nothing is shaded, outlined, or recolored unless an op asks for it. Edit further with apply_ops.",
            ]
            .join("\n"),
            create_schema,
            false,
            false,
        ),
        (
            "import_file",
            [
                "Imports .aseprite/.ase, PNG, GIF, or PNG sprite sheet. Without sprite_id creates a new sprite (local .aseprite edits in place); with sprite_id adds as a top layer via as_layer {\"name\",\"frame\",\"x\",\"y\"} (or replaces palette for palette_gpl/palette_pal/palette_hex).".to_owned(),
                format!("Source (exactly one): path (<=25 MB), data_base64 (<={} KB), or from_sprite_id.", MAX_INLINE_BYTES / 1024),
                r#"spec.format: "auto"|"aseprite"|"png"|"gif"|{"sheet":{"frame_width","frame_height","padding","spacing","columns","rows","max_frames"}}|"palette_gpl"|"palette_pal"|"palette_hex". Pass preview? to render."#.to_owned(),
            ]
            .join("\n"),
            import_schema,
            false,
            false,
        ),
        (
            "apply_ops",
            [
                "Edits a sprite: applies a batch of operations as one undo step and saves the .aseprite file. The batch is atomic (if any operation fails, none apply) and runs in order, so later operations see the frames and layers earlier ones made.".to_owned(),
                drawing_method!().trim_end().to_owned(),
                r#"Each item is {"op": "<name>", ...fields}. Points are [x, y] from the top left (0, 0). A color is a hex string, "transparent", or {"index": n}. A layer is its id or exact name. frames is an index, a list, {"from", "to"}, {"tag"}, or "all". A target with "frames" in place of "frame" (default 0) repeats the operation on each of those frames. Any op with a target also takes layer (and frame or frames) directly in its place, and rect and ellipse take x, y, w, h in place of from and to."#.to_owned(),
                "Operations by family, as op(fields): required fields are plain, optional ones end in ?, and a field that is not a plain number, string, flag, or point shows its JSON form:".to_owned(),
                op_lines.join("\n"),
                shared_line,
                r#"Check your work: pass preview (true, or render_preview options such as {"frames": "all", "scale": 4}) to get a PNG of the result from the same call. Request one with every batch. The text result also says what changed (each cel, how many pixels, and their bounding box as [x, y, w, h]) and notes likely mistakes: colors outside the palette, a cel mostly overwritten, stray single pixels, a selection left active."#.to_owned(),
                r#"Gotchas: drawing on a hidden or locked layer (or one inside a hidden or locked group) fails until set_layer makes it visible and unlocked. In pixels_grid, "." and space leave the pixel unchanged unless mode is "replace". In indexed mode palette indexes may be shifted by one (see transparent_index). While a selection exists, drawing, effects, and transforms only touch selected pixels; deselect when done."#.to_owned(),
                format!(r#"Errors are {{"code", "message", "op_index", "details"}}: op_index is the failing operation and the message names the field path and the accepted forms. Nothing was applied, so fix that operation and send the batch again. At most {MAX_OPS} operations per batch."#),
                r##"Example request, showing the JSON forms rather than a look to copy: {"sprite_id": "spr_...", "ops": [{"op": "add_layer", "name": "shapes"}, {"op": "rect", "layer": "shapes", "x": 2, "y": 3, "w": 6, "h": 4, "color": "#808080", "filled": true}, {"op": "line", "target": {"layer": "shapes", "frame": 0}, "from": [2, 10], "to": [9, 12], "color": "#404040"}, {"op": "pixels_grid", "layer": "shapes", "x": 11, "y": 4, "rows": ["a.a", ".b."], "legend": {"a": "#404040", "b": "#c0c0c0"}}], "label": "forms", "preview": true}"##.to_owned(),
            ]
            .join("\n"),
            apply_ops_schema,
            false,
            false,
        ),
        (
            "render_preview",
            [
                r#"Renders a nearest-neighbor PNG preview. Styles: "inspect" (default: grid, rulers, checkerboard) and "clean" (no grid/rulers, flat background)."#,
                r#"Fields: frames?, layout? ("single"|"strip"|"grid"), scale? (1..16), style?, background?, rulers?, grid?, checkerboard?, frame_labels?, layers?, include_hidden?, onion? ({"prev","next"}), reference_path? (local PNG placed side-by-side; never imported)."#,
            ]
            .join("\n"),
            render_preview_schema,
            true,
            false,
        ),
        (
            "read_sprite",
            [
                r#"Reads sprite data. include: any of "structure", "palette", "pixels", "lint", "history" (default ["structure"])."#,
                r#"pixels: {"target": {"layer","frame"}, "region"?: {"x","y","w","h"}, "composite"?} (max 64x64; returns pixels_grid rows+legend)."#,
            ]
            .join("\n"),
            with_sprite_id(&defs, "ReadRequest", &[]),
            true,
            false,
        ),
        (
            "inspect_reference",
            "Read-only image info for a local PNG/JPG/WebP (with optional crop {x,y,w,h} or sheet cell {cols,rows,col,row} and optional target_size [w,h] proportion + 8-band silhouette profile): returns dimensions, foreground bbox/ratios, estimated pixel-art grid stride, hue-grouped dark->light color ramps, optional 3x3-median eyedropper (sample_points), and optional ruler-overlaid PNG (grid_overlay). Never imports pixels.".into(),
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "crop": { "type": "object" },
                    "cell": { "type": "object" },
                    "target_size": { "type": "array", "minItems": 2, "maxItems": 2, "items": { "type": "integer" } },
                    "sample_points": { "type": "array", "maxItems": 128, "items": { "type": "array" } },
                    "grid_overlay": { "type": "boolean" }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
            true,
            false,
        ),
        (
            "describe",
            "Looks up operations. query: a few plain words for what you want to do, such as \"circle\" or \"walk cycle\", ranked over ops, tools, and recipes. op: one op's exact fields. family: every op in a family. With no fields, lists families and workflow recipes.".into(),
            json!({
                "type": "object",
                "properties": {
                    "op": { "type": "string" },
                    "family": { "type": "string" },
                    "query": { "type": "string" }
                },
                "additionalProperties": false
            }),
            true,
            false,
        ),
        (
            "undo",
            "Undoes the newest step(s) (default steps=1, max 50) and updates the .aseprite file. Returns undone labels, undo/redo depth, summary, and palette.".into(),
            json!({
                "type": "object",
                "properties": {
                    "sprite_id": sprite_id_prop.clone(),
                    "steps": { "type": "integer", "minimum": 1, "maximum": 50 }
                },
                "required": ["sprite_id"],
                "additionalProperties": false
            }),
            false,
            false,
        ),
        (
            "redo",
            "Redoes the most recently undone step(s) (default steps=1, max 50) and updates the .aseprite file. Returns redone labels, undo/redo depth, summary, and palette.".into(),
            json!({
                "type": "object",
                "properties": {
                    "sprite_id": sprite_id_prop,
                    "steps": { "type": "integer", "minimum": 1, "maximum": 50 }
                },
                "required": ["sprite_id"],
                "additionalProperties": false
            }),
            false,
            false,
        ),
        (
            "export",
            [
                r#"Exports to the exports folder and returns absolute paths. format: "aseprite"|"png"|"gif"|"sheet"|"svg"."#,
                r#"Fields: format, filename?, frames?, layers?, scale? (1..16), sheet? ({layout, json ("hash"|"array"|false for no data file), border_padding, shape_padding, inner_padding, trim, extrude, split_layers, split_tags, filename_format})."#,
            ]
            .join("\n"),
            with_sprite_id(&defs, "ExportOptions", &["format"]),
            false,
            false,
        ),
        (
            "list_sprites",
            "Lists tracked local sprites (most recently used first): sprite_id, name, path, dimensions, frames, layers, timestamps.".into(),
            json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            true,
            false,
        ),
        (
            "delete_sprite",
            "Permanently removes a sprite, its undo history, and its owned .aseprite file (never deletes imported external .aseprite files).".into(),
            only_sprite_id,
            false,
            true,
        ),
    ];

    specs
        .into_iter()
        .map(|(name, description, mut input_schema, read_only, destructive)| {
            strip_deep_descriptions(&mut input_schema, 0);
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
    let result = dispatch_tool(store, name, loosen(args, ""));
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
        "create_sprite" => handle_create_sprite(store, obj),
        "import_file" => handle_import(store, obj),
        "apply_ops" => handle_apply_ops(store, obj),
        "render_preview" => handle_render_preview(store, obj),
        "read_sprite" => handle_read_sprite(store, obj),
        "inspect_reference" => handle_inspect_reference(obj),
        "describe" => handle_describe(obj),
        "undo" => handle_undo_redo(store, obj, true),
        "redo" => handle_undo_redo(store, obj, false),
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

fn opt_str<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, StoreError> {
    match obj.get(key) {
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(Value::Null) | None => Ok(None),
        Some(_) => Err(StoreError::invalid_input(format!("\"{key}\" must be a string."))),
    }
}

fn handle_import(store: &mut LocalStore, obj: &Map<String, Value>) -> Result<Value, StoreError> {
    for k in obj.keys() {
        if !matches!(k.as_str(), "path" | "data_base64" | "from_sprite_id" | "spec" | "sprite_id" | "as_layer" | "preview") {
            return Err(StoreError::invalid_input(format!(
                "Unknown field \"{k}\" in import_file. The fields are path, data_base64, from_sprite_id, spec, sprite_id, as_layer, preview."
            )));
        }
    }
    let preview_opts = preview_options_of(obj)?;
    let as_layer: Option<PasteSpec> = match obj.get("as_layer") {
        None | Some(Value::Null) => None,
        Some(val @ Value::Object(_)) => Some(parse_input(&val.to_string())?),
        Some(_) => return Err(StoreError::invalid_input("\"as_layer\" must be an object such as {\"name\": \"hero\", \"frame\": 0, \"x\": 4, \"y\": 4}.")),
    };

    let (spec, palette_format) = match obj.get("spec") {
        None | Some(Value::Null) => (None, None),
        Some(Value::Object(spec_obj)) => {
            let pfmt = match spec_obj.get("format").and_then(Value::as_str) {
                Some("palette_gpl") => Some(PaletteFileFormat::Gpl),
                Some("palette_pal") => Some(PaletteFileFormat::Pal),
                Some("palette_hex") => Some(PaletteFileFormat::Hex),
                _ => None,
            };
            if pfmt.is_some() {
                (None, pfmt)
            } else {
                let parsed: ImportSpec = parse_input(&Value::Object(spec_obj.clone()).to_string())?;
                (Some(parsed), None)
            }
        }
        Some(_) => return Err(StoreError::invalid_input("\"spec\" must be an object.")),
    };

    let imported = store.import_file(ImportRequest {
        path: opt_str(obj, "path")?,
        data_base64: opt_str(obj, "data_base64")?,
        from_sprite_id: opt_str(obj, "from_sprite_id")?,
        spec,
        palette_format,
        sprite_id: opt_str(obj, "sprite_id")?,
        as_layer,
    })?;
    let mut lines = Vec::new();
    if imported.reloaded_from_disk {
        lines.push(RELOAD_NOTE.into());
    }
    if imported.palette_replaced {
        lines.push(format!("Replaced the palette of sprite {} (one undo step).", imported.sprite_id));
    } else if let Some(pasted) = &imported.pasted {
        let layer = pasted.created.iter().find_map(|c| {
            let v = serde_json::to_value(c).ok()?;
            (v.get("kind").and_then(Value::as_str) == Some("layer")).then_some(v)
        });
        let name = layer.as_ref().and_then(|l| l.get("name")).and_then(Value::as_str).unwrap_or("");
        let id = layer.as_ref().and_then(|l| l.get("id")).map_or("?".to_owned(), Value::to_string);
        lines.push(format!("Added layer \"{name}\" (id {id}) to sprite {} (one undo step).", imported.sprite_id));
    } else {
        lines.push(format!("Imported as sprite {}.", imported.sprite_id));
    }
    lines.push(format!("File: {}", imported.path.display()));
    lines.push(format!("Sprite: {}", summary_line(&imported.summary)));
    match &imported.pasted {
        Some(pasted) => {
            lines.extend(report_lines(&pasted.report));
            if pasted.palette_changed {
                lines.push(palette_line(&imported.summary));
            }
        }
        None => lines.push(palette_line(&imported.summary)),
    }
    if !imported.warnings.is_empty() {
        lines.push(format!("Warnings: {}", imported.warnings.join(" ")));
    }
    let mut content = Vec::new();
    if let Some(opts) = preview_opts {
        // The import is done and saved, so a preview that fails is reported, not raised.
        match store.render_preview(&imported.sprite_id, &opts) {
            Ok((img, _, _)) => {
                content.push(json!({ "type": "image", "data": STANDARD.encode(&img.png), "mimeType": "image/png" }));
                lines.push(preview_line(&img));
            }
            Err(err) => lines.push(format!("The import was applied, but the preview failed: {}", err.to_json())),
        }
    }
    content.push(json!({ "type": "text", "text": lines.join("\n") }));
    Ok(json!({ "content": content }))
}

/// The `preview` argument of a tool: absent or false for none, true for the defaults, or an
/// object of render_preview options.
fn preview_options_of(obj: &Map<String, Value>) -> Result<Option<PreviewOptions>, StoreError> {
    match obj.get("preview") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(None),
        Some(Value::Bool(true)) => Ok(Some(PreviewOptions::default())),
        Some(val @ Value::Object(_)) => Ok(Some(parse_input(&val.to_string())?)),
        Some(_) => Err(StoreError::invalid_input(
            "\"preview\" must be true or an object of render_preview options such as {\"scale\": 8}.",
        )),
    }
}

const RELOAD_NOTE: &str = "Note: the .aseprite file was changed on disk (by Aseprite or another server), so it was reloaded as a new undo step. Layer ids may have changed: go by the summary, or use layer names.";

/// Maximum size of an `ops_path` JSON file (10 MiB).
const MAX_OPS_FILE_BYTES: u64 = 10 * 1024 * 1024;

/// Strips `//`, `#`, and `/* ... */` comments plus trailing commas outside JSON string literals.
fn strip_jsonc(input: &str) -> String {
    let mut no_comments = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let mut in_string = false;
    let mut escape = false;
    while i < chars.len() {
        let ch = chars[i];
        if in_string {
            no_comments.push(ch);
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if ch == '"' {
            in_string = true;
            no_comments.push(ch);
            i += 1;
            continue;
        }
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '#' {
            i += 1;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                if chars[i] == '\n' {
                    no_comments.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(chars.len());
            continue;
        }
        no_comments.push(ch);
        i += 1;
    }

    // Second pass: drop trailing commas immediately before `]` or `}` outside strings.
    let chars2: Vec<char> = no_comments.chars().collect();
    let mut out = String::with_capacity(chars2.len());
    i = 0;
    in_string = false;
    escape = false;
    while i < chars2.len() {
        let ch = chars2[i];
        if in_string {
            out.push(ch);
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == ',' {
            let mut j = i + 1;
            while j < chars2.len() && chars2[j].is_whitespace() {
                j += 1;
            }
            if j < chars2.len() && matches!(chars2[j], ']' | '}') {
                i += 1;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }

    // Third pass: wrap bare JS/JSON5 object keys (`{ key: ...`, `, key: ...`) in double quotes.
    let chars3: Vec<char> = out.chars().collect();
    let mut quoted = String::with_capacity(chars3.len() + 32);
    let mut last_sig: Option<char> = None;
    i = 0;
    in_string = false;
    escape = false;
    while i < chars3.len() {
        let ch = chars3[i];
        if in_string {
            quoted.push(ch);
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_string = false;
                last_sig = Some('"');
            }
            i += 1;
            continue;
        }
        if ch == '"' {
            in_string = true;
            quoted.push(ch);
            i += 1;
            continue;
        }
        let is_ident_start = ch.is_ascii_alphabetic() || ch == '_' || ch == '$';
        if is_ident_start && matches!(last_sig, Some('{') | Some(',')) {
            let start = i;
            let mut j = i + 1;
            while j < chars3.len()
                && (chars3[j].is_ascii_alphanumeric() || matches!(chars3[j], '_' | '$' | '-'))
            {
                j += 1;
            }
            let mut k = j;
            while k < chars3.len() && chars3[k].is_whitespace() {
                k += 1;
            }
            if k < chars3.len() && chars3[k] == ':' {
                quoted.push('"');
                for &c in &chars3[start..j] {
                    quoted.push(c);
                }
                quoted.push('"');
                last_sig = Some('"');
                i = j;
                continue;
            }
        }
        quoted.push(ch);
        if !ch.is_whitespace() {
            last_sig = Some(ch);
        }
        i += 1;
    }
    quoted
}

/// Pixel crop rectangle applied to a reference image.
#[derive(Clone, Copy)]
struct RefCrop {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

/// 0-indexed grid cell crop applied to a multi-character reference sprite sheet.
#[derive(Clone, Copy)]
struct RefCell {
    cols: u32,
    rows: u32,
    col: u32,
    row: u32,
}

fn parse_ref_crop(v: Option<&Value>, field: &str) -> Result<Option<RefCrop>, StoreError> {
    let Some(val) = v else { return Ok(None) };
    if val.is_null() {
        return Ok(None);
    }
    let obj = val
        .as_object()
        .ok_or_else(|| StoreError::invalid_input(format!("\"{field}\" must be an object {{x, y, w, h}}.")))?;
    let get_i32 = |k: &str| -> Result<i32, StoreError> {
        obj.get(k)
            .and_then(Value::as_i64)
            .map(|n| n as i32)
            .ok_or_else(|| StoreError::invalid_input(format!("\"{field}.{k}\" must be an integer.")))
    };
    let (x, y, w, h) = (get_i32("x")?, get_i32("y")?, get_i32("w")?, get_i32("h")?);
    if w <= 0 || h <= 0 {
        return Err(StoreError::invalid_input(format!("\"{field}\" w and h must be > 0.")));
    }
    Ok(Some(RefCrop { x, y, w, h }))
}

fn parse_ref_cell(v: Option<&Value>, field: &str) -> Result<Option<RefCell>, StoreError> {
    let Some(val) = v else { return Ok(None) };
    if val.is_null() {
        return Ok(None);
    }
    let obj = val
        .as_object()
        .ok_or_else(|| StoreError::invalid_input(format!("\"{field}\" must be an object {{cols, rows, col, row}}.")))?;
    let get_u32 = |k: &str| -> Result<u32, StoreError> {
        obj.get(k)
            .and_then(Value::as_u64)
            .map(|n| n as u32)
            .ok_or_else(|| StoreError::invalid_input(format!("\"{field}.{k}\" must be a non-negative integer.")))
    };
    let (cols, rows, col, row) = (get_u32("cols")?, get_u32("rows")?, get_u32("col")?, get_u32("row")?);
    if cols == 0 || rows == 0 {
        return Err(StoreError::invalid_input(format!("\"{field}\" cols and rows must be >= 1.")));
    }
    if col >= cols || row >= rows {
        return Err(StoreError::invalid_input(format!(
            "\"{field}\" col ({col}) must be < cols ({cols}) and row ({row}) must be < rows ({rows})."
        )));
    }
    Ok(Some(RefCell { cols, rows, col, row }))
}

/// Decodes a local PNG, JPEG, or WebP reference image into a `CanvasBuffer`, applying optional
/// pixel `crop` or grid `cell` slicing in memory. Never imports pixels into any sprite.
fn load_reference_canvas(
    path: &str,
    crop: Option<RefCrop>,
    cell: Option<RefCell>,
) -> Result<CanvasBuffer, StoreError> {
    if crop.is_some() && cell.is_some() {
        return Err(StoreError::invalid_input(
            "Give at most one of crop/reference_crop or cell/reference_cell.",
        ));
    }
    let bytes = std::fs::read(path)
        .map_err(|e| StoreError::invalid_input(format!("Cannot read reference \"{path}\": {e}")))?;
    let full = match decode_png_canvas(&bytes) {
        Ok(buf) => buf,
        Err(_) => {
            let dyn_img = image::load_from_memory(&bytes).map_err(|e| {
                StoreError::invalid_input(format!(
                    "Reference \"{path}\" must be a valid PNG, JPEG, or WebP image: {e}"
                ))
            })?;
            let rgba = dyn_img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let mut buf = CanvasBuffer::new(w, h)
                .map_err(|e| StoreError::internal(format!("Could not allocate reference buffer: {e}")))?;
            for (y, row) in rgba.rows().enumerate() {
                for (x, p) in row.enumerate() {
                    buf.set_pixel(x as i32, y as i32, Rgba::new(p[0], p[1], p[2], p[3]));
                }
            }
            buf
        }
    };
    let (fw, fh) = (full.width() as i32, full.height() as i32);
    let rect = if let Some(c) = crop {
        let x0 = c.x.clamp(0, fw.saturating_sub(1));
        let y0 = c.y.clamp(0, fh.saturating_sub(1));
        let x1 = (c.x + c.w).clamp(x0 + 1, fw);
        let y1 = (c.y + c.h).clamp(y0 + 1, fh);
        Some((x0, y0, (x1 - x0) as u32, (y1 - y0) as u32))
    } else if let Some(c) = cell {
        let x0 = ((c.col as i64 * fw as i64) / c.cols as i64) as i32;
        let x1 = (((c.col + 1) as i64 * fw as i64) / c.cols as i64) as i32;
        let y0 = ((c.row as i64 * fh as i64) / c.rows as i64) as i32;
        let y1 = (((c.row + 1) as i64 * fh as i64) / c.rows as i64) as i32;
        Some((x0, y0, (x1 - x0).max(1) as u32, (y1 - y0).max(1) as u32))
    } else {
        None
    };
    let Some((x0, y0, cw, ch)) = rect else {
        return Ok(full);
    };
    let mut sub = CanvasBuffer::new(cw, ch)
        .map_err(|e| StoreError::internal(format!("Could not allocate cropped reference buffer: {e}")))?;
    for y in 0..ch as i32 {
        for x in 0..cw as i32 {
            sub.set_pixel(x, y, full.get_pixel(x0 + x, y0 + y));
        }
    }
    Ok(sub)
}

/// Parsed preview configuration for `apply_ops` and `create_sprite` batches.
struct BatchPreviewSpec {
    primary: PreviewOptions,
    both: bool,
    reference_path: Option<String>,
    reference_crop: Option<RefCrop>,
    reference_cell: Option<RefCell>,
}

fn batch_preview_of(obj: &Map<String, Value>) -> Result<Option<BatchPreviewSpec>, StoreError> {
    match obj.get("preview") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(None),
        Some(Value::Bool(true)) => Ok(Some(BatchPreviewSpec {
            primary: PreviewOptions::default(),
            both: false,
            reference_path: None,
            reference_crop: None,
            reference_cell: None,
        })),
        Some(Value::String(s)) if s == "both" => Ok(Some(BatchPreviewSpec {
            primary: PreviewOptions {
                style: sprite_engine::render::PreviewStyle::Inspect,
                ..PreviewOptions::default()
            },
            both: true,
            reference_path: None,
            reference_crop: None,
            reference_cell: None,
        })),
        Some(Value::Object(m)) => {
            let mut copy = m.clone();
            let mut both = match copy.remove("both") {
                None | Some(Value::Null) | Some(Value::Bool(false)) => false,
                Some(Value::Bool(true)) => true,
                Some(_) => {
                    return Err(StoreError::invalid_input("\"preview.both\" must be a boolean."))
                }
            };
            let reference_path = match copy.remove("reference_path") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s),
                Some(_) => {
                    return Err(StoreError::invalid_input(
                        "\"preview.reference_path\" must be a string path to a local PNG/JPG/WebP image.",
                    ))
                }
            };
            let reference_crop = parse_ref_crop(copy.remove("reference_crop").as_ref(), "preview.reference_crop")?;
            let reference_cell = parse_ref_cell(copy.remove("reference_cell").as_ref(), "preview.reference_cell")?;
            if copy.get("style").and_then(Value::as_str) == Some("both") {
                both = true;
                copy.insert("style".into(), Value::String("inspect".into()));
            }
            let primary: PreviewOptions = if copy.is_empty() {
                PreviewOptions::default()
            } else {
                parse_input(&Value::Object(copy).to_string())?
            };
            Ok(Some(BatchPreviewSpec {
                primary,
                both,
                reference_path,
                reference_crop,
                reference_cell,
            }))
        }
        Some(_) => Err(StoreError::invalid_input(
            "\"preview\" must be true, \"both\", or an object of render_preview options (plus optional both, reference_path, reference_crop, reference_cell).",
        )),
    }
}

fn expand_ops_envelope(obj: &Map<String, Value>) -> Result<Map<String, Value>, StoreError> {
    let source_count = usize::from(obj.contains_key("ops"))
        + usize::from(obj.contains_key("ops_path"))
        + usize::from(obj.contains_key("ops_jsonc"));
    if source_count > 1 {
        return Err(StoreError::invalid_input(
            "Give exactly one of \"ops\", \"ops_path\", or \"ops_jsonc\".",
        ));
    }
    let (text, source_label) = if let Some(path_val) = obj.get("ops_path") {
        let path_str = path_val
            .as_str()
            .ok_or_else(|| StoreError::invalid_input("\"ops_path\" must be a string path."))?;
        let meta = std::fs::metadata(path_str)
            .map_err(|e| StoreError::invalid_input(format!("Cannot read ops_path \"{path_str}\": {e}")))?;
        if meta.len() > MAX_OPS_FILE_BYTES {
            return Err(StoreError::limit_exceeded(
                format!("ops_path exceeds {MAX_OPS_FILE_BYTES} bytes."),
                json!({ "limit": MAX_OPS_FILE_BYTES, "size": meta.len() }),
            ));
        }
        let text = std::fs::read_to_string(path_str)
            .map_err(|e| StoreError::invalid_input(format!("Cannot read ops_path \"{path_str}\": {e}")))?;
        (text, format!("ops_path \"{path_str}\""))
    } else if let Some(jsonc_val) = obj.get("ops_jsonc") {
        let text = jsonc_val
            .as_str()
            .ok_or_else(|| StoreError::invalid_input("\"ops_jsonc\" must be a string."))?;
        if text.len() as u64 > MAX_OPS_FILE_BYTES {
            return Err(StoreError::limit_exceeded(
                format!("ops_jsonc exceeds {MAX_OPS_FILE_BYTES} bytes."),
                json!({ "limit": MAX_OPS_FILE_BYTES, "size": text.len() }),
            ));
        }
        (text.to_owned(), "ops_jsonc".to_owned())
    } else {
        return Ok(obj.clone());
    };

    let cleaned = strip_jsonc(&text);
    let parsed: Value = serde_json::from_str(&cleaned)
        .map_err(|e| StoreError::invalid_input(format!("Invalid JSON/JSONC in {source_label}: {e}")))?;
    let mut merged = match parsed {
        Value::Array(_) => {
            let mut m = Map::new();
            m.insert("ops".into(), parsed);
            m
        }
        Value::Object(m) => {
            if !m.contains_key("ops") {
                return Err(StoreError::invalid_input(format!(
                    "{source_label} JSON object must contain an \"ops\" array."
                )));
            }
            if m.contains_key("ops_path") || m.contains_key("ops_jsonc") {
                return Err(StoreError::invalid_input(format!(
                    "{source_label} cannot nest \"ops_path\" or \"ops_jsonc\"."
                )));
            }
            if let Some(leg) = m.get("legend") {
                if !leg.is_null() && !leg.is_object() {
                    return Err(StoreError::invalid_input(format!(
                        "{source_label} \"legend\" must be an object mapping single characters to colors."
                    )));
                }
            }
            m
        }
        _ => {
            return Err(StoreError::invalid_input(format!(
                "{source_label} must contain a JSON/JSONC array of ops or a request object with \"ops\"."
            )))
        }
    };

    for (k, v) in obj {
        if k == "ops_path" || k == "ops_jsonc" {
            continue;
        }
        if k == "legend" {
            match (merged.get_mut("legend"), v) {
                (_, Value::Null) => {}
                (Some(Value::Object(base)), Value::Object(over)) => {
                    for (lk, lv) in over {
                        base.insert(lk.clone(), lv.clone());
                    }
                }
                _ => {
                    merged.insert(k.clone(), v.clone());
                }
            }
        } else {
            merged.insert(k.clone(), v.clone());
        }
    }
    Ok(merged)
}

/// Unwraps accidentally double-quoted single-char legend keys (e.g. `"\"0\""` -> `"0"`, `"\".\""` -> `"."`).
fn normalize_legend_map(map: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::with_capacity(map.len());
    for (k, v) in map {
        let key = if k.len() >= 3 && k.starts_with('"') && k.ends_with('"') {
            let inner = &k[1..k.len() - 1];
            if inner.chars().count() == 1 {
                inner.to_owned()
            } else {
                k.clone()
            }
        } else {
            k.clone()
        };
        out.insert(key, v.clone());
    }
    out
}

fn load_ops_and_legend(
    obj: &Map<String, Value>,
    cached_legend: Option<&Map<String, Value>>,
) -> Result<(Value, Option<Map<String, Value>>), StoreError> {
    let expanded = expand_ops_envelope(obj)?;
    let mut ops_val = expanded
        .get("ops")
        .cloned()
        .ok_or_else(|| StoreError::invalid_input("One of \"ops\", \"ops_path\", or \"ops_jsonc\" is required."))?;

    let mut batch_legend: Option<Map<String, Value>> = None;
    if let Some(leg_val) = expanded.get("legend") {
        match leg_val {
            Value::Null => {}
            Value::Object(lm) => {
                batch_legend = Some(normalize_legend_map(lm));
            }
            _ => {
                return Err(StoreError::invalid_input(
                    "\"legend\" must be an object mapping single characters to colors.",
                ))
            }
        }
    }

    let mut merged_shared: Option<Map<String, Value>> = cached_legend.cloned();
    if let Some(bl) = &batch_legend {
        let target = merged_shared.get_or_insert_with(Map::new);
        for (k, v) in bl {
            target.insert(k.clone(), v.clone());
        }
    }

    if let Value::Array(items) = &mut ops_val {
        for item in items.iter_mut() {
            if let Value::Object(op_obj) = item {
                if op_obj.get("op").and_then(Value::as_str) == Some("pixels_grid") {
                    if let Some(Value::Object(existing)) = op_obj.get("legend").cloned() {
                        let mut norm = normalize_legend_map(&existing);
                        if let Some(shared) = &merged_shared {
                            for (k, v) in shared {
                                norm.entry(k.clone()).or_insert_with(|| v.clone());
                            }
                        }
                        op_obj.insert("legend".into(), Value::Object(norm));
                    } else if matches!(op_obj.get("legend"), None | Some(Value::Null)) {
                        if let Some(shared) = &merged_shared {
                            op_obj.insert("legend".into(), Value::Object(shared.clone()));
                        }
                    }
                }
            }
        }
    }
    Ok((ops_val, batch_legend))
}

fn with_side_by_side_ref(
    png_bytes: &[u8],
    ref_path: &str,
    crop: Option<RefCrop>,
    cell: Option<RefCell>,
    scale: u8,
) -> Result<(Vec<u8>, String), StoreError> {
    let ref_buf = load_reference_canvas(ref_path, crop, cell)?;
    let prev_buf = decode_png_canvas(png_bytes)
        .map_err(|e| StoreError::internal(format!("Failed to decode rendered preview PNG: {e}")))?;
    let combined = compose_side_by_side(&prev_buf, &ref_buf)?;
    let desc = format!(
        "Preview (left) side-by-side with reference (right): {}x{} PNG (preview scale {scale}).",
        combined.width(),
        combined.height()
    );
    let encoded = encode_png_compact(&combined)
        .map_err(|e| StoreError::internal(format!("Failed to encode side-by-side PNG: {e}")))?;
    Ok((encoded, desc))
}

/// What `create_sprite` was asked for besides operations when it was given none: remembers the
/// legend and returns the preview and export content.
fn blank_sprite_extras(store: &mut LocalStore, id: &str, asked: &Map<String, Value>) -> Result<Vec<Value>, StoreError> {
    match asked.get("legend") {
        None | Some(Value::Null) => {}
        Some(Value::Object(legend)) => store.update_sprite_legend(id, &normalize_legend_map(legend)),
        Some(_) => return Err(StoreError::invalid_input("\"legend\" must be an object mapping single characters to colors.")),
    }
    let mut results = Vec::new();
    if let Some(spec) = batch_preview_of(asked)? {
        let mut opts = asked.get("preview").and_then(Value::as_object).cloned().unwrap_or_default();
        opts.remove("both");
        if spec.both {
            opts.insert("style".into(), json!("inspect"));
        }
        opts.insert("sprite_id".into(), json!(id));
        results.push(handle_render_preview(store, &opts)?);
        if spec.both {
            opts.insert("style".into(), json!("clean"));
            results.push(handle_render_preview(store, &opts)?);
        }
    }
    match asked.get("export") {
        None | Some(Value::Null) => {}
        Some(Value::Object(export)) => {
            let mut opts = export.clone();
            opts.insert("sprite_id".into(), json!(id));
            results.push(handle_export(store, &opts)?);
        }
        Some(_) => return Err(StoreError::invalid_input("\"export\" must be an object matching the export tool options.")),
    }
    Ok(results.iter().filter_map(|r| r["content"].as_array()).flatten().cloned().collect())
}

fn handle_create_sprite(store: &mut LocalStore, obj: &Map<String, Value>) -> Result<Value, StoreError> {
    let merged = expand_ops_envelope(obj)?;
    let mut create_obj = Map::new();
    let mut batch_obj = Map::new();
    let mut initial_layers: Option<Vec<String>> = None;
    for (k, v) in &merged {
        if k == "layers" {
            let arr = v.as_array().ok_or_else(|| {
                StoreError::invalid_input("\"layers\" must be a non-empty array of layer names.")
            })?;
            if arr.is_empty() || arr.len() > 64 {
                return Err(StoreError::invalid_input(
                    "\"layers\" must contain between 1 and 64 layer names.",
                ));
            }
            let mut names = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or_else(|| {
                    StoreError::invalid_input("each entry in \"layers\" must be a string layer name.")
                })?;
                names.push(s.to_owned());
            }
            initial_layers = Some(names);
        } else if matches!(k.as_str(), "ops" | "ops_path" | "ops_jsonc" | "legend" | "label" | "preview" | "export") {
            batch_obj.insert(k.clone(), v.clone());
        } else {
            create_obj.insert(k.clone(), v.clone());
        }
    }
    if let Some(names) = initial_layers {
        let mut setup_ops = Vec::with_capacity(names.len());
        setup_ops.push(json!({ "op": "rename_layer", "layer": "Layer 1", "name": names[0] }));
        for name in &names[1..] {
            setup_ops.push(json!({ "op": "add_layer", "name": name }));
        }
        match batch_obj.get_mut("ops") {
            Some(Value::Array(existing)) => {
                setup_ops.append(existing);
                *existing = setup_ops;
            }
            None => {
                batch_obj.insert("ops".into(), Value::Array(setup_ops));
            }
            Some(_) => {}
        }
    }
    // An empty list of operations is the same as none.
    if batch_obj.get("ops").and_then(Value::as_array).is_some_and(Vec::is_empty) {
        batch_obj.remove("ops");
    }
    let has_batch = batch_obj.contains_key("ops")
        || batch_obj.contains_key("ops_path")
        || batch_obj.contains_key("ops_jsonc");
    let spec: CreateSpec = parse_input(&Value::Object(create_obj).to_string())?;
    let created = store.create_sprite(&spec)?;
    if !has_batch {
        let mut lines = vec![
            format!("Created sprite {}.", created.sprite_id),
            format!("File: {}", created.path.display()),
            format!("Sprite: {}", summary_line(&created.summary)),
            palette_line(&created.summary),
        ];
        if batch_obj.get("label").is_some_and(|l| !l.is_null()) {
            lines.push("Note: label names an undo step. Nothing was drawn, so there is no step to name.".into());
        }
        lines.push("Next: draw with apply_ops (preview: \"both\" or {\"both\": true, \"reference_path\": \"...\"}).".into());
        let mut content = vec![json!({ "type": "text", "text": lines.join("\n") })];
        match blank_sprite_extras(store, &created.sprite_id, &batch_obj) {
            Ok(extras) => content.extend(extras),
            Err(err) => {
                let _ = store.delete_sprite(&created.sprite_id);
                return Err(err);
            }
        }
        return Ok(json!({ "content": content }));
    }
    let header = vec![
        format!("Created sprite {}.", created.sprite_id),
        format!("File: {}", created.path.display()),
    ];
    match apply_ops_to_sprite(store, &created.sprite_id, &batch_obj, Some(header)) {
        Ok(res) => Ok(res),
        Err(err) => {
            let _ = store.delete_sprite(&created.sprite_id);
            Err(err)
        }
    }
}

fn handle_apply_ops(store: &mut LocalStore, obj: &Map<String, Value>) -> Result<Value, StoreError> {
    let merged = expand_ops_envelope(obj)?;
    for k in merged.keys() {
        if !matches!(k.as_str(), "sprite_id" | "ops" | "ops_path" | "ops_jsonc" | "legend" | "label" | "dry_run" | "preview" | "export") {
            return Err(StoreError::invalid_input(format!(
                "Unknown field \"{k}\" in apply_ops. The fields are sprite_id, ops, ops_path, ops_jsonc, legend, label, dry_run, preview, export."
            )));
        }
    }
    let id = sprite_id_of(&merged)?;
    apply_ops_to_sprite(store, &id, &merged, None)
}

/// Simple edit distance for suggesting closest valid op names on typos.
fn edit_distance(a: &str, b: &str) -> usize {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=bc.len()).collect();
    let mut curr = vec![0usize; bc.len() + 1];
    for (i, &ca) in ac.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in bc.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[bc.len()]
}

/// Enriches a failed `parse_ops` error with the exact schema-generated op signature (or closest
/// matching op names + signatures when the op name itself is unknown) so agents recover in 1 turn.
fn enrich_ops_parse_error(ops_val: &Value, mut err: StoreError) -> StoreError {
    let Some(idx) = err.op_index else {
        return err;
    };
    let Some(op_name) = ops_val
        .as_array()
        .and_then(|arr| arr.get(idx))
        .and_then(|v| v.get("op"))
        .and_then(Value::as_str)
    else {
        return err;
    };
    let root = serde_json::to_value(engine_schema()).unwrap_or(Value::Null);
    let Some(defs) = root.get("definitions").and_then(Value::as_object) else {
        return err;
    };
    let shared = shared_field_forms(defs);
    let names = schema_op_names(defs);
    if names.contains(&op_name) {
        let sig = op_signature(defs, &shared, op_name);
        err.message = format!("{}\nSignature: {sig}", err.message);
    } else {
        let mut ranked: Vec<(usize, &str)> = names
            .iter()
            .map(|&cand| {
                let sub_bonus = usize::from(cand.contains(op_name) || op_name.contains(cand));
                let dist = edit_distance(op_name, cand).saturating_sub(sub_bonus * 3);
                (dist, cand)
            })
            .collect();
        ranked.sort_by_key(|&(d, n)| (d, n));
        let mut close = ops_called(op_name);
        for (_, cand) in ranked.into_iter().filter(|&(d, _)| d <= 6) {
            if !close.contains(&cand) {
                close.push(cand);
            }
        }
        let suggestions: Vec<String> = close.into_iter().take(3).map(|cand| op_signature(defs, &shared, cand)).collect();
        if !suggestions.is_empty() {
            err.message = format!(
                "{}\nDid you mean:\n  - {}",
                err.message,
                suggestions.join("\n  - ")
            );
        }
    }
    err
}

fn collect_uneven_grid_notes(ops_val: &Value) -> Vec<String> {
    let mut notes = Vec::new();
    let Some(items) = ops_val.as_array() else {
        return notes;
    };
    for (idx, item) in items.iter().enumerate() {
        let Some(op_obj) = item.as_object() else { continue };
        if op_obj.get("op").and_then(Value::as_str) != Some("pixels_grid") {
            continue;
        }
        let Some(rows) = op_obj.get("rows").and_then(Value::as_array) else { continue };
        if rows.len() < 2 {
            continue;
        }
        let Some(w0) = rows[0].as_str().map(|s| s.chars().count()) else { continue };
        let bad: Vec<String> = rows
            .iter()
            .enumerate()
            .skip(1)
            .filter_map(|(r, v)| {
                let len = v.as_str()?.chars().count();
                (len != w0).then(|| format!("row {r}={len}"))
            })
            .take(8)
            .collect();
        if !bad.is_empty() {
            let layer = op_obj
                .get("target")
                .and_then(|t| t.get("layer"))
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_else(|| "?".into());
            notes.push(format!(
                "Note: pixels_grid op #{idx} (layer '{layer}') has uneven row widths (row 0={w0}: {}).",
                bad.join(", ")
            ));
        }
    }
    notes
}

fn apply_ops_to_sprite(
    store: &mut LocalStore,
    id: &str,
    obj: &Map<String, Value>,
    header_lines: Option<Vec<String>>,
) -> Result<Value, StoreError> {
    let cached_legend = store.sprite_legend(id).cloned();
    let (ops_val, batch_legend) = load_ops_and_legend(obj, cached_legend.as_ref())?;
    let uneven_notes = collect_uneven_grid_notes(&ops_val);
    let ops = parse_ops(&ops_val.to_string()).map_err(|e| enrich_ops_parse_error(&ops_val, e.into()))?;
    let label = opt_str(obj, "label")?;
    let dry_run = match obj.get("dry_run") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(StoreError::invalid_input("\"dry_run\" must be a boolean.")),
    };
    let export_opts = match obj.get("export") {
        None | Some(Value::Null) => None,
        Some(Value::Object(exp_obj)) => {
            if dry_run {
                return Err(StoreError::invalid_input("\"export\" cannot be combined with \"dry_run\": true."));
            }
            Some(parse_export_options(exp_obj)?)
        }
        Some(_) => {
            return Err(StoreError::invalid_input(
                "\"export\" must be an object matching the export tool options.",
            ))
        }
    };
    let mut batch_preview = batch_preview_of(obj)?;
    // When building a triptych [inspect | clean | reference], lock both inspect and clean to one shared scale
    // so horizontal y coordinates align pixel-for-pixel across all 3 panels.
    if let Some(bp) = batch_preview.as_mut() {
        if bp.both && bp.reference_path.is_some() && bp.primary.scale.is_none() {
            let doc_dim = store
                .list_sprites()
                .into_iter()
                .find(|s| s.sprite_id == id)
                .map(|s| s.width.max(s.height))
                .unwrap_or(64)
                .max(1);
            // Fit 3 panels + ruler + separators comfortably within ~1200 px wide (scale 1..=8).
            let chosen = ((1200u32.saturating_sub(48)) / (3 * doc_dim)).clamp(1, 8);
            bp.primary.scale = Some(chosen);
        }
    }
    let primary_opts = batch_preview.as_ref().map(|p| &p.primary);

    if dry_run {
        let clean_opts = batch_preview.as_ref().filter(|bp| bp.both).map(|bp| PreviewOptions {
            style: sprite_engine::render::PreviewStyle::Clean,
            scale: if bp.reference_path.is_some() { bp.primary.scale } else { None },
            frames: bp.primary.frames.clone(),
            layout: bp.primary.layout,
            background: bp.primary.background.clone(),
            layers: bp.primary.layers.clone(),
            include_hidden: bp.primary.include_hidden,
            ..PreviewOptions::default()
        });
        let dr = store.dry_run_ops(id, &ops, label, primary_opts, clean_opts.as_ref())?;
        let mut lines = vec![format!(
            "[DRY RUN — nothing saved] Simulated {} operation{}.",
            dr.result.applied,
            if dr.result.applied == 1 { "" } else { "s" }
        )];
        if !dr.result.created.is_empty() {
            let created_json = serde_json::to_string(&dr.result.created).unwrap_or_default();
            lines.push(format!("Would create: {created_json}"));
        }
        lines.extend(report_lines(&dr.result.report));
        lines.extend(uneven_notes);
        lines.push(format!("Sprite (simulated): {}", summary_line(&dr.result.summary)));
        if !dr.bounds.is_empty() {
            lines.push("Layer bounds (frame 0, simulated):".into());
            for (name, [x0, y0, x1, y1]) in dr.bounds {
                let w = x1 - x0 + 1;
                let h = y1 - y0 + 1;
                let cx = (x0 + x1) as f32 / 2.0;
                let cy = (y0 + y1) as f32 / 2.0;
                lines.push(format!("  {name}: x={x0}..{x1} (w={w}, cx={cx:.1}) y={y0}..{y1} (h={h}, cy={cy:.1})"));
            }
        }
        if let Some(lint) = dr.lint {
            lines.push(format_compact_lint_line(None, id, &lint));
        }
        let mut content = Vec::new();
        if let (Some(img), Some(bp)) = (dr.preview, batch_preview) {
            if bp.both {
                if let (Some(clean_img), Some(ref_path)) = (dr.clean_preview.as_ref(), bp.reference_path.as_deref()) {
                    if let Ok(ref_buf) = load_reference_canvas(ref_path, bp.reference_crop, bp.reference_cell) {
                        if let (Ok(ib), Ok(cb)) = (decode_png_canvas(&img.png), decode_png_canvas(&clean_img.png)) {
                            let top_pad = ib.height().saturating_sub(cb.height());
                            if let Ok(combined) = compose_triptych(&ib, &cb, &ref_buf, top_pad, img.scale) {
                                if let Ok(enc) = encode_png_compact(&combined) {
                                    content.push(json!({ "type": "image", "data": STANDARD.encode(&enc), "mimeType": "image/png" }));
                                    lines.push(format!("Dry-run triptych: {}x{} PNG (scale {}).", combined.width(), combined.height(), img.scale));
                                }
                            }
                        }
                    }
                } else {
                    content.push(json!({ "type": "image", "data": STANDARD.encode(&img.png), "mimeType": "image/png" }));
                    lines.push(preview_line(&img));
                }
            } else {
                content.push(json!({ "type": "image", "data": STANDARD.encode(&img.png), "mimeType": "image/png" }));
                lines.push(preview_line(&img));
            }
        }
        content.push(json!({ "type": "text", "text": lines.join("\n") }));
        return Ok(json!({ "content": content }));
    }

    let outcome = store.apply_ops(id, &ops, label, primary_opts)?;
    if let Some(bl) = &batch_legend {
        store.update_sprite_legend(id, bl);
    }
    let (undo_depth, redo_depth) = store.history_depth(id);
    let mut lines = header_lines.unwrap_or_default();
    if outcome.reloaded_from_disk {
        lines.push(RELOAD_NOTE.into());
    }
    let label_str = label.map(|l| format!(" \"{l}\"")).unwrap_or_default();
    let n = outcome.result.applied;
    lines.push(format!(
        "Applied {n} operation{} as one undo step{label_str}. (History: undo={undo_depth}, redo={redo_depth})",
        if n == 1 { "" } else { "s" }
    ));
    if !outcome.result.created.is_empty() {
        let created_json = serde_json::to_string(&outcome.result.created).unwrap_or_default();
        lines.push(format!("Created: {created_json}"));
    }
    lines.extend(report_lines(&outcome.result.report));
    lines.extend(uneven_notes);
    if lines.iter().all(|l| !l.starts_with("File: ")) {
        lines.push(format!("File: {}", outcome.path.display()));
    }
    lines.push(format!("Sprite: {}", summary_line(&outcome.result.summary)));
    if outcome.result.palette_changed {
        lines.push(palette_line(&outcome.result.summary));
    }
    if let Ok(bounds) = store.layer_bounds_frame0(id) {
        if !bounds.is_empty() {
            lines.push("Layer bounds (frame 0):".into());
            for (name, [x0, y0, x1, y1]) in bounds {
                let w = x1 - x0 + 1;
                let h = y1 - y0 + 1;
                let cx = (x0 + x1) as f32 / 2.0;
                let cy = (y0 + y1) as f32 / 2.0;
                lines.push(format!("  {name}: x={x0}..{x1} (w={w}, cx={cx:.1}) y={y0}..{y1} (h={h}, cy={cy:.1})"));
            }
        }
    }

    let mut content = Vec::new();
    if let (Some(img), Some(bp)) = (outcome.preview, batch_preview) {
        if !bp.both {
            if let Some(ref_path) = &bp.reference_path {
                match with_side_by_side_ref(&img.png, ref_path, bp.reference_crop, bp.reference_cell, img.scale) {
                    Ok((encoded, desc)) => {
                        content.push(json!({ "type": "image", "data": STANDARD.encode(&encoded), "mimeType": "image/png" }));
                        lines.push(desc);
                    }
                    Err(err) => {
                        content.push(json!({ "type": "image", "data": STANDARD.encode(&img.png), "mimeType": "image/png" }));
                        lines.push(preview_line(&img));
                        lines.push(format!("reference_path failed: {}", err.to_json()));
                    }
                }
            } else {
                content.push(json!({ "type": "image", "data": STANDARD.encode(&img.png), "mimeType": "image/png" }));
                lines.push(preview_line(&img));
            }
        } else {
            let clean_scale = if bp.reference_path.is_some() { Some(img.scale.into()) } else { None };
            let clean_opts = PreviewOptions {
                style: sprite_engine::render::PreviewStyle::Clean,
                scale: clean_scale,
                frames: bp.primary.frames.clone(),
                layout: bp.primary.layout,
                background: bp.primary.background.clone(),
                layers: bp.primary.layers.clone(),
                include_hidden: bp.primary.include_hidden,
                ..PreviewOptions::default()
            };
            match store.render_preview(id, &clean_opts) {
                Ok((clean_img, _, _)) => {
                    if let Some(ref_path) = &bp.reference_path {
                        let ref_res = load_reference_canvas(ref_path, bp.reference_crop, bp.reference_cell);
                        match ref_res {
                            Ok(ref_buf) => {
                                let inspect_buf = decode_png_canvas(&img.png)
                                    .map_err(|e| StoreError::internal(format!("Failed to decode inspect PNG: {e}")))?;
                                let clean_buf = decode_png_canvas(&clean_img.png)
                                    .map_err(|e| StoreError::internal(format!("Failed to decode clean PNG: {e}")))?;
                                let top_pad = inspect_buf.height().saturating_sub(clean_buf.height());
                                let combined = compose_triptych(&inspect_buf, &clean_buf, &ref_buf, top_pad, img.scale)?;
                                let encoded = encode_png_compact(&combined)
                                    .map_err(|e| StoreError::internal(format!("Failed to encode triptych PNG: {e}")))?;
                                content.push(json!({ "type": "image", "data": STANDARD.encode(&encoded), "mimeType": "image/png" }));
                                lines.push(format!(
                                    "Triptych [inspect | clean | reference ({}x{})]: {}x{} PNG (scale {}). Horizontal y coordinates on the left ruler align across all 3 panels.",
                                    ref_buf.width(),
                                    ref_buf.height(),
                                    combined.width(),
                                    combined.height(),
                                    img.scale
                                ));
                            }
                            Err(err) => {
                                content.push(json!({ "type": "image", "data": STANDARD.encode(&img.png), "mimeType": "image/png" }));
                                lines.push(preview_line(&img));
                                content.push(json!({ "type": "image", "data": STANDARD.encode(&clean_img.png), "mimeType": "image/png" }));
                                lines.push(format!("Clean {}", preview_line(&clean_img)));
                                lines.push(format!("reference_path failed: {}", err.to_json()));
                            }
                        }
                    } else {
                        content.push(json!({ "type": "image", "data": STANDARD.encode(&img.png), "mimeType": "image/png" }));
                        lines.push(preview_line(&img));
                        content.push(json!({ "type": "image", "data": STANDARD.encode(&clean_img.png), "mimeType": "image/png" }));
                        lines.push(format!("Clean {}", preview_line(&clean_img)));
                    }
                }
                Err(err) => {
                    content.push(json!({ "type": "image", "data": STANDARD.encode(&img.png), "mimeType": "image/png" }));
                    lines.push(preview_line(&img));
                    lines.push(format!("Clean preview failed: {}", err.to_json()));
                }
            }
        }
        // Attach a compact 1-line lint summary whenever a preview is rendered to avoid extra read_sprite round-trips.
        if let Ok((read_res, _)) = store.read_sprite(
            id,
            &ReadRequest {
                include: vec![ReadInclude::Lint],
                pixels: None,
            },
        ) {
            if let Some(lint) = read_res.lint {
                let mut issues = Vec::new();
                if lint.off_palette_count > 0 {
                    let ex: Vec<String> = lint.off_palette.iter().take(4).cloned().collect();
                    issues.push(format!("{} off-palette [{}]", lint.off_palette_count, ex.join(", ")));
                }
                if !lint.near_duplicate_colors.is_empty() {
                    let ex: Vec<String> = lint
                        .near_duplicate_colors
                        .iter()
                        .take(3)
                        .map(|[a, b]| format!("{a}~{b}"))
                        .collect();
                    issues.push(format!("{} near-dup [{}]", lint.near_duplicate_colors.len(), ex.join(", ")));
                }
                let mut fmt_pt = |p: &sprite_engine::lint::FramePixel| -> String {
                    match store.topmost_layer_at(id, p.frame, p.x, p.y) {
                        Some(layer) => format!("({},{})@{layer}", p.x, p.y),
                        None => format!("({},{})", p.x, p.y),
                    }
                };
                if lint.isolated_pixel_count > 0 {
                    let ex: Vec<String> = lint
                        .isolated_pixels
                        .iter()
                        .take(4)
                        .map(&mut fmt_pt)
                        .collect();
                    issues.push(format!("{} isolated [{}]", lint.isolated_pixel_count, ex.join(", ")));
                }
                if lint.edge_bump_count > 0 {
                    let ex: Vec<String> = lint
                        .edge_bumps
                        .iter()
                        .take(4)
                        .map(&mut fmt_pt)
                        .collect();
                    issues.push(format!("{} edge bumps [{}]", lint.edge_bump_count, ex.join(", ")));
                }
                if lint.banding_count > 0 {
                    let ex: Vec<String> = lint
                        .banding
                        .iter()
                        .take(4)
                        .map(&mut fmt_pt)
                        .collect();
                    issues.push(format!("{} banding [{}]", lint.banding_count, ex.join(", ")));
                }
                if lint.pinhole_count > 0 {
                    let ex: Vec<String> = lint
                        .pinholes
                        .iter()
                        .take(4)
                        .map(|p| format!("({},{})", p.x, p.y))
                        .collect();
                    issues.push(format!("{} pinhole{} [{}]", lint.pinhole_count, if lint.pinhole_count == 1 { "" } else { "s" }, ex.join(", ")));
                }
                if lint.partial_alpha_pixels > 0 {
                    issues.push(format!("{} partial-alpha px", lint.partial_alpha_pixels));
                }
                if issues.is_empty() {
                    lines.push(format!("Lint: clean ({} colors).", lint.colors));
                } else {
                    lines.push(format!("Lint: {} colors ({}).", lint.colors, issues.join("; ")));
                }
            }
        }
    } else if let Some(perr) = outcome.preview_error {
        let err_json = StoreError::from(perr).to_json();
        lines.push(format!(
            "The edit was applied, but the preview failed: {err_json}"
        ));
    } else {
        lines.push("No preview requested. Pass preview: true (or \"both\", or {\"both\": true, \"reference_path\": \"...\"}) to see the result.".into());
    }
    let mut resource_links = Vec::new();
    if let Some(exp_opts) = export_opts {
        let (files, _) = store.export_sprite(id, &exp_opts)?;
        lines.push(export_text(&files));
        for f in files {
            resource_links.push(json!({
                "type": "resource_link",
                "uri": format!("file://{}", f.path.display()),
                "name": f.name,
                "mimeType": f.mime,
                "description": format!("{} bytes at {}", f.size, f.path.display())
            }));
        }
    }
    content.push(json!({ "type": "text", "text": lines.join("\n") }));
    content.extend(resource_links);
    Ok(json!({ "content": content }))
}

fn handle_render_preview(
    store: &mut LocalStore,
    obj: &Map<String, Value>,
) -> Result<Value, StoreError> {
    let id = sprite_id_of(obj)?;
    let mut opts_obj = obj.clone();
    opts_obj.remove("sprite_id");
    let reference_path = match opts_obj.remove("reference_path") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s),
        Some(_) => {
            return Err(StoreError::invalid_input(
                "\"reference_path\" must be a string path to a local PNG/JPG/WebP image.",
            ))
        }
    };
    let reference_crop = parse_ref_crop(opts_obj.remove("reference_crop").as_ref(), "reference_crop")?;
    let reference_cell = parse_ref_cell(opts_obj.remove("reference_cell").as_ref(), "reference_cell")?;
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
    let final_png = if let Some(ref_path) = reference_path {
        let (encoded, desc) = with_side_by_side_ref(&img.png, &ref_path, reference_crop, reference_cell, img.scale)?;
        lines.push(desc);
        encoded
    } else {
        lines.push(preview_line(&img));
        img.png.clone()
    };
    lines.push(format!("Sprite: {}", summary_line(&summary)));
    Ok(json!({
        "content": [
            {
                "type": "image",
                "data": STANDARD.encode(&final_png),
                "mimeType": "image/png"
            },
            {
                "type": "text",
                "text": lines.join("\n")
            }
        ]
    }))
}

fn compose_side_by_side(left: &CanvasBuffer, right: &CanvasBuffer) -> Result<CanvasBuffer, StoreError> {
    let gap = 4u32;
    let target_h = left.height().max(right.height()).min(2048);
    let rw = ((right.width() as f64 * target_h as f64) / right.height().max(1) as f64)
        .round()
        .max(1.0) as u32;
    let total_w = (left.width() + gap + rw).min(2048);
    let actual_rw = total_w.saturating_sub(left.width() + gap);
    let mut out = CanvasBuffer::new(total_w, target_h)
        .map_err(|e| StoreError::internal(format!("Could not allocate side-by-side buffer: {e}")))?;
    let bg = Rgba::new(0x40, 0x40, 0x40, 255);
    for y in 0..target_h as i32 {
        for x in 0..total_w as i32 {
            out.set_pixel(x, y, bg);
        }
    }
    let ly_off = ((target_h - left.height()) / 2) as i32;
    for y in 0..left.height() as i32 {
        for x in 0..left.width() as i32 {
            out.set_pixel(x, y + ly_off, left.get_pixel(x, y));
        }
    }
    let rx_off = (left.width() + gap) as i32;
    for y in 0..target_h {
        let sy = ((y as u64 * right.height() as u64) / target_h.max(1) as u64) as i32;
        for x in 0..actual_rw {
            let sx = ((x as u64 * right.width() as u64) / rw.max(1) as u64) as i32;
            out.set_pixel(rx_off + x as i32, y as i32, right.get_pixel(sx, sy));
        }
    }
    Ok(out)
}

fn reference_content_bbox(buf: &CanvasBuffer) -> Option<[i32; 4]> {
    let (w, h) = (buf.width() as i32, buf.height() as i32);
    let bg = buf.get_pixel(0, 0);
    let bg_dist = |p: Rgba| -> i32 {
        (p.r as i32 - bg.r as i32).abs()
            + (p.g as i32 - bg.g as i32).abs()
            + (p.b as i32 - bg.b as i32).abs()
    };
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = -1;
    let mut max_y = -1;
    for y in 0..h {
        for x in 0..w {
            let p = buf.get_pixel(x, y);
            if p.a < 16 || (bg.a >= 16 && bg_dist(p) <= 36) {
                continue;
            }
            if x < min_x { min_x = x; }
            if y < min_y { min_y = y; }
            if x > max_x { max_x = x; }
            if y > max_y { max_y = y; }
        }
    }
    (min_x <= max_x).then_some([min_x, min_y, max_x, max_y])
}

fn compose_triptych(
    inspect: &CanvasBuffer,
    clean: &CanvasBuffer,
    reference: &CanvasBuffer,
    top_pad: u32,
    scale: u8,
) -> Result<CanvasBuffer, StoreError> {
    let gap = 4u32;
    let canvas_h = clean.height().max(1);
    let total_h = inspect.height().max(top_pad + canvas_h).min(2048);
    // Crop Panel 3 to the reference foreground bbox (+ ~6% padding) so outer whitespace
    // margins do not shrink or vertically misalign the silhouette against the sprite canvas.
    let (rx0, ry0, r_crop_w, r_crop_h) = match reference_content_bbox(reference) {
        Some([bx0, by0, bx1, by1]) => {
            let bw = bx1 - bx0 + 1;
            let bh = by1 - by0 + 1;
            let pad = ((bw.max(bh) as f32) * 0.06).round().max(2.0) as i32;
            let x0 = (bx0 - pad).max(0);
            let y0 = (by0 - pad).max(0);
            let x1 = (bx1 + pad).min(reference.width() as i32 - 1);
            let y1 = (by1 + pad).min(reference.height() as i32 - 1);
            (x0, y0, (x1 - x0 + 1).max(1) as u32, (y1 - y0 + 1).max(1) as u32)
        }
        None => (0, 0, reference.width().max(1), reference.height().max(1)),
    };
    let ref_w = ((r_crop_w as f64 * canvas_h as f64) / r_crop_h.max(1) as f64)
        .round()
        .max(1.0) as u32;
    let total_w = (inspect.width() + gap + clean.width() + gap + ref_w).min(2048);
    let mut out = CanvasBuffer::new(total_w, total_h)
        .map_err(|e| StoreError::internal(format!("Could not allocate triptych buffer: {e}")))?;
    let bg = Rgba::new(0x28, 0x28, 0x28, 255);
    let sep = Rgba::new(0x48, 0x48, 0x48, 255);
    let tick = Rgba::new(0xb8, 0xb8, 0xb8, 255);
    for y in 0..total_h as i32 {
        for x in 0..total_w as i32 {
            out.set_pixel(x, y, bg);
        }
    }
    // Panel 1: inspect (with top+left rulers and pixel grid)
    for y in 0..inspect.height().min(total_h) as i32 {
        for x in 0..inspect.width().min(total_w) as i32 {
            out.set_pixel(x, y, inspect.get_pixel(x, y));
        }
    }
    // Separator 1 + subtle ticks every 8 sprite pixels
    let s1_x = inspect.width() as i32;
    let step_px = (8u32 * scale.max(1) as u32).max(4);
    for y in 0..total_h as i32 {
        let is_tick = y >= top_pad as i32 && ((y as u32 - top_pad) % step_px == 0);
        for dx in 0..gap as i32 {
            if s1_x + dx < total_w as i32 {
                out.set_pixel(s1_x + dx, y, if is_tick { tick } else { sep });
            }
        }
    }
    // Panel 2: clean (aligned at y = top_pad)
    let clean_x = (inspect.width() + gap) as i32;
    for y in 0..clean.height().min(total_h.saturating_sub(top_pad)) as i32 {
        for x in 0..clean.width().min(total_w.saturating_sub(clean_x as u32)) as i32 {
            out.set_pixel(clean_x + x, top_pad as i32 + y, clean.get_pixel(x, y));
        }
    }
    // Separator 2 + ticks
    let s2_x = clean_x + clean.width() as i32;
    for y in 0..total_h as i32 {
        let is_tick = y >= top_pad as i32 && ((y as u32 - top_pad) % step_px == 0);
        for dx in 0..gap as i32 {
            if s2_x + dx < total_w as i32 {
                out.set_pixel(s2_x + dx, y, if is_tick { tick } else { sep });
            }
        }
    }
    // Panel 3: bbox-cropped reference scaled to exact canvas_h, aligned at y = top_pad
    let ref_x = s2_x + gap as i32;
    let avail_rw = total_w.saturating_sub(ref_x as u32).min(ref_w);
    // Subtle 8-px X-ruler ticks along the bottom edge of top_pad above Panel 3.
    if top_pad >= 3 {
        let tick_y0 = (top_pad - 3) as i32;
        let mut tx = 0u32;
        while tx < avail_rw {
            for dy in 0..3i32 {
                out.set_pixel(ref_x + tx as i32, tick_y0 + dy, tick);
            }
            tx += step_px;
        }
    }
    for y in 0..canvas_h.min(total_h.saturating_sub(top_pad)) {
        let sy = ry0 + ((y as u64 * r_crop_h as u64) / canvas_h.max(1) as u64) as i32;
        for x in 0..avail_rw {
            let sx = rx0 + ((x as u64 * r_crop_w as u64) / ref_w.max(1) as u64) as i32;
            out.set_pixel(ref_x + x as i32, top_pad as i32 + y as i32, reference.get_pixel(sx, sy));
        }
    }
    Ok(out)
}

/// Keeps top-level tool property names/scalar types while collapsing deeply nested object/union
/// schemas (already documented in tool descriptions and `INSTRUCTIONS`) so `tools/list` never
/// overflows CLI output limits. `schema/engine.schema.json` stays complete and untouched.
fn strip_deep_descriptions(node: &mut Value, depth: usize) {
    match node {
        Value::Object(map) => {
            if depth >= 1 {
                map.remove("description");
            }
            if depth >= 3 {
                let is_object_or_union = map.get("type").and_then(Value::as_str) == Some("object")
                    || map.contains_key("anyOf")
                    || map.contains_key("oneOf");
                if is_object_or_union {
                    map.clear();
                    return;
                }
            }
            for v in map.values_mut() {
                strip_deep_descriptions(v, depth + 1);
            }
            // Collapse verbose nullable `anyOf: [T, {"type": "null"}]` wrappers for optional fields.
            if let Some(Value::Array(alts)) = map.get("anyOf").cloned() {
                let non_null: Vec<Value> = alts
                    .into_iter()
                    .filter(|a| a.get("type").and_then(Value::as_str) != Some("null"))
                    .collect();
                if non_null.len() == 1 {
                    if let Value::Object(inner) = non_null.into_iter().next().unwrap() {
                        map.remove("anyOf");
                        for (k, v) in inner {
                            map.entry(k).or_insert(v);
                        }
                    }
                }
            }
            // Collapse verbose single-variant `anyOf`/`oneOf` string enums.
            for key in ["anyOf", "oneOf"] {
                if let Some(Value::Array(alts)) = map.get(key).cloned() {
                    let all_str_enums = alts.len() > 1
                        && alts.iter().all(|a| {
                            a.get("enum")
                                .and_then(Value::as_array)
                                .is_some_and(|e| e.len() == 1 && e[0].is_string())
                        });
                    if all_str_enums {
                        let vals: Vec<Value> = alts
                            .into_iter()
                            .filter_map(|a| a.get("enum").and_then(Value::as_array).and_then(|e| e.first().cloned()))
                            .collect();
                        map.remove(key);
                        map.insert("type".into(), json!("string"));
                        map.insert("enum".into(), Value::Array(vals));
                    }
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_deep_descriptions(item, depth + 1);
            }
        }
        _ => {}
    }
}

fn format_compact_lint_line(
    mut store: Option<&mut LocalStore>,
    id: &str,
    lint: &sprite_engine::lint::LintReport,
) -> String {
    let mut issues = Vec::new();
    if lint.off_palette_count > 0 {
        let ex: Vec<String> = lint.off_palette.iter().take(4).cloned().collect();
        issues.push(format!("{} off-palette [{}]", lint.off_palette_count, ex.join(", ")));
    }
    if !lint.near_duplicate_colors.is_empty() {
        let ex: Vec<String> = lint
            .near_duplicate_colors
            .iter()
            .take(3)
            .map(|[a, b]| format!("{a}~{b}"))
            .collect();
        issues.push(format!("{} near-dup [{}]", lint.near_duplicate_colors.len(), ex.join(", ")));
    }
    let mut fmt_pt = |p: &sprite_engine::lint::FramePixel| -> String {
        if let Some(st) = store.as_deref_mut() {
            if let Some(layer) = st.topmost_layer_at(id, p.frame, p.x, p.y) {
                return format!("({},{})@{layer}", p.x, p.y);
            }
        }
        format!("({},{})", p.x, p.y)
    };
    if lint.isolated_pixel_count > 0 {
        let ex: Vec<String> = lint.isolated_pixels.iter().take(4).map(&mut fmt_pt).collect();
        issues.push(format!("{} isolated [{}]", lint.isolated_pixel_count, ex.join(", ")));
    }
    if lint.edge_bump_count > 0 {
        let ex: Vec<String> = lint.edge_bumps.iter().take(4).map(&mut fmt_pt).collect();
        issues.push(format!("{} edge bumps [{}]", lint.edge_bump_count, ex.join(", ")));
    }
    if lint.banding_count > 0 {
        let ex: Vec<String> = lint.banding.iter().take(4).map(&mut fmt_pt).collect();
        issues.push(format!("{} banding [{}]", lint.banding_count, ex.join(", ")));
    }
    if lint.pinhole_count > 0 {
        let ex: Vec<String> = lint.pinholes.iter().take(4).map(|p| format!("({},{})", p.x, p.y)).collect();
        issues.push(format!(
            "{} pinhole{} [{}]",
            lint.pinhole_count,
            if lint.pinhole_count == 1 { "" } else { "s" },
            ex.join(", ")
        ));
    }
    if lint.partial_alpha_pixels > 0 {
        issues.push(format!("{} partial-alpha px", lint.partial_alpha_pixels));
    }
    if issues.is_empty() {
        format!("Lint: clean ({} colors).", lint.colors)
    } else {
        format!("Lint: {} colors ({}).", lint.colors, issues.join("; "))
    }
}

fn handle_undo_redo(
    store: &mut LocalStore,
    obj: &Map<String, Value>,
    is_undo: bool,
) -> Result<Value, StoreError> {
    for k in obj.keys() {
        if k != "sprite_id" && k != "steps" {
            return Err(StoreError::invalid_input(format!(
                "Unknown field \"{k}\"; accepted fields are sprite_id and optional steps (1..50)."
            )));
        }
    }
    let id = sprite_id_of(obj)?;
    let steps = match obj.get("steps") {
        None | Some(Value::Null) => 1usize,
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| StoreError::invalid_input("\"steps\" must be an integer between 1 and 50."))?;
            if !(1..=50).contains(&n) {
                return Err(StoreError::invalid_input("\"steps\" must be between 1 and 50."));
            }
            n as usize
        }
    };
    let out = if is_undo {
        store.undo_steps(&id, steps)?
    } else {
        store.redo_steps(&id, steps)?
    };
    let verb = if is_undo { "Undid" } else { "Redid" };
    let head = if out.labels.is_empty() {
        if is_undo { "Nothing to undo.".into() } else { "Nothing to redo.".into() }
    } else if out.labels.len() == 1 {
        format!("{verb} \"{}\". (History: undo={}, redo={})", out.labels[0], out.undo_depth, out.redo_depth)
    } else {
        let joined: Vec<String> = out.labels.iter().map(|l| format!("\"{l}\"")).collect();
        format!(
            "{verb} {} steps [{}]. (History: undo={}, redo={})",
            out.labels.len(),
            joined.join(", "),
            out.undo_depth,
            out.redo_depth
        )
    };
    let mut lines = Vec::new();
    if out.reloaded_from_disk {
        lines.push("Note: reloaded external edits from the .aseprite file on disk.".into());
    }
    lines.push(head);
    lines.push(format!("Sprite: {}", summary_line(&out.summary)));
    if !out.labels.is_empty() {
        lines.push(palette_line(&out.summary));
    }
    Ok(text_result(&lines))
}

fn handle_describe(obj: &Map<String, Value>) -> Result<Value, StoreError> {
    for k in obj.keys() {
        if !matches!(k.as_str(), "op" | "family" | "query") {
            return Err(StoreError::invalid_input(format!(
                "Unknown field \"{k}\" in describe. Fields are op, family, query."
            )));
        }
    }
    let root = serde_json::to_value(engine_schema()).unwrap_or(Value::Null);
    let defs = root
        .get("definitions")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let shared = shared_field_forms(&defs);

    if let Some(op_name) = opt_str(obj, "op")? {
        let names = schema_op_names(&defs);
        if !names.contains(&op_name) {
            if TOOL_NAMES.contains(&op_name) {
                return Ok(text_result(&[crate::search::tool_line(op_name)]));
            }
            let mut near = ops_called(op_name);
            let mut ranked: Vec<(usize, &str)> = names
                .iter()
                .map(|&cand| (edit_distance(op_name, cand), cand))
                .collect();
            ranked.sort_by_key(|&(d, n)| (d, n));
            for (_, n) in ranked {
                if !near.contains(&n) {
                    near.push(n);
                }
            }
            near.truncate(4);
            return Err(StoreError::invalid_input(format!(
                "Unknown op \"{op_name}\". Closest ops: {}.",
                near.join(", ")
            )));
        }
        let sig = op_signature(&defs, &shared, op_name);
        let family_info = OP_FAMILIES
            .iter()
            .find(|(_, ops, _)| ops.contains(&op_name))
            .map(|(fam, _, hint)| format!("Family: {fam} ({hint})"))
            .unwrap_or_default();
        let variant = op_variants(&defs)
            .iter()
            .find(|v| variant_name(v) == Some(op_name))
            .cloned()
            .unwrap_or(Value::Null);
        let mut field_lines = Vec::new();
        if let Some(props) = variant.get("properties").and_then(Value::as_object) {
            let required: HashSet<&str> = variant
                .get("required")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let mut keys: Vec<&String> = props.keys().filter(|k| k.as_str() != "op").collect();
            keys.sort_by_key(|k| (!required.contains(k.as_str()), field_rank(k)));
            for k in keys {
                let form = schema_form(&defs, &props[k], 0);
                let req = if required.contains(k.as_str()) { "required" } else { "optional" };
                let desc = props[k]
                    .get("description")
                    .and_then(Value::as_str)
                    .map(|d| format!(" — {d}"))
                    .unwrap_or_default();
                field_lines.push(format!("  - {k} ({req}): {form}{desc}"));
            }
        }
        let mut lines = vec![format!("Op: {sig}")];
        if !family_info.is_empty() {
            lines.push(family_info);
        }
        if !field_lines.is_empty() {
            lines.push("Fields:".into());
            lines.extend(field_lines);
        }
        return Ok(text_result(&lines));
    }

    if let Some(fam_q) = opt_str(obj, "family")? {
        let q = fam_q.to_ascii_lowercase();
        let matches: Vec<_> = OP_FAMILIES
            .iter()
            .filter(|(fam, _, _)| fam.to_ascii_lowercase().contains(&q))
            .collect();
        if matches.is_empty() {
            let all: Vec<&str> = OP_FAMILIES.iter().map(|(f, _, _)| *f).collect();
            return Err(StoreError::invalid_input(format!(
                "Unknown family \"{fam_q}\". Families: {}.",
                all.join(", ")
            )));
        }
        let mut lines = Vec::new();
        for (fam, ops, hint) in matches {
            lines.push(format!("Family \"{fam}\" — {hint}:"));
            for &op in *ops {
                lines.push(format!("  - {}", op_signature(&defs, &shared, op)));
            }
        }
        return Ok(text_result(&lines));
    }

    if let Some(query) = opt_str(obj, "query")? {
        return Ok(text_result(&crate::search::search_lines(&defs, &shared, query)));
    }

    let mut lines = vec!["Sprite Engine op families (call describe({\"op\": \"...\"}) or describe({\"family\": \"...\"}) for details):".into()];
    for (fam, ops, hint) in OP_FAMILIES {
        lines.push(format!("- {fam} ({} ops): {} — {hint}", ops.len(), ops.join(", ")));
    }
    lines.push("Built-in workflow recipes:".into());
    for (n, (text, _)) in RECIPES.iter().enumerate() {
        lines.push(format!("{}. {text}", n + 1));
    }
    Ok(text_result(&lines))
}

fn handle_inspect_reference(obj: &Map<String, Value>) -> Result<Value, StoreError> {
    for k in obj.keys() {
        if !matches!(k.as_str(), "path" | "crop" | "cell" | "target_size" | "sample_points" | "grid_overlay") {
            return Err(StoreError::invalid_input(format!(
                "Unknown field \"{k}\" in inspect_reference. Fields are path, crop, cell, target_size, sample_points, grid_overlay."
            )));
        }
    }
    let path_str = obj
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| StoreError::invalid_input("\"path\" is required and must be a string PNG/JPG/WebP path."))?;
    let crop = parse_ref_crop(obj.get("crop"), "crop")?;
    let cell = parse_ref_cell(obj.get("cell"), "cell")?;
    let target_size = match obj.get("target_size") {
        None | Some(Value::Null) => None,
        Some(Value::Array(arr)) if arr.len() == 2 => {
            let tw = arr[0].as_i64().ok_or_else(|| StoreError::invalid_input("target_size must be [w, h] integers."))? as i32;
            let th = arr[1].as_i64().ok_or_else(|| StoreError::invalid_input("target_size must be [w, h] integers."))? as i32;
            if !(1..=1024).contains(&tw) || !(1..=1024).contains(&th) {
                return Err(StoreError::invalid_input("target_size dimensions must be in 1..=1024."));
            }
            Some([tw, th])
        }
        Some(_) => return Err(StoreError::invalid_input("\"target_size\" must be [width, height] integers.")),
    };
    let mut sample_points: Vec<[i32; 2]> = Vec::new();
    if let Some(sp_val) = obj.get("sample_points") {
        match sp_val {
            Value::Null => {}
            Value::Array(arr) => {
                if arr.len() > 128 {
                    return Err(StoreError::invalid_input("sample_points may contain at most 128 [x, y] points."));
                }
                for item in arr {
                    let pair = item.as_array().ok_or_else(|| {
                        StoreError::invalid_input("each sample_points entry must be [x, y].")
                    })?;
                    if pair.len() != 2 {
                        return Err(StoreError::invalid_input("each sample_points entry must be [x, y]."));
                    }
                    let x = pair[0].as_i64().ok_or_else(|| {
                        StoreError::invalid_input("sample_points coordinates must be integers.")
                    })? as i32;
                    let y = pair[1].as_i64().ok_or_else(|| {
                        StoreError::invalid_input("sample_points coordinates must be integers.")
                    })? as i32;
                    sample_points.push([x, y]);
                }
            }
            _ => return Err(StoreError::invalid_input("\"sample_points\" must be an array of [x, y] points.")),
        }
    }
    let grid_overlay = obj.get("grid_overlay").and_then(Value::as_bool).unwrap_or(false);
    let buf = load_reference_canvas(path_str, crop, cell)?;
    let (summary, bbox) = summarize_reference_with_bbox(&buf, &sample_points, target_size);
    let mut content = Vec::new();
    if grid_overlay {
        let png = render_reference_with_rulers(&buf, bbox)?;
        content.push(json!({
            "type": "image",
            "data": STANDARD.encode(&png),
            "mimeType": "image/png"
        }));
    }
    content.push(json!({ "type": "text", "text": summary }));
    Ok(json!({ "content": content }))
}

fn estimate_pixel_stride_1d(energy: &[f32]) -> Option<(f32, f32)> {
    let n = energy.len();
    if n < 12 {
        return None;
    }
    let mean: f32 = energy.iter().sum::<f32>() / n as f32;
    if mean < 1.0 {
        return None;
    }
    let mut period_best: Vec<(f32, f32)> = Vec::new();
    let mut global_best_ratio = 0.0f32;
    let mut step = 8i32; // 2.00..=12.00 in 0.25 increments
    while step <= 48 {
        let p = step as f32 * 0.25;
        let phase_steps = (p * 2.0).ceil() as usize;
        let mut best_p_ratio = 0.0f32;
        for ph_i in 0..phase_steps {
            let phase = (ph_i as f32 / phase_steps as f32) * p;
            let mut sum = 0.0f32;
            let mut count = 0usize;
            let mut mid_sum = 0.0f32;
            let mut mid_count = 0usize;
            let mut k = 0usize;
            loop {
                let pos = (phase + k as f32 * p).round() as isize;
                if pos >= n as isize {
                    break;
                }
                if pos >= 0 {
                    sum += energy[pos as usize];
                    count += 1;
                }
                let mid = (phase + (k as f32 + 0.5) * p).round() as isize;
                if mid >= 0 && mid < n as isize {
                    mid_sum += energy[mid as usize];
                    mid_count += 1;
                }
                k += 1;
            }
            if count >= 4 && mid_count >= 3 {
                let peak_mean = sum / count as f32;
                let mid_mean = mid_sum / mid_count as f32;
                let ratio = peak_mean / mean;
                let valley_ratio = mid_mean / mean;
                if ratio > 1.35 && valley_ratio < 0.85 && peak_mean / mid_mean.max(0.1) > 1.8 {
                    if ratio > best_p_ratio {
                        best_p_ratio = ratio;
                    }
                }
            }
        }
        if best_p_ratio > 0.0 {
            period_best.push((p, best_p_ratio));
            if best_p_ratio > global_best_ratio {
                global_best_ratio = best_p_ratio;
            }
        }
        step += 1;
    }
    if global_best_ratio <= 0.0 {
        return None;
    }
    // Prefer the smallest period within 90% of the global best ratio (fundamental over harmonics).
    let threshold = global_best_ratio * 0.90;
    period_best.into_iter().find(|&(_, r)| r >= threshold)
}

fn rgb_to_hue_group(r: u8, g: u8, b: u8) -> &'static str {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;
    let sat = if max > 0.0 { d / max } else { 0.0 };
    if sat < 0.14 || max < 0.16 {
        return "neutral";
    }
    let hue = if (max - rf).abs() < 1e-6 {
        60.0 * (((gf - bf) / d).rem_euclid(6.0))
    } else if (max - gf).abs() < 1e-6 {
        60.0 * (((bf - rf) / d) + 2.0)
    } else {
        60.0 * (((rf - gf) / d) + 4.0)
    };
    match hue {
        h if !(15.0..335.0).contains(&h) => "red/crimson",
        h if h < 42.0 => "orange/brown",
        h if h < 75.0 => "yellow/gold",
        h if h < 155.0 => "green",
        h if h < 205.0 => "cyan/teal",
        h if h < 265.0 => "blue/indigo",
        _ => "purple",
    }
}

/// Returns neutral read-only metadata (size, foreground bbox/ratios, optional target_size fit +
/// 8-band silhouette width profile, estimated pixel-art stride, hue-grouped dark->light color
/// ramps, optional 3x3-median eyedropper samples) of a reference image.
fn summarize_reference_with_bbox(
    buf: &CanvasBuffer,
    sample_points: &[[i32; 2]],
    target_size: Option<[i32; 2]>,
) -> (String, Option<[i32; 4]>) {
    let (w, h) = (buf.width() as i32, buf.height() as i32);
    let bg = buf.get_pixel(0, 0);
    let bg_dist = |p: Rgba| -> i32 {
        (p.r as i32 - bg.r as i32).abs()
            + (p.g as i32 - bg.g as i32).abs()
            + (p.b as i32 - bg.b as i32).abs()
    };
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = -1;
    let mut max_y = -1;
    let mut buckets: std::collections::HashMap<(u8, u8, u8), (u64, u64, u64, u64, u64, u64)> =
        std::collections::HashMap::new();
    let mut total_fg: u64 = 0;
    for y in 0..h {
        for x in 0..w {
            let p = buf.get_pixel(x, y);
            if p.a < 16 {
                continue;
            }
            if bg.a >= 16 && bg_dist(p) <= 36 {
                continue;
            }
            if x < min_x { min_x = x; }
            if y < min_y { min_y = y; }
            if x > max_x { max_x = x; }
            if y > max_y { max_y = y; }
            let key = (p.r / 16, p.g / 16, p.b / 16);
            let entry = buckets.entry(key).or_insert((0, 0, 0, 0, 0, 0));
            total_fg += 1;
            entry.0 += 1;
            entry.1 += p.r as u64;
            entry.2 += p.g as u64;
            entry.3 += p.b as u64;
            entry.4 += x as u64;
            entry.5 += y as u64;
        }
    }
    let bbox = (min_x <= max_x).then_some([min_x, min_y, max_x, max_y]);
    let w_denom = w.max(1) as f32;
    let h_denom = h.max(1) as f32;
    let min_bucket: u64 = if total_fg >= 400 { 6 } else if total_fg >= 100 { 3 } else { 1 };
    let all_candidates: Vec<(u64, u8, u8, u8, f32, f32, &'static str, f32)> = buckets
        .into_values()
        .map(|(n, rs, gs, bs, xs, ys)| {
            let r = (rs / n) as u8;
            let g = (gs / n) as u8;
            let b = (bs / n) as u8;
            let cx = (xs as f32 / n as f32) / w_denom;
            let cy = (ys as f32 / n as f32) / h_denom;
            let grp = rgb_to_hue_group(r, g, b);
            let lum = Rgba::new(r, g, b, 255).to_oklab()[0];
            (n, r, g, b, cx, cy, grp, lum)
        })
        .collect();
    let mut candidates: Vec<(u64, u8, u8, u8, f32, f32, &'static str, f32)> = all_candidates
        .iter()
        .copied()
        .filter(|c| c.0 >= min_bucket)
        .collect();
    if candidates.is_empty() {
        candidates = all_candidates;
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));

    let group_order = ["neutral", "red/crimson", "orange/brown", "yellow/gold", "green", "cyan/teal", "blue/indigo", "purple"];
    let mut picked: Vec<(u8, u8, u8, f32, f32, &'static str, f32)> = Vec::new();
    let far_enough = |picked: &[(u8, u8, u8, f32, f32, &'static str, f32)], r: u8, g: u8, b: u8, min_l1: i32| {
        picked.iter().all(|&(pr, pg, pb, _, _, _, _)| {
            (r as i32 - pr as i32).abs()
                + (g as i32 - pg as i32).abs()
                + (b as i32 - pb as i32).abs()
                >= min_l1
        })
    };
    const MAX_SWATCHES: usize = 28;
    // Pass A: guarantee per-hue coverage (most frequent, brightest, darkest) so small accents survive.
    for grp in group_order {
        if picked.len() >= MAX_SWATCHES {
            break;
        }
        let in_grp: Vec<_> = candidates.iter().copied().filter(|c| c.6 == grp).collect();
        if in_grp.is_empty() {
            continue;
        }
        let top = in_grp[0];
        if far_enough(&picked, top.1, top.2, top.3, 24) {
            picked.push((top.1, top.2, top.3, top.4, top.5, top.6, top.7));
        }
        if picked.len() >= MAX_SWATCHES {
            break;
        }
        if let Some(bright) = in_grp
            .iter()
            .copied()
            .filter(|c| far_enough(&picked, c.1, c.2, c.3, 28))
            .max_by(|a, b| a.7.total_cmp(&b.7))
        {
            picked.push((bright.1, bright.2, bright.3, bright.4, bright.5, bright.6, bright.7));
        }
        if picked.len() >= MAX_SWATCHES {
            break;
        }
        if let Some(dark) = in_grp
            .iter()
            .copied()
            .filter(|c| far_enough(&picked, c.1, c.2, c.3, 28))
            .min_by(|a, b| a.7.total_cmp(&b.7))
        {
            picked.push((dark.1, dark.2, dark.3, dark.4, dark.5, dark.6, dark.7));
        }
        if picked.len() >= MAX_SWATCHES {
            break;
        }
        // For chromatic groups, also keep the highest-chroma accent so small vivid details
        // (e.g., ruby lantern, flame, gem) survive alongside muted wood/skin of the same hue.
        if grp != "neutral" {
            if let Some(vivid) = in_grp
                .iter()
                .copied()
                .filter(|c| far_enough(&picked, c.1, c.2, c.3, 28))
                .max_by_key(|c| c.1.max(c.2).max(c.3) - c.1.min(c.2).min(c.3))
            {
                picked.push((vivid.1, vivid.2, vivid.3, vivid.4, vivid.5, vivid.6, vivid.7));
            }
        }
    }
    // Pass B: fill remaining swatch slots by global frequency.
    for &(_, r, g, b, cx, cy, grp, lum) in &candidates {
        if picked.len() >= MAX_SWATCHES {
            break;
        }
        if far_enough(&picked, r, g, b, 26) {
            picked.push((r, g, b, cx, cy, grp, lum));
        }
    }
    let mut grouped: std::collections::BTreeMap<&'static str, Vec<(f32, String)>> = std::collections::BTreeMap::new();
    for (r, g, b, cx, cy, grp, lum) in picked {
        grouped.entry(grp).or_default().push((lum, format!("#{r:02x}{g:02x}{b:02x}@({cx:.2},{cy:.2})")));
    }
    let mut ramp_parts = Vec::new();
    for grp in group_order {
        if let Some(mut list) = grouped.remove(grp) {
            list.sort_by(|a, b| a.0.total_cmp(&b.0));
            let hexes: Vec<String> = list.into_iter().map(|(_, hx)| hx).collect();
            ramp_parts.push(format!("{grp}: {}", hexes.join(", ")));
        }
    }

    let bg_str = if bg.a < 16 {
        "transparent".to_owned()
    } else {
        format!("#{:02x}{:02x}{:02x}", bg.r, bg.g, bg.b)
    };
    let mut out = Vec::new();
    if let Some([x0, y0, x1, y1]) = bbox {
        let bw = x1 - x0 + 1;
        let bh = y1 - y0 + 1;
        let aspect = bw as f32 / bh.max(1) as f32;
        out.push(format!(
            "Reference: {w}x{h}, content bbox x={x0}..{x1} (w={bw}, nx={:.2}..{:.2}) y={y0}..{y1} (h={bh}, ny={:.2}..{:.2}, w/h={aspect:.2}), corner bg={bg_str}.",
            x0 as f32 / w.max(1) as f32,
            (x1 + 1) as f32 / w.max(1) as f32,
            y0 as f32 / h.max(1) as f32,
            (y1 + 1) as f32 / h.max(1) as f32,
        ));
        // Estimate horizontal/vertical pixel-art block stride from L1 RGB gradient periodicity.
        let mut gx = vec![0.0f32; bw as usize];
        for x in (x0 + 1)..=x1 {
            let mut sum = 0.0f32;
            for y in y0..=y1 {
                let a = buf.get_pixel(x, y);
                let b = buf.get_pixel(x - 1, y);
                sum += ((a.r as i32 - b.r as i32).abs()
                    + (a.g as i32 - b.g as i32).abs()
                    + (a.b as i32 - b.b as i32).abs()) as f32;
            }
            gx[(x - x0) as usize] = sum / bh.max(1) as f32;
        }
        let mut gy = vec![0.0f32; bh as usize];
        for y in (y0 + 1)..=y1 {
            let mut sum = 0.0f32;
            for x in x0..=x1 {
                let a = buf.get_pixel(x, y);
                let b = buf.get_pixel(x, y - 1);
                sum += ((a.r as i32 - b.r as i32).abs()
                    + (a.g as i32 - b.g as i32).abs()
                    + (a.b as i32 - b.b as i32).abs()) as f32;
            }
            gy[(y - y0) as usize] = sum / bw.max(1) as f32;
        }
        match (estimate_pixel_stride_1d(&gx), estimate_pixel_stride_1d(&gy)) {
            (Some((px, _)), Some((py, _))) => {
                let fw = (bw as f32 / px).round() as i32;
                let fh = (bh as f32 / py).round() as i32;
                let cw = (w as f32 / px).round() as i32;
                let ch = (h as f32 / py).round() as i32;
                out.push(format!(
                    "Estimated pixel grid: ~{px:.2}x{py:.2} px/cell => foreground ~{fw}x{fh} art-px (full frame ~{cw}x{ch} art-px)."
                ));
            }
            (Some((px, _)), None) => {
                out.push(format!("Estimated pixel grid: ~{px:.2} px/cell (horizontal axis only)."));
            }
            (None, Some((py, _))) => {
                out.push(format!("Estimated pixel grid: ~{py:.2} px/cell (vertical axis only)."));
            }
            (None, None) => {
                out.push("Estimated pixel grid: none detected (smooth or native 1x).".into());
            }
        }
        if let Some([tw, th]) = target_size {
            // Map the foreground bbox aspect-preservingly onto target_size with ~6% breathing margin.
            let pad_x = ((tw as f32) * 0.06).round().max(1.0);
            let pad_y = ((th as f32) * 0.06).round().max(1.0);
            let avail_w = (tw as f32 - 2.0 * pad_x).max(1.0);
            let avail_h = (th as f32 - 2.0 * pad_y).max(1.0);
            let scale = (avail_w / bw.max(1) as f32).min(avail_h / bh.max(1) as f32);
            let fit_w = (bw as f32 * scale).round().max(1.0) as i32;
            let fit_h = (bh as f32 * scale).round().max(1.0) as i32;
            let tx0 = ((tw - fit_w) / 2).clamp(0, tw - 1);
            let ty0 = ((th - fit_h) / 2).clamp(0, th - 1);
            let tx1 = (tx0 + fit_w - 1).clamp(tx0, tw - 1);
            let ty1 = (ty0 + fit_h - 1).clamp(ty0, th - 1);
            let tcx = (tx0 + tx1) as f32 / 2.0;
            out.push(format!(
                "Target {tw}x{th} fit: x={tx0}..{tx1} (w={fit_w}, cx={tcx:.1}), y={ty0}..{ty1} (h={fit_h})."
            ));
            // 8-band vertical silhouette profile mapped onto target_size coordinates (purely geometric).
            let mut bands = Vec::with_capacity(8);
            for b in 0..8 {
                let sy_start = y0 + (bh * b) / 8;
                let sy_end = (y0 + (bh * (b + 1)) / 8 - 1).max(sy_start).min(y1);
                let mut b_min_x = x1 + 1;
                let mut b_max_x = x0 - 1;
                for sy in sy_start..=sy_end {
                    for sx in x0..=x1 {
                        let p = buf.get_pixel(sx, sy);
                        if p.a < 16 || (bg.a >= 16 && bg_dist(p) <= 36) {
                            continue;
                        }
                        if sx < b_min_x { b_min_x = sx; }
                        if sx > b_max_x { b_max_x = sx; }
                    }
                }
                if b_min_x <= b_max_x {
                    let ty_mid = ty0 + ((fit_h * (2 * b + 1)) / 16).clamp(0, fit_h - 1);
                    let mx0 = tx0 + (((b_min_x - x0) as f32 * scale).round() as i32).clamp(0, fit_w - 1);
                    let mx1 = tx0 + (((b_max_x - x0) as f32 * scale).round() as i32).clamp(0, fit_w - 1);
                    bands.push(format!("y={ty_mid}: x={mx0}..{mx1} (w={})", mx1 - mx0 + 1));
                }
            }
            if !bands.is_empty() {
                out.push(format!("Silhouette bands ({tw}x{th}): {}", bands.join(" | ")));
            }
        }
    } else {
        out.push(format!("Reference: {w}x{h}, content bbox: empty, corner bg={bg_str}."));
    }
    out.push(format!("Color ramps (dark->light): {}", ramp_parts.join("; ")));

    if !sample_points.is_empty() {
        let mut samples = Vec::with_capacity(sample_points.len());
        for &[sx, sy] in sample_points {
            let cx = sx.clamp(0, (w - 1).max(0));
            let cy = sy.clamp(0, (h - 1).max(0));
            let mut rs = Vec::with_capacity(9);
            let mut gs = Vec::with_capacity(9);
            let mut bs = Vec::with_capacity(9);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let px = (cx + dx).clamp(0, (w - 1).max(0));
                    let py = (cy + dy).clamp(0, (h - 1).max(0));
                    let p = buf.get_pixel(px, py);
                    rs.push(p.r);
                    gs.push(p.g);
                    bs.push(p.b);
                }
            }
            rs.sort_unstable();
            gs.sort_unstable();
            bs.sort_unstable();
            let mid = rs.len() / 2;
            samples.push(format!("({sx},{sy})=#{:02x}{:02x}{:02x}", rs[mid], gs[mid], bs[mid]));
        }
        out.push(format!("Samples: {}", samples.join(", ")));
    }
    (out.join("\n"), bbox)
}

fn draw_3x5_num(out: &mut CanvasBuffer, num: u32, x0: i32, y0: i32, color: Rgba) {
    const DIGITS: [[u8; 5]; 10] = [
        [0b111, 0b101, 0b101, 0b101, 0b111],
        [0b010, 0b110, 0b010, 0b010, 0b111],
        [0b111, 0b001, 0b111, 0b100, 0b111],
        [0b111, 0b001, 0b111, 0b001, 0b111],
        [0b101, 0b101, 0b111, 0b001, 0b001],
        [0b111, 0b100, 0b111, 0b001, 0b111],
        [0b111, 0b100, 0b111, 0b101, 0b111],
        [0b111, 0b001, 0b010, 0b010, 0b010],
        [0b111, 0b101, 0b111, 0b101, 0b111],
        [0b111, 0b101, 0b111, 0b001, 0b111],
    ];
    let s = num.to_string();
    for (ci, ch) in s.chars().enumerate() {
        let Some(d) = ch.to_digit(10) else { continue };
        let glyph = DIGITS[d as usize];
        for (ry, bits) in glyph.iter().enumerate() {
            for rx in 0..3 {
                if (bits >> (2 - rx)) & 1 == 1 {
                    let px = x0 + (ci as i32) * 4 + rx;
                    let py = y0 + ry as i32;
                    if px >= 0 && py >= 0 && px < out.width() as i32 && py < out.height() as i32 {
                        out.set_pixel(px, py, color);
                    }
                }
            }
        }
    }
}

fn render_reference_with_rulers(buf: &CanvasBuffer, bbox: Option<[i32; 4]>) -> Result<Vec<u8>, StoreError> {
    let (rw, rh) = (buf.width(), buf.height());
    let left_m = 16u32;
    let top_m = 10u32;
    let max_dim = 1024u32;
    let total_w = (left_m + rw).min(max_dim);
    let total_h = (top_m + rh).min(max_dim);
    let mut out = CanvasBuffer::new(total_w, total_h)
        .map_err(|e| StoreError::internal(format!("Could not allocate reference ruler buffer: {e}")))?;
    let bg = Rgba::new(0x20, 0x20, 0x20, 255);
    let fg = Rgba::new(0xe8, 0xe8, 0xe8, 255);
    let tick = Rgba::new(0x90, 0x90, 0x90, 255);
    let guide = Rgba::new(0x3a, 0x8a, 0xa8, 255);
    for y in 0..total_h as i32 {
        for x in 0..total_w as i32 {
            out.set_pixel(x, y, bg);
        }
    }
    let copy_w = rw.min(total_w.saturating_sub(left_m));
    let copy_h = rh.min(total_h.saturating_sub(top_m));
    for y in 0..copy_h as i32 {
        for x in 0..copy_w as i32 {
            out.set_pixel(left_m as i32 + x, top_m as i32 + y, buf.get_pixel(x, y));
        }
    }
    // Numeric ticks every 32 px along top and left rulers.
    let step = 32u32;
    let mut x = 0u32;
    while x < copy_w {
        let px = (left_m + x) as i32;
        out.set_pixel(px, top_m as i32 - 2, tick);
        out.set_pixel(px, top_m as i32 - 1, tick);
        draw_3x5_num(&mut out, x, px + 1, 2, fg);
        x += step;
    }
    let mut y = 0u32;
    while y < copy_h {
        let py = (top_m + y) as i32;
        out.set_pixel(left_m as i32 - 2, py, tick);
        out.set_pixel(left_m as i32 - 1, py, tick);
        draw_3x5_num(&mut out, y, 1, py, fg);
        y += step;
    }
    // Subtle 1/8 bbox tick marks along the outer edge of the ruler margins.
    if let Some([x0, y0, x1, y1]) = bbox {
        for k in 0..=8 {
            let bx = x0 + ((x1 - x0) * k) / 8;
            let by = y0 + ((y1 - y0) * k) / 8;
            let gx = (left_m as i32 + bx).clamp(left_m as i32, total_w as i32 - 1);
            let gy = (top_m as i32 + by).clamp(top_m as i32, total_h as i32 - 1);
            out.set_pixel(gx, top_m as i32 - 1, guide);
            out.set_pixel(left_m as i32 - 1, gy, guide);
        }
    }
    encode_png_compact(&out)
        .map_err(|e| StoreError::internal(format!("Failed to encode reference ruler PNG: {e}")))
}

fn handle_read_sprite(
    store: &mut LocalStore,
    obj: &Map<String, Value>,
) -> Result<Value, StoreError> {
    let id = sprite_id_of(obj)?;
    let mut req_obj = obj.clone();
    req_obj.remove("sprite_id");
    let req: ReadRequest = parse_input(&Value::Object(req_obj).to_string())?;
    let (result, reloaded) = store.read_sprite(&id, &req)?;
    let text = serde_json::to_string_pretty(&result)
        .map_err(|e| StoreError::internal(format!("Could not serialize ReadResult: {e}")))?;
    // The data stays one JSON text; a reload is said in a second one.
    let mut content = vec![json!({ "type": "text", "text": text })];
    if reloaded {
        content.push(json!({ "type": "text", "text": RELOAD_NOTE }));
    }
    Ok(json!({ "content": content }))
}

fn parse_export_options(opts_obj: &Map<String, Value>) -> Result<ExportOptions, StoreError> {
    let mut opts_obj = opts_obj.clone();
    // Strip a matching trailing extension if a caller accidentally includes one (e.g. "hero.png").
    if let (Some(Value::String(fname)), Some(Value::String(fmt))) =
        (opts_obj.get("filename").cloned(), opts_obj.get("format").cloned())
    {
        let ext = match fmt.as_str() {
            "png" | "sheet" => Some(".png"),
            "gif" => Some(".gif"),
            "svg" => Some(".svg"),
            "aseprite" => Some(".aseprite"),
            _ => None,
        };
        if let Some(ext) = ext {
            if let Some(stripped) = fname.strip_suffix(ext) {
                if !stripped.is_empty() {
                    opts_obj.insert("filename".into(), Value::String(stripped.to_owned()));
                }
            }
        }
    }
    Ok(parse_input(&Value::Object(opts_obj).to_string())?)
}

fn handle_export(store: &mut LocalStore, obj: &Map<String, Value>) -> Result<Value, StoreError> {
    let id = sprite_id_of(obj)?;
    let mut opts_obj = obj.clone();
    opts_obj.remove("sprite_id");
    let opts = parse_export_options(&opts_obj)?;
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
    let rulers = if img.rulers { " The rulers on the top and left label sprite x and y." } else { "" };
    let reduced = img
        .reduced_from
        .map(|asked| format!(" Scale {asked} is over the limit (scale 16, 2048 px per side), so the largest that fits was used."))
        .unwrap_or_default();
    format!(
        "Preview: {frames} as a {}x{} PNG at scale {}.{reduced}{rulers}",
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
            "- {} ({}, {} bytes): {}{}",
            f.name,
            f.mime,
            f.size,
            f.path.display(),
            if f.replaced { " (replaced the earlier file of this name; pass filename to keep both)" } else { "" }
        ));
    }
    lines.join("\n")
}

/// Whether an rgba sprite has no palette: it holds no visible color.
fn no_palette(s: &SpriteSummary) -> bool {
    s.color_mode == ColorModeSpec::Rgba && s.palette.iter().all(|c| c.len() == 9 && c.ends_with("00"))
}

/// The palette by index, such as `Palette: 0 #000000, 1 #1d2b53`. Long palettes are cut at 64
/// entries; read_sprite returns all of them.
pub fn palette_line(s: &SpriteSummary) -> String {
    if no_palette(s) {
        return "Palette: none set, so any color can be used. set_palette takes a preset or your own colors.".into();
    }
    let shown: Vec<String> = s.palette.iter().take(64).enumerate().map(|(i, c)| format!("{i} {c}")).collect();
    let more = if s.palette.len() > shown.len() {
        format!(
            ", and {} more (read_sprite with include [\"palette\"] lists all)",
            s.palette.len() - shown.len()
        )
    } else {
        String::new()
    };
    let rgba = serde_json::to_value(s.color_mode).ok().as_ref().and_then(Value::as_str) == Some("rgba");
    let locked = if s.palette_lock && rgba { " (locked: drawing snaps to these)" } else { "" };
    format!("Palette{locked}: {}{more}", shown.join(", "))
}

/// What a batch changed, in lines: the changed cels with pixel counts and bounding boxes, the
/// color count, and the engine's notes.
pub fn report_lines(report: &EditReport) -> Vec<String> {
    let mut lines = Vec::new();
    if report.changes.is_empty() {
        lines.push("Changed: no pixels.".to_owned());
    } else {
        let cels: Vec<String> = report
            .changes
            .iter()
            .map(|c| {
                let bounds = c
                    .bounds
                    .map(|b| format!(" in [{}, {}, {}, {}]", b[0], b[1], b[2], b[3]))
                    .unwrap_or_default();
                format!("{} frame {}: {} px{bounds}", c.layer_name, c.frame, c.pixels_changed)
            })
            .collect();
        let more = if report.more_changes > 0 {
            format!("; and {} more cels", report.more_changes)
        } else {
            String::new()
        };
        lines.push(format!("Changed: {}{more}. Colors in those cels: {}.", cels.join("; "), report.colors));
    }
    lines.extend(report.notes.iter().map(|n| format!("Note: {n}")));
    lines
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
        if no_palette(s) {
            "no palette set".into()
        } else {
            format!(
                "palette {} colors{transparent}{}",
                s.palette_size,
                if s.palette_lock { ", locked" } else { "" }
            )
        },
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

/// Definitions written as one word in signatures, because the tool description explains them once.
const FORM_ALIASES: &[(&str, &str)] = &[("ColorRef", "color"), ("LayerRef", "layer"), ("FrameSel", "frames")];

fn is_scalar_form(form: &str) -> bool {
    matches!(form, "int" | "num" | "str" | "bool" | "any")
}

fn is_alias_form(form: &str) -> bool {
    FORM_ALIASES.iter().any(|(_, alias)| *alias == form)
}

fn field_rank(field: &str) -> usize {
    FIELD_ORDER.iter().position(|f| *f == field).unwrap_or(FIELD_ORDER.len())
}

fn number_text(v: &Value) -> Option<String> {
    let f = v.as_f64()?;
    Some(if f.fract() == 0.0 { format!("{}", f as i64) } else { format!("{f}") })
}

/// Whether `form` is an integer range such as `1..64`.
fn is_range(form: &str) -> bool {
    let int = |s: &str| {
        let digits = s.strip_prefix('-').unwrap_or(s);
        !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
    };
    form.split_once("..").is_some_and(|(a, b)| int(a) && int(b))
}

/// The JSON a schema accepts, written compactly: `"square"|"circle"`,
/// `{size: 1..64, shape?: "square"|"circle"}`, `[int, int]`. Objects nested deeper than one level
/// are `{...}`.
pub fn schema_form(defs: &Map<String, Value>, schema: &Value, depth: usize) -> String {
    let empty = Map::new();
    let Some(mut node) = schema.as_object() else {
        return "any".into();
    };
    if let Some(r) = node.get("$ref").and_then(Value::as_str) {
        let name = r.trim_start_matches("#/definitions/");
        if let Some((_, alias)) = FORM_ALIASES.iter().find(|(n, _)| *n == name) {
            return (*alias).into();
        }
        node = defs.get(name).and_then(Value::as_object).unwrap_or(&empty);
    }
    if let Some(values) = node.get("enum").and_then(Value::as_array) {
        return values.iter().map(Value::to_string).collect::<Vec<_>>().join("|");
    }
    for key in ["oneOf", "anyOf"] {
        if let Some(alts) = node.get(key).and_then(Value::as_array) {
            let mut forms: Vec<String> = Vec::new();
            for alt in alts {
                if alt.get("type").and_then(Value::as_str) == Some("null") {
                    continue;
                }
                let form = schema_form(defs, alt, depth);
                if !forms.contains(&form) {
                    forms.push(form);
                }
            }
            let sep = if forms.iter().all(|f| f.starts_with('"')) { "|" } else { " | " };
            return forms.join(sep);
        }
    }
    if let Some([only]) = node.get("allOf").and_then(Value::as_array).map(Vec::as_slice) {
        return schema_form(defs, only, depth);
    }
    let ty = match node.get("type") {
        Some(Value::String(s)) => s.as_str(),
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).find(|t| *t != "null").unwrap_or(""),
        _ => "",
    };
    match ty {
        "integer" | "number" => {
            match (node.get("minimum").and_then(number_text), node.get("maximum").and_then(number_text)) {
                (Some(min), Some(max)) => format!("{min}..{max}"),
                _ if ty == "integer" => "int".into(),
                _ => "num".into(),
            }
        }
        "string" => "str".into(),
        "boolean" => "bool".into(),
        "array" => match node.get("items") {
            Some(Value::Array(items)) => {
                let forms: Vec<String> = items.iter().map(|i| schema_form(defs, i, depth + 1)).collect();
                format!("[{}]", forms.join(", "))
            }
            None | Some(Value::Null) => "[...]".into(),
            Some(items) => {
                let item = schema_form(defs, items, depth + 1);
                let min = node.get("minItems").and_then(Value::as_u64);
                // A fixed-length list, such as a point.
                match min {
                    Some(n) if (1..=4).contains(&n) && node.get("maxItems").and_then(Value::as_u64) == min => {
                        format!("[{}]", vec![item; n as usize].join(", "))
                    }
                    _ => format!("[{item}, ...]"),
                }
            }
        },
        "object" => {
            let Some(props) = node.get("properties").and_then(Value::as_object) else {
                return match node.get("additionalProperties") {
                    Some(extra @ Value::Object(_)) => format!("{{<key>: {}}}", schema_form(defs, extra, depth + 1)),
                    _ => "{...}".into(),
                };
            };
            if depth >= 2 {
                return "{...}".into();
            }
            let required: HashSet<&str> = node
                .get("required")
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            // Required fields first, then in the usual order. A plain value shows only its name.
            let mut keys: Vec<&String> = props.keys().collect();
            keys.sort_by_key(|k| (!required.contains(k.as_str()), field_rank(k)));
            let parts: Vec<String> = keys
                .into_iter()
                .map(|key| {
                    let form = schema_form(defs, &props[key], depth + 1);
                    let plain = is_scalar_form(&form) || is_alias_form(&form) || form == "[int, int]";
                    let mark = if required.contains(key.as_str()) { "" } else { "?" };
                    if plain {
                        format!("{key}{mark}")
                    } else {
                        format!("{key}{mark}: {form}")
                    }
                })
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
        _ => "any".into(),
    }
}

/// The form of one field of one op, or `None` for plain values (a number, a string, a flag) and
/// points, which need no explaining.
fn field_form(defs: &Map<String, Value>, schema: &Value) -> Option<String> {
    let form = schema_form(defs, schema, 0);
    if is_range(&form) {
        // A range is worth showing unless it is only the limit of the number type.
        let (min, max) = form.split_once("..")?;
        let type_limit =
            matches!(min, "0" | "1" | "-32768") && matches!(max, "65535" | "32767" | "4294967295");
        return (!type_limit).then_some(form);
    }
    let plain = is_scalar_form(&form)
        || is_alias_form(&form)
        || matches!(form.as_str(), "[int, int]" | "[[int, int], ...]" | "[color, ...]");
    (!plain).then_some(form)
}

pub(crate) fn op_variants(defs: &Map<String, Value>) -> &[Value] {
    defs.get("Op")
        .and_then(|o| o.get("oneOf"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

pub(crate) fn variant_name(variant: &Value) -> Option<&str> {
    variant.pointer("/properties/op/enum/0").and_then(Value::as_str)
}

/// Op names in the schema, in schema order.
pub fn schema_op_names(defs: &Map<String, Value>) -> Vec<&str> {
    op_variants(defs).iter().filter_map(variant_name).collect()
}

/// Fields that have the same non-obvious form in two or more ops, such as `brush` or `target`.
/// They are explained once in the tool description instead of in every signature.
pub fn shared_field_forms(defs: &Map<String, Value>) -> Vec<(String, String)> {
    let mut seen: Vec<(String, Vec<(String, usize)>)> = Vec::new();
    for variant in op_variants(defs) {
        let Some(props) = variant.get("properties").and_then(Value::as_object) else {
            continue;
        };
        for (field, schema) in props {
            if field == "op" {
                continue;
            }
            let Some(form) = field_form(defs, schema) else {
                continue;
            };
            let at = seen.iter().position(|(f, _)| f == field).unwrap_or_else(|| {
                seen.push((field.clone(), Vec::new()));
                seen.len() - 1
            });
            let forms = &mut seen[at].1;
            match forms.iter_mut().find(|(f, _)| *f == form) {
                Some(entry) => entry.1 += 1,
                None => forms.push((form, 1)),
            }
        }
    }
    let mut shared = Vec::new();
    for (field, forms) in seen {
        let mut best: Option<(String, usize)> = None;
        for (form, count) in forms {
            if best.as_ref().is_none_or(|(_, n)| count > *n) {
                best = Some((form, count));
            }
        }
        if let Some((form, count)) = best {
            if count >= 2 {
                shared.push((field, form));
            }
        }
    }
    shared
}

/// A compact call signature for one op from its schema variant, such as
/// `add_tag(name, from, to, color?, direction?: "forward"|"reverse"|"ping_pong"|"ping_pong_reverse", repeat?)`.
/// Required fields are plain, optional ones end in `?`, and a field whose value is not a plain
/// number, string, flag, or point shows its JSON form unless `shared_field_forms` explains it.
pub fn op_signature(defs: &Map<String, Value>, shared: &[(String, String)], name: &str) -> String {
    let Some(variant) = op_variants(defs).iter().find(|v| variant_name(v) == Some(name)) else {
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
    let mut fields: Vec<&str> = props.keys().map(String::as_str).filter(|k| *k != "op").collect();
    fields.sort_by_key(|f| (!required.contains(f), field_rank(f)));
    let parts: Vec<String> = fields
        .into_iter()
        .map(|field| {
            let mark = if required.contains(field) { "" } else { "?" };
            match field_form(defs, &props[field]) {
                Some(form) if !shared.iter().any(|(f, s)| f == field && *s == form) => {
                    format!("{field}{mark}: {form}")
                }
                _ => format!("{field}{mark}"),
            }
        })
        .collect();
    format!("{name}({})", parts.join(", "))
}

/// The family lines for `apply_ops`, with each op's signature. An op the families do not list
/// still appears, under "other", so the list cannot silently drift from the schema.
fn op_family_lines(defs: &Map<String, Value>) -> Vec<String> {
    let shared = shared_field_forms(defs);
    let sig = |name: &str| op_signature(defs, &shared, name);
    let mut listed: HashSet<&str> = HashSet::new();
    let mut lines = Vec::new();
    for (family, ops, hint) in OP_FAMILIES {
        listed.extend(ops.iter().copied());
        let sigs: Vec<String> = ops.iter().map(|op| sig(op)).collect();
        // A hint that opens with an op name keeps its lower case.
        let word: String = hint.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        let hint = if word.contains('_') {
            (*hint).to_owned()
        } else {
            let mut chars = hint.chars();
            chars.next().map(|c| format!("{}{}", c.to_uppercase(), chars.as_str())).unwrap_or_default()
        };
        lines.push(format!("- {family}: {}. {hint}.", sigs.join(", ")));
    }
    let other: Vec<String> = schema_op_names(defs).into_iter().filter(|n| !listed.contains(n)).map(sig).collect();
    if !other.is_empty() {
        lines.push(format!("- other: {}.", other.join(", ")));
    }
    lines
}

/// One line giving the form of every field `shared_field_forms` lists.
fn shared_forms_line(defs: &Map<String, Value>) -> String {
    let forms: Vec<String> = shared_field_forms(defs).into_iter().map(|(field, form)| format!("{field}: {form}")).collect();
    format!("Shared fields: {}.", forms.join("; "))
}

/// Arguments with common slips taken as meant: a value quoted twice (`"\"all\""`), `"true"` and
/// `"false"` as strings, and `"row"` for the strip layout. Text the model wrote on purpose
/// (text, names, labels, file names, grid rows) is left alone.
fn loosen(v: Value, key: &str) -> Value {
    const VERBATIM: &[&str] = &["text", "name", "label", "filename", "rows", "legend", "path", "ops_path", "ops_jsonc", "reference_path", "data_base64", "filename_format"];
    match v {
        Value::String(s) if !VERBATIM.contains(&key) => {
            let t = s.trim();
            let t = if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') { &t[1..t.len() - 1] } else { t };
            match t {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                "row" if key == "layout" => Value::String("strip".into()),
                _ => Value::String(t.to_owned()),
            }
        }
        Value::Array(a) => Value::Array(a.into_iter().map(|x| loosen(x, key)).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, x)| { let y = loosen(x, &k); (k, y) }).collect()),
        other => other,
    }
}
