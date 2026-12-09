//! MCP tool definitions, dereferenced JSON Schemas, and tool dispatch.
//!
//! Tool names, descriptions, op signatures, and error JSON match the hosted MCP server, adapted
//! for local disk paths (`import_file.path`, `.aseprite` paths on disk, and local `export` paths).

use crate::store::{ImportRequest, LocalExportFile, LocalStore, StoreError, MAX_INLINE_BYTES, MAX_LABEL_CHARS, MAX_OPS};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Map, Value};
use sprite_engine::export::ExportOptions;
use sprite_engine::lint::EditReport;
use sprite_engine::read::ReadRequest;
use sprite_engine::render::PreviewOptions;
use sprite_engine::schema::{engine_schema, parse_input, parse_ops};
use sprite_engine::session::{
    CreateSpec, ImportSpec, LayerKindName, PaletteFileFormat, PasteSpec, SpriteSummary,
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

/// The drawing method, shared by the server instructions and the tool descriptions, because some
/// clients never show a model the instructions.
macro_rules! drawing_method {
    () => {
        concat!(
            "This is a drawing tool, not a style: you choose the look, palette, size, and level of detail the request calls for. A typical flow is create_sprite, a few apply_ops batches with preview: true, a look at a clean preview, fixes, then export.\n",
            "What makes sprites read well at any size: a clear silhouette that shows the subject's own proportions, pose, and the parts that stick out (use polygons and thick lines for thin or pointed parts, not only ellipses and boxes); the subject as large as its proportions allow, with a 1 px margin if it has an outline; one consistent light direction; enough contrast between neighboring parts.\n",
            "Two ways to shade, and you can mix them:\n",
            "- Quick: draw each part on its own layer as filled shapes in one flat base color, run the finish op once (it shades every flat part into a rounded form, light from the top left, and outlines it, on every frame), then add details on top: eyes, glints, a few texture lines. Fast and reliable for small icons and items (about 16 to 32 px) and for first drafts. Running finish twice shades the shading.\n",
            "- By hand: build a ramp of 3 to 6 tones per material (hue-shifted: warmer, lighter highlights and cooler, more saturated shadows usually look richer than plain darker copies), shade forms yourself with shapes, lines, pixels, and pixels_grid, outline selectively (outline colors taken from the material they wrap, broken where light hits), and add material texture as deliberate pixel clusters (hair strands, fur clumps, cloth folds, chainmail, wood grain, metal glints). Work in passes: big shapes, form shading, outlines, texture, face and small details. This is how detailed characters, large sprites, and specific art styles are made.\n",
            "Color: use as many colors as the style needs. Retro looks have real limits (an 8-bit sprite uses about 3 colors plus transparency; a hardware palette such as gameboy or pico-8 is fixed); use a preset palette with palette_lock true to stay on one. Detailed modern pixel art often uses 30 or more.\n",
            "Check your work: request a preview with every batch, look at a clean preview, name what reads as flat, muddy, noisy, or unclear, and fix it before export.\n",
            "Animation: draw frame 0, add_frame copy: true for each frame, change what moves per frame, compare frames with a strip preview and onion skin, then add a tag and set_frame_duration. If you use finish, run it once at the end; it covers every frame.\n",
        )
    };
}

pub const INSTRUCTIONS: &str = concat!(
    "Sprite Engine makes pixel art sprites and animations, saved as real .aseprite files on local disk. Sprites survive a server restart; the undo history does not.\n",
    drawing_method!(),
    "Every tool except create_sprite, import_file, and list_sprites takes the sprite_id they return. Errors are tool results with code, message, and op_index: fix the call and retry."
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
        &["pixels", "pixels_grid", "line", "rect", "ellipse", "polygon", "curve", "fill", "gradient", "text", "erase"],
        "pixels_grid draws text rows through a legend (mode \"replace\" also erases under blank cells); filled fills rect, ellipse, and polygon; gradient fills the whole cel or the selection and refuses to cover existing pixels without overwrite: true; text draws a built-in pixel font (ASCII; \"5x7\" is 6 px per character and 9 px per line, \"3x5\" is 4 px per character and 6 px per line, capitals and digits only)",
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

    let create_schema = {
        let mut s = deref_def(&defs, "CreateSpec");
        if let Some(obj) = s.as_object_mut() {
            obj.insert("type".into(), json!("object"));
        }
        s
    };

    let preview_keys: Map<String, Value> = preview_schema
        .get("properties")
        .and_then(Value::as_object)
        .map(|props| props.keys().map(|k| (k.clone(), json!({}))).collect())
        .unwrap_or_default();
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
                "description": "Operations, applied in order as one undo step. See the tool description for every op name.",
                "items": { "type": "object" }
            },
            "label": {
                "type": "string",
                "maxLength": MAX_LABEL_CHARS,
                "description": "A name for this undo step, such as \"draw sword\"."
            },
            "preview": {
                "description": "true for a default preview, or an object of render_preview options (frames, layout, scale, style, background, rulers, grid, checkerboard, frame_labels, layers, include_hidden, onion). Recommended on every batch.",
                "anyOf": [
                    { "type": "boolean" },
                    { "type": "object", "properties": Value::Object(preview_keys), "additionalProperties": false }
                ]
            }
        },
        "required": ["sprite_id", "ops"],
        "additionalProperties": false
    });

    let op_lines = op_family_lines(&defs);
    let shared_line = shared_forms_line(&defs);

    let specs: Vec<(&str, String, Value, bool, bool)> = vec![
        (
            "create_sprite",
            [
                "Creates a new sprite, saves it as a real .aseprite file on disk, and returns its sprite_id, which every other tool takes. Start here, or with import_file to open an existing file.",
                r#"The sprite starts with one frame (frame 0) and one image layer named "Layer 1"."#,
                r#"Fields: width and height (required, 1 to 1024 px), name, color_mode ("rgba" default, "indexed", "grayscale"), palette (a preset or a list of hex colors), palette_lock (true snaps everything drawn to the nearest palette color, so the sprite cannot drift off its palette), background (fills frame 0 of the bottom layer, which is renamed "Background")."#,
                "The result lists the palette colors by index. Give the palette the colors your style needs: a few base colors if you will shade with finish, full ramps per material if you will shade by hand, or a preset with palette_lock for a fixed retro palette. Colors can also be added later. 16x16 to 64x64 px suits most game sprites; detailed characters and portraits go up to 128 px or more.",
                "Then draw with apply_ops; its description covers ways to work.",
                r#"Palette presets: "endesga-32" (default), "pico-8", "sweetie-16", "db16", "db32", "gameboy", "grayscale-16"."#,
                r##"Colors everywhere are "#rgb", "#rrggbb", "#rrggbbaa", "transparent", or a palette entry {"index": n}."##,
                r#"Gotcha: in indexed mode a transparent entry is put at index 0 when the first palette color is opaque, so every palette color shifts up by one ({"index": 1} is then the first color). Check transparent_index in the summary before using index colors, or use hex colors. An indexed sprite holds palette entries only: any other color becomes the nearest entry, and a partly transparent pixel becomes opaque or clear."#,
                r##"Example: {"width": 32, "height": 32, "color_mode": "rgba", "palette": "pico-8", "palette_lock": true, "background": "#1d2b53", "name": "hero"}"##,
            ]
            .join("\n"),
            create_schema,
            false,
            false,
        ),
        (
            "import_file",
            [
                r#"Brings in a file: .aseprite or .ase, PNG, GIF, or a PNG sprite sheet cut into equal frames. Without sprite_id it creates a new sprite; opening an existing .aseprite file by local path edits that file in place. With sprite_id it adds the file to that sprite as a new top layer (one undo step), flattened, placed by as_layer {"name", "frame", "x", "y"}. Returns the sprite_id, the file path, a summary, and warnings for data that could not be kept. Pass preview (true, or render_preview options) to also get a PNG of the result."#.to_owned(),
                format!("Give exactly one source: path (a local file path, up to 25 MB), data_base64 (the file in base64, at most {} KB decoded), or from_sprite_id to copy another sprite into sprite_id as a layer (for reusing a character, prop, or tile across sprites).", MAX_INLINE_BYTES / 1024),
                r#"spec.filename names the sprite (folders and extension are dropped). spec.format: "auto" (default, detected from the bytes), "aseprite", "png", "gif", or {"sheet": {"frame_width", "frame_height", "padding", "spacing", "columns", "rows", "max_frames"}}."#.to_owned(),
                "A sheet is read left to right, then top to bottom. padding is the border around the whole sheet and spacing the gap between frames, both in pixels.".to_owned(),
                "Gotcha: a PNG imports as a single frame. To split a strip or grid into frames, use the sheet format.".to_owned(),
                "A source with several frames lands on as_layer.frame and the frames after it; frames that do not fit are left out and reported, so add frames first. Pixels outside the canvas are cut off.".to_owned(),
                r#"Palette files: spec.format "palette_gpl", "palette_pal", or "palette_hex" together with sprite_id replaces that sprite's palette as one undo step and adds no layer."#.to_owned(),
                r#"Example: {"path": "./assets/coin.png", "spec": {"format": {"sheet": {"frame_width": 8, "frame_height": 8, "padding": 2, "spacing": 1}}}}"#.to_owned(),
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
                r#"Each item is {"op": "<name>", ...fields}. Points are [x, y] from the top left (0, 0). A color is a hex string, "transparent", or {"index": n}. A layer is its id or exact name. frames is an index, a list, {"from", "to"}, {"tag"}, or "all". A target with "frames" in place of "frame" (default 0) repeats the operation on each of those frames."#.to_owned(),
                "Operations by family, as op(fields): required fields are plain, optional ones end in ?, and a field that is not a plain number, string, flag, or point shows its JSON form:".to_owned(),
                op_lines.join("\n"),
                shared_line,
                r#"Check your work: pass preview (true, or render_preview options such as {"frames": "all", "scale": 4}) to get a PNG of the result from the same call. Request one with every batch. The text result also says what changed (each cel, how many pixels, and their bounding box as [x, y, w, h]) and notes likely mistakes: colors outside the palette, a cel mostly overwritten, stray single pixels, a selection left active."#.to_owned(),
                r#"Gotchas: drawing on a hidden or locked layer (or one inside a hidden or locked group) fails until set_layer makes it visible and unlocked. In pixels_grid, "." and space leave the pixel unchanged unless mode is "replace". In indexed mode palette indexes may be shifted by one (see transparent_index). While a selection exists, drawing, effects, and transforms only touch selected pixels; deselect when done."#.to_owned(),
                format!(r#"Errors are {{"code", "message", "op_index", "details"}}: op_index is the failing operation and the message names the field path and the accepted forms. Nothing was applied, so fix that operation and send the batch again. At most {MAX_OPS} operations per batch."#),
                r##"Example of the quick way, a 24x24 mushroom (flat parts, one finish, then details): {"sprite_id": "spr_...", "ops": [{"op": "add_layer", "name": "stem"}, {"op": "rect", "target": {"layer": "stem"}, "from": [9, 12], "to": [14, 21], "color": "#e8c9a0", "filled": true}, {"op": "add_layer", "name": "cap"}, {"op": "ellipse", "target": {"layer": "cap"}, "from": [2, 3], "to": [21, 14], "color": "#b13e53", "filled": true}, {"op": "finish"}, {"op": "ellipse", "target": {"layer": "cap"}, "from": [6, 6], "to": [8, 8], "color": "#f4f4f4", "filled": true}, {"op": "ellipse", "target": {"layer": "cap"}, "from": [14, 5], "to": [16, 7], "color": "#f4f4f4", "filled": true}, {"op": "pixels", "target": {"layer": "stem"}, "points": [[10, 16], [13, 16]], "color": "#1a1c2c"}], "label": "mushroom", "preview": {"scale": 8}}"##.to_owned(),
            ]
            .join("\n"),
            apply_ops_schema,
            false,
            false,
        ),
        (
            "render_preview",
            [
                "Renders the sprite to a PNG you can look at: one frame, a strip, or a grid of frames, scaled up with nearest neighbor. Previews are how you check your work: after edits, to compare animation frames side by side, or to look at one layer. They are not stored on disk.",
                r#"Two styles. "inspect" (default) is for editing: a pixel grid, a checkerboard behind transparency, and rulers along the top and left whose ticks give the sprite x and y of the pixel under them, so you can read coordinates off the image. "clean" is for judging the art as a viewer sees it: no grid or rulers, a flat background, each frame sized to about 256 px. Look at a clean preview before calling a sprite finished."#,
                r#"Fields: frames (an index, a list, {"from", "to"}, {"tag": "walk"}, or "all"; default frame 0), layout ("single", "strip", "grid"; default single for one frame, grid for several), scale (1 to 16; default fits the image within 512 px), style, background (a hex color behind transparent pixels in place of the checkerboard), rulers (default on in "inspect"), grid (default on at scale 4 and up in "inspect"), checkerboard, frame_labels, layers (render only these), include_hidden, onion ({"prev": n, "next": n} faint neighboring frames)."#,
                "Returns the image, then a line with the frames shown, the image size, and a one-line sprite summary.",
                "Gotcha: rulers add a dark margin, and frame_labels (default true in strip and grid) add a band with each frame index above every frame and 1 px separators, so the image is larger than frames x width x scale. Set both to false for exact sizes.",
                r#"Example: {"sprite_id": "spr_...", "frames": {"tag": "bounce"}, "layout": "strip", "scale": 8, "style": "inspect", "rulers": true, "grid": true, "onion": {"prev": 1, "next": 0}, "frame_labels": true}"#,
            ]
            .join("\n"),
            with_sprite_id(&defs, "PreviewOptions", &[]),
            true,
            false,
        ),
        (
            "read_sprite",
            [
                "Reads a sprite as data: its structure (size, color mode, frames, layers with ids and visible and locked flags, tags, selection), its palette, the pixels of one region, or its undo history.",
                "Use it to find layer ids and names before editing, to check the palette and transparent_index, or to get exact pixels. To judge how the sprite looks, render_preview is better.",
                r#"Fields: include (any of "structure", "palette", "pixels", "lint", "history"; default ["structure"]); pixels: {"target": {"layer", "frame"}, "region": {"x", "y", "w", "h"}, "composite"} where composite true reads the flattened frame instead of one layer."#,
                r#""history" returns the undo steps: {"labels" (oldest first, at most 100), "cursor" (how many are applied; labels[cursor - 1] is what undo would undo), "can_undo", "can_redo"}."#,
                r#""lint" checks the sprite as it renders and returns counts, examples, and advice: colors outside the palette, pairs of colors too close to tell apart, isolated single pixels, single-pixel bumps and notches on straight edges (jaggies), bands of color that line up exactly (banding), and partly transparent pixels. Run it before exporting."#,
                "Regions are at most 64x64 px and default to the whole sprite when it is at most 64x64.",
                r#"Pixels come back as text rows plus a legend mapping each character to a color, with "." for transparent: the form pixels_grid accepts, so you can edit rows and draw them back with mode "replace" (in the default mode "." does not erase)."#,
                r#"Example: {"sprite_id": "spr_...", "include": ["structure", "palette", "pixels"], "pixels": {"target": {"layer": "Layer 1", "frame": 0}, "region": {"x": 4, "y": 4, "w": 6, "h": 5}, "composite": false}}"#,
            ]
            .join("\n"),
            with_sprite_id(&defs, "ReadRequest", &[]),
            true,
            false,
        ),
        (
            "undo",
            [
                "Undoes the newest step on a sprite and updates its .aseprite file: one apply_ops batch (or one import into the sprite) per call, so a batch comes back as a whole.",
                "Use it to back out a batch that looked wrong in its preview instead of drawing over it, then send a corrected batch.",
                "Returns the label of the step undone, the sprite summary, and the palette as it is now. With nothing left to undo it says so; that is not an error.",
                "Redo with redo. Applying a new batch after undoing discards the steps that could have been redone. The undo history lives in the running server: it holds the last 100 steps and starts empty when the server restarts (the sprites themselves are kept).",
                r#"Example: {"sprite_id": "spr_..."}"#,
            ]
            .join("\n"),
            only_sprite_id.clone(),
            false,
            false,
        ),
        (
            "redo",
            [
                "Redoes the step most recently undone with undo, restoring that whole batch, and updates the .aseprite file.",
                "Returns the label of the step redone, the sprite summary, and the palette as it is now. With nothing to redo it says so; that is not an error.",
                "Redo only works until the next apply_ops: a new batch discards the undone steps.",
                r#"Example: {"sprite_id": "spr_..."}"#,
            ]
            .join("\n"),
            only_sprite_id.clone(),
            false,
            false,
        ),
        (
            "export",
            [
                "Exports a sprite to local files in the exports folder and returns their absolute file paths, as text and as resource links.",
                r#"Formats: "aseprite" (the whole sprite; opens in Aseprite and imports back here), "png" (one PNG per frame), "gif" (one animation), "sheet" (a sprite sheet PNG plus JSON data identical to Aseprite --sheet --data), "svg" (one per frame)."#,
                r#"Fields: format (required), filename (base name without extension; default the sprite name), frames (an index, a list, {"from", "to"}, {"tag": "walk"}, or "all"), layers (render only these), scale (1 to 16), and sheet for the "sheet" format."#,
                r#"sheet fields: layout ("horizontal" default, "vertical", {"rows": {"columns": n}}, {"columns": {"rows": n}}, "packed"), json ("hash" default, or "array"), border_padding, shape_padding, inner_padding, trim, extrude, split_layers, split_tags, filename_format."#,
                r#"Gotcha: "aseprite" always holds every frame and layer at scale 1, so leave frames, layers, and scale out for it. The sprite's own .aseprite file is already kept up to date on every edit; its path is in each result."#,
                r#"Example: {"sprite_id": "spr_...", "format": "sheet", "frames": {"tag": "blink"}, "scale": 2, "sheet": {"layout": {"rows": {"columns": 2}}, "trim": true, "border_padding": 1, "shape_padding": 1, "json": "array", "filename_format": "{tag}_{frame}"}}"#,
            ]
            .join("\n"),
            with_sprite_id(&defs, "ExportOptions", &["format"]),
            false,
            false,
        ),
        (
            "list_sprites",
            "Lists tracked local sprites, most recently used first: sprite_id, name, path, width, height, frames, layers, created_at, and last_used_at.\nUse it to find a sprite_id from an earlier session, or to pick sprites to delete.\nExample: {}".into(),
            json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            true,
            false,
        ),
        (
            "delete_sprite",
            "Removes a sprite and its undo history. This cannot be undone. Also deletes its .aseprite file if sprite-engine created it (never deletes files imported from an existing local .aseprite path). Exported files stay.\nExample: {\"sprite_id\": \"spr_...\"}".into(),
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
        "create_sprite" => {
            let spec: CreateSpec = parse_input(&Value::Object(obj.clone()).to_string())?;
            let created = store.create_sprite(&spec)?;
            Ok(text_result(&[
                format!("Created sprite {}.", created.sprite_id),
                format!("File: {}", created.path.display()),
                format!("Sprite: {}", summary_line(&created.summary)),
                palette_line(&created.summary),
                "Next: draw with apply_ops (preview: true), quick with flat shapes and finish, or shaded by hand in passes.".into(),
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
            if out.changed {
                lines.push(palette_line(&out.summary));
            }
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
            if out.changed {
                lines.push(palette_line(&out.summary));
            }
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

fn handle_apply_ops(store: &mut LocalStore, obj: &Map<String, Value>) -> Result<Value, StoreError> {
    for k in obj.keys() {
        if !matches!(k.as_str(), "sprite_id" | "ops" | "label" | "preview") {
            return Err(StoreError::invalid_input(format!(
                "Unknown field \"{k}\" in apply_ops. The fields are sprite_id, ops, label, preview."
            )));
        }
    }
    let id = sprite_id_of(obj)?;
    let ops_val = obj
        .get("ops")
        .ok_or_else(|| StoreError::invalid_input("\"ops\" is required and must be an array."))?;
    let ops = parse_ops(&ops_val.to_string())?;
    let label = opt_str(obj, "label")?;
    let preview_opts = preview_options_of(obj)?;

    let outcome = store.apply_ops(&id, &ops, label, preview_opts.as_ref())?;
    let mut lines = Vec::new();
    if outcome.reloaded_from_disk {
        lines.push(RELOAD_NOTE.into());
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
    lines.extend(report_lines(&outcome.result.report));
    lines.push(format!("File: {}", outcome.path.display()));
    lines.push(format!("Sprite: {}", summary_line(&outcome.result.summary)));
    if outcome.result.palette_changed {
        lines.push(palette_line(&outcome.result.summary));
    }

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
    let rulers = if img.rulers { " The rulers on the top and left label sprite x and y." } else { "" };
    format!(
        "Preview: {frames} as a {}x{} PNG at scale {}.{rulers}",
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

/// The palette by index, such as `Palette: 0 #000000, 1 #1d2b53`. Long palettes are cut at 64
/// entries; read_sprite returns all of them.
pub fn palette_line(s: &SpriteSummary) -> String {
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
        format!(
            "palette {} colors{transparent}{}",
            s.palette_size,
            if s.palette_lock { ", locked" } else { "" }
        ),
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

fn op_variants(defs: &Map<String, Value>) -> &[Value] {
    defs.get("Op")
        .and_then(|o| o.get("oneOf"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn variant_name(variant: &Value) -> Option<&str> {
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
    const VERBATIM: &[&str] = &["text", "name", "label", "filename", "rows", "legend", "path", "data_base64", "filename_format"];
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
