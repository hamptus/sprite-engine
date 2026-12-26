//! The engine session: one document, edited by atomic batches of operations.

use crate::{
    apply::apply_op,
    error::{EngineError, ErrorCode},
    export::{ExportFile, ExportOptions},
    refs::MAX_NAME_CHARS,
    ops::{BlendModeSpec, DirectionSpec, Op},
    read::{ReadRequest, ReadResult},
    refs::{parse_hex_color, resolve_color, ColorRef},
    render::{PreviewOptions, RenderedImage},
};
pub use crate::record::UndoRecord;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sprite_core::{
    codecs::{
        aseprite::decode_aseprite_with_warnings,
        gif_codec::decode_gif,
        import_any_document,
        png_atlas::{import_png_document, import_spritesheet_grid, SpritesheetImportOptions},
        project::{load_project_bytes, save_project_bytes, save_project_chunks},
    },
    color::Rgba,
    document::{ColorMode, Document, LayerId, LayerKind},
    error::{validate_dimensions, SpriteError, LIMIT_SPRITE_DIM, MAX_CANVAS_DIM},
    palette::{Palette, PaletteFormat},
};

/// Pixel format of a sprite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ColorModeSpec {
    /// Full color with alpha (the default).
    #[default]
    Rgba,
    /// Palette indexes. One palette entry is the transparent color (see `transparent_index` in the
    /// sprite summary), normally index 0.
    Indexed,
    /// Shades of gray with alpha.
    Grayscale,
}

/// A palette: a preset name (`"endesga-32"`, `"pico-8"`, `"sweetie-16"`, `"db16"`, `"db32"`,
/// `"gameboy"`, `"grayscale-16"`) or a list of 1 to 256 hex colors. In indexed mode, when the
/// first color is opaque a transparent entry is put in front of it at index 0, so every given
/// color (and every preset color) moves up one index: `{ "index": 1 }` is then the first color.
/// The sprite summary's `transparent_index` tells which case applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PaletteSpec {
    /// Preset name.
    Preset(String),
    /// Hex colors such as `"#1a1c2c"`.
    Colors(Vec<String>),
}

/// Settings for a new sprite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateSpec {
    /// Width in pixels, 1..=1024.
    #[schemars(range(min = 1, max = 1024))]
    pub width: u32,
    /// Height in pixels, 1..=1024.
    #[schemars(range(min = 1, max = 1024))]
    pub height: u32,
    /// `"rgba"` (default), `"indexed"`, or `"grayscale"`.
    #[serde(default)]
    pub color_mode: ColorModeSpec,
    /// Palette preset or color list. An rgba sprite starts without a palette when this is omitted,
    /// so any color may be used. Indexed mode and `palette_lock` cannot work without one, so there
    /// it defaults to `"endesga-32"` (`"grayscale-16"` in grayscale).
    /// In indexed mode a transparent entry is added at index 0 when the first color is opaque,
    /// which shifts every given or preset color up one index; check `transparent_index` in the
    /// summary before using `{ "index": n }` colors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<PaletteSpec>,
    /// Fill the first frame of the bottom layer (renamed `"Background"`) with this color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<ColorRef>,
    /// Sprite name, at most 256 characters. Defaults to `"Sprite"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Snap everything drawn to the nearest palette color, so the sprite never leaves its
    /// palette (see the `set_palette_lock` operation). Defaults to false.
    #[serde(default)]
    pub palette_lock: bool,
}

/// Where a pasted image goes in an existing sprite.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PasteSpec {
    /// Name of the new layer, at most 256 characters. Defaults to the source's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Frame that receives the source's first frame. Later source frames go to the frames after
    /// it; source frames past the sprite's last frame are left out. Defaults to 0.
    #[serde(default)]
    pub frame: usize,
    /// Canvas x of the source's left edge. Defaults to 0.
    #[serde(default)]
    pub x: i32,
    /// Canvas y of the source's top edge. Defaults to 0.
    #[serde(default)]
    pub y: i32,
}

/// File format of an import.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportFormat {
    /// Detect the format from the file's first bytes: `.aseprite`/`.ase`, PNG (one frame), or GIF.
    /// The default.
    #[default]
    Auto,
    /// An Aseprite `.aseprite` or `.ase` file. Data the engine cannot keep is reported in the
    /// warnings.
    Aseprite,
    /// A PNG image, imported as a one-frame sprite with one layer.
    Png,
    /// An animated or still GIF; frame delays become frame durations.
    Gif,
    /// A PNG sprite sheet cut into a grid of equal frames, read left to right, then top to
    /// bottom.
    Sheet {
        /// Width of one frame in pixels, 1..=1024.
        #[schemars(range(min = 1, max = 1024))]
        frame_width: u32,
        /// Height of one frame in pixels, 1..=1024.
        #[schemars(range(min = 1, max = 1024))]
        frame_height: u32,
        /// Frames per row to read. Defaults to every frame that fits across the sheet.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        columns: Option<u32>,
        /// Rows to read. Defaults to every row that fits.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rows: Option<u32>,
        /// Transparent border around the whole sheet before the first frame, in pixels (an export's
        /// `border_padding`). Default 0.
        #[serde(default)]
        padding: u32,
        /// Gap between frames, in pixels (an export's `shape_padding`). Default 0.
        #[serde(default)]
        spacing: u32,
        /// Most frames to create, in reading order (at most 512). Defaults to all of them; a sheet
        /// with more than 512 frames fails unless this limits it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_frames: Option<usize>,
    },
}

/// How to read an imported file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportSpec {
    /// `"auto"` (default), `"aseprite"`, `"png"`, `"gif"`, or
    /// `{ "sheet": { "frame_width", "frame_height", ... } }`.
    #[serde(default)]
    pub format: ImportFormat,
    /// Original file name, such as `"walk.png"`. The sprite is named after it, without folders or
    /// extension. Defaults to `"Imported"`.
    #[serde(default)]
    pub filename: String,
}

/// Palette file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaletteFileFormat {
    /// GIMP palette (`.gpl`).
    Gpl,
    /// JASC / Paint Shop Pro palette (`.pal`).
    Pal,
    /// One `rrggbb` hex color per line (`.hex`).
    Hex,
}

/// Duration given to each frame of an imported sprite sheet.
const SHEET_IMPORT_DURATION_MS: u16 = 100;

/// Maps decoder errors for files that are over the sprite caps to `limit_exceeded`.
fn import_error(e: SpriteError) -> EngineError {
    match e {
        SpriteError::InvalidDimensions { width, height } if width.max(height) > MAX_CANVAS_DIM => {
            EngineError::from(SpriteError::limit(
                LIMIT_SPRITE_DIM,
                MAX_CANVAS_DIM as u64,
                width.max(height) as u64,
            ))
        }
        other => EngineError::from(other),
    }
}

/// Cuts `text` to `MAX_NAME_CHARS` characters, warning when it changes.
fn shorten(text: &mut String, what: &str, warnings: &mut Vec<String>) {
    if text.chars().count() > MAX_NAME_CHARS {
        let cut: String = text.chars().take(MAX_NAME_CHARS).collect();
        warnings.push(format!("{what} '{}...' was longer than {MAX_NAME_CHARS} characters and was shortened", cut.chars().take(32).collect::<String>()));
        *text = cut;
    }
}

fn shorten_user_data(ud: &mut sprite_core::userdata::UserData, what: &str, warnings: &mut Vec<String>) {
    if let Some(text) = ud.text.as_mut() {
        shorten(text, &format!("User data text of {what}"), warnings);
    }
}

/// Shortens names and user data text over `MAX_NAME_CHARS` in an imported sprite, so imported
/// sprites follow the same limits as edits.
fn shorten_long_text(doc: &mut Document, warnings: &mut Vec<String>) {
    shorten(&mut doc.name, "Sprite name", warnings);
    shorten_user_data(&mut doc.user_data, "the sprite", warnings);
    let ids: Vec<LayerId> = doc.layers().iter().map(|l| l.id).collect();
    for id in ids {
        if let Some(layer) = doc.layer_mut(id) {
            shorten(&mut layer.name, "Layer name", warnings);
            let label = format!("layer '{}'", layer.name.chars().take(32).collect::<String>());
            shorten_user_data(&mut layer.user_data, &label, warnings);
            for cel in &mut layer.cels {
                shorten_user_data(&mut cel.user_data, &format!("a cel of {label}"), warnings);
            }
        }
    }
    let tag_ids: Vec<u32> = doc.tags().iter().map(|t| t.id).collect();
    for id in tag_ids {
        if let Some(tag) = doc.tag_mut(id) {
            shorten(&mut tag.name, "Tag name", warnings);
            shorten_user_data(&mut tag.user_data, "a tag", warnings);
        }
    }
    let slices: Vec<sprite_core::document::Slice> = doc.slices().to_vec();
    for mut slice in slices {
        let before = warnings.len();
        shorten(&mut slice.name, "Slice name", warnings);
        shorten_user_data(&mut slice.user_data, "a slice", warnings);
        if warnings.len() != before {
            let _ = doc.update_slice(slice);
        }
    }
}

/// The sprite name for an imported file: the file name without folders or extension.
fn import_name(filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    let stem = match base.rfind('.') {
        Some(0) | None => base,
        Some(i) => &base[..i],
    };
    let stem: String = stem.chars().filter(|c| !c.is_control()).take(120).collect();
    if stem.trim().is_empty() {
        "Imported".into()
    } else {
        stem
    }
}

/// Kind of a layer, as reported in summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayerKindName {
    /// A layer of pixels; the only kind drawing operations accept.
    Image,
    /// A folder that holds other layers.
    Group,
    /// A grid of tiles from a tileset.
    Tilemap,
    /// A reference image used as a drawing guide (from imported Aseprite files); image exports
    /// leave it out.
    Reference,
}

/// One layer in a sprite summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LayerSummary {
    /// Layer id. Ids never change, so they are the safest way to refer to a layer.
    pub id: LayerId,
    /// Layer name. Names need not be unique; a name shared by two layers must be replaced by
    /// the id when referring to them.
    pub name: String,
    /// `"image"`, `"group"`, `"tilemap"`, or `"reference"`.
    pub kind: LayerKindName,
    /// Whether the layer is shown. Hidden layers (or layers in a hidden group) reject drawing
    /// with `invalid_input`; show them with `set_layer` first.
    pub visible: bool,
    /// Whether the layer is locked. Locked layers (or layers in a locked group) reject drawing
    /// with `invalid_input`; unlock them with `set_layer` first.
    pub locked: bool,
    /// Layer opacity, 0..=255.
    pub opacity: u8,
    /// How the layer combines with the layers below it.
    pub blend_mode: BlendModeSpec,
    /// Id of the group this layer is in, if any.
    pub parent: Option<LayerId>,
}

/// One tag in a sprite summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TagSummary {
    /// Tag name, usable as `{ "tag": name }` wherever frames are selected.
    pub name: String,
    /// First frame of the tag.
    pub from: usize,
    /// Last frame of the tag (inclusive).
    pub to: usize,
    /// Playback direction.
    pub direction: DirectionSpec,
}

/// Overview of a sprite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SpriteSummary {
    /// Canvas width in pixels.
    pub width: u32,
    /// Canvas height in pixels.
    pub height: u32,
    /// `"rgba"`, `"indexed"`, or `"grayscale"`.
    pub color_mode: ColorModeSpec,
    /// Number of frames.
    pub frames: usize,
    /// Layers from bottom to top. Group children follow the order of this list.
    pub layers: Vec<LayerSummary>,
    /// Animation tags, in timeline order.
    pub tags: Vec<TagSummary>,
    /// Number of palette entries; `{ "index": n }` colors take n from 0 to one less than this.
    pub palette_size: usize,
    /// In indexed mode, the palette index that means transparent. When a sprite is created with
    /// an opaque first color, a transparent entry is put at index 0 and the given colors start at
    /// index 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transparent_index: Option<u8>,
    /// The palette colors by index, as `#rrggbb` (`#rrggbbaa` when not opaque).
    #[serde(default)]
    pub palette: Vec<String>,
    /// Whether the palette lock is on: everything drawn is snapped to the nearest palette color.
    #[serde(default)]
    pub palette_lock: bool,
    /// Bytes of cel data the sprite holds, out of a 32 MB cap.
    pub cel_bytes: u64,
    /// The active selection, or `None` when nothing is selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<SelectionSummary>,
}

/// Bounding box and size of the active selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SelectionSummary {
    /// Left edge of the bounding box.
    pub x: u32,
    /// Top edge of the bounding box.
    pub y: u32,
    /// Bounding box width.
    pub width: u32,
    /// Bounding box height.
    pub height: u32,
    /// Number of selected pixels.
    pub pixels: usize,
}

/// Something an operation created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CreatedRef {
    /// A new layer. `tileset_id` is set for tilemap layers.
    Layer {
        /// Id of the new layer.
        id: LayerId,
        /// Name of the new layer.
        name: String,
        /// Id of the new layer's tileset, for tilemap layers.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tileset_id: Option<u32>,
    },
    /// A new frame at this index (as of the end of the operation that made it).
    Frame {
        /// Frame index, starting at 0.
        index: usize,
    },
    /// A new tag.
    Tag {
        /// Internal tag id (tags are referred to by name).
        id: u32,
        /// Tag name.
        name: String,
    },
    /// A new slice.
    Slice {
        /// Internal slice id (slices are referred to by name).
        id: u32,
        /// Slice name.
        name: String,
    },
    /// Palette entries appended at indexes `first..first + count`.
    PaletteEntries {
        /// Index of the first new entry.
        first: usize,
        /// Number of new entries.
        count: usize,
    },
}

/// Result of a successful batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ApplyResult {
    /// Number of operations applied (the whole batch).
    pub applied: usize,
    /// The sprite after the batch.
    pub summary: SpriteSummary,
    /// Layers, frames, tags, slices, and palette entries the batch created, in order.
    pub created: Vec<CreatedRef>,
    /// What the batch did to the pixels: changed cels with their bounding boxes, color counts,
    /// and notes about likely mistakes.
    #[serde(default)]
    pub report: crate::lint::EditReport,
    /// True when the batch changed the palette.
    #[serde(default)]
    pub palette_changed: bool,
}

/// One sprite being edited. The session owns no undo history: every edit returns an
/// `UndoRecord` for the host to store, and `revert` takes one back.
#[derive(Debug, Clone)]
pub struct Session {
    doc: Document,
}

impl Session {
    /// Creates a new sprite.
    pub fn create(spec: &CreateSpec) -> Result<Session, EngineError> {
        validate_dimensions(spec.width, spec.height)?;
        let mode = match spec.color_mode {
            ColorModeSpec::Rgba => ColorMode::Rgba,
            ColorModeSpec::Indexed => ColorMode::Indexed { transparent_index: 0 },
            ColorModeSpec::Grayscale => ColorMode::Grayscale,
        };
        let name = spec.name.clone().unwrap_or_else(|| "Sprite".into());
        crate::refs::check_name("Sprite name", &name)?;
        let mut doc = Document::new(name, spec.width, spec.height, mode)?;
        doc.palette_lock = spec.palette_lock;
        if let Some(palette) = &spec.palette {
            doc.palette = build_palette(palette)?;
        } else if spec.color_mode == ColorModeSpec::Rgba && !spec.palette_lock {
            // Nothing needs a palette yet, so none is chosen for the caller.
            doc.palette = Palette::from_colors("None", vec![Rgba::TRANSPARENT]);
        }
        if spec.color_mode == ColorModeSpec::Indexed && doc.palette.get(0).is_some_and(|c| c.a != 0) {
            if doc.palette.len() >= 256 {
                return Err(EngineError::invalid(
                    "Indexed palettes need a transparent color at index 0; use at most 255 colors or make the first one \"transparent\"",
                ));
            }
            let colors: Vec<Rgba> = std::iter::once(Rgba::TRANSPARENT)
                .chain(doc.palette.colors().iter().copied())
                .collect();
            doc.palette = Palette::from_colors(doc.palette.name.clone(), colors);
        }
        if let Some(bg) = &spec.background {
            let color = resolve_color(&doc, bg)?;
            if color.a != 0 {
                let color = doc.coerce_color(color);
                let layer = doc.layers()[0].id;
                doc.rename_layer(layer, "Background")?;
                doc.ensure_editable_cel_buffer(layer, 0)?.fill(color);
            }
        }
        Self::from_document(doc)
    }

    /// Wraps an existing document after checking its invariants.
    pub fn from_document(doc: Document) -> Result<Session, EngineError> {
        doc.validate()?;
        Ok(Session { doc })
    }

    /// Loads a `.spritestudio` project.
    pub fn load(bytes: &[u8]) -> Result<Session, EngineError> {
        Ok(Session {
            doc: load_project_bytes(bytes)?,
        })
    }

    /// Imports a file as a new sprite. Returns the session and warnings about data that could not
    /// be kept. Files over the caps (1024 px per side, 512 frames, 256 layers, 32 MB of pixels)
    /// fail with `limit_exceeded`; unreadable files fail with `decode_failed`.
    pub fn import(bytes: &[u8], spec: &ImportSpec) -> Result<(Session, Vec<String>), EngineError> {
        let name = import_name(&spec.filename);
        let (mut doc, mut warnings) = match &spec.format {
            ImportFormat::Auto => {
                // Projects are the service's own storage format: a serialized document that skips
                // every decoder check, so callers may not submit one. An .aseprite file starts with
                // its little-endian size, so it can start with "{" too; its magic at bytes 4..6
                // tells it apart. Explicit formats need no check: their decoders reject projects.
                let aseprite_magic = bytes.len() >= 6 && u16::from_le_bytes([bytes[4], bytes[5]]) == 0xA5E0;
                if bytes.starts_with(b"SPST\x01") || (bytes.starts_with(b"{") && !aseprite_magic) {
                    return Err(EngineError::invalid(
                        "This file is a sprite project or JSON, which cannot be imported. Supported formats: .aseprite or .ase, PNG, GIF, and PNG sprite sheets (format \"sheet\"); palette files (.gpl, .pal, .hex) replace an existing sprite's palette.",
                    )
                    .with_details(serde_json::json!({ "supported": ["aseprite", "png", "gif", "sheet", "palette_gpl", "palette_pal", "palette_hex"] })));
                }
                let filename = if spec.filename.is_empty() { "Imported" } else { spec.filename.as_str() };
                let (mut doc, warnings) = import_any_document(filename, bytes).map_err(import_error)?;
                if !spec.filename.is_empty() {
                    doc.name = name;
                }
                (doc, warnings)
            }
            ImportFormat::Aseprite => decode_aseprite_with_warnings(&name, bytes).map_err(import_error)?,
            ImportFormat::Png => (import_png_document(&name, bytes).map_err(import_error)?, Vec::new()),
            ImportFormat::Gif => (decode_gif(&name, bytes).map_err(import_error)?, Vec::new()),
            ImportFormat::Sheet {
                frame_width,
                frame_height,
                columns,
                rows,
                padding,
                spacing,
                max_frames,
            } => {
                if *frame_width == 0 || *frame_height == 0 {
                    return Err(EngineError::invalid("frame_width and frame_height must be at least 1"));
                }
                if columns == &Some(0) || rows == &Some(0) || max_frames == &Some(0) {
                    return Err(EngineError::invalid("columns, rows, and max_frames must be at least 1 when given"));
                }
                let opts = SpritesheetImportOptions {
                    tile_width: *frame_width,
                    tile_height: *frame_height,
                    offset_x: *padding,
                    offset_y: *padding,
                    spacing_x: *spacing,
                    spacing_y: *spacing,
                    frame_duration_ms: SHEET_IMPORT_DURATION_MS,
                    skip_empty_tiles: false,
                    columns: *columns,
                    rows: *rows,
                    max_frames: *max_frames,
                };
                (import_spritesheet_grid(&name, bytes, &opts).map_err(import_error)?, Vec::new())
            }
        };
        shorten_long_text(&mut doc, &mut warnings);
        Ok((Self::from_document(doc).map_err(|e| {
            if e.code == ErrorCode::LimitExceeded { e } else { EngineError::new(ErrorCode::DecodeFailed, format!("Imported file is not a valid sprite: {}", e.message)) }
        })?, warnings))
    }

    /// Exports the sprite. Read only: the sprite is unchanged and no record is produced.
    pub fn export(&self, opts: &ExportOptions) -> Result<Vec<ExportFile>, EngineError> {
        crate::export::export(&self.doc, opts)
    }

    /// Starts an export whose files are made one at a time (see `ExportJob`).
    pub fn export_job(&self, opts: &ExportOptions) -> Result<crate::export::ExportJob, EngineError> {
        crate::export::start(&self.doc, opts)
    }

    /// Replaces the palette with the colors of a palette file, as one undo step (like the
    /// `set_palette` operation). In indexed mode pixels keep their palette index.
    pub fn apply_palette_file(
        &mut self,
        bytes: &[u8],
        format: PaletteFileFormat,
    ) -> Result<(ApplyResult, UndoRecord), EngineError> {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| EngineError::invalid("Palette file is not UTF-8 text"))?;
        let format = match format {
            PaletteFileFormat::Gpl => PaletteFormat::Gpl,
            PaletteFileFormat::Pal => PaletteFormat::JascPal,
            PaletteFileFormat::Hex => PaletteFormat::Hex,
        };
        let palette = Palette::import_text(text, format)
            .map_err(|e| EngineError::invalid(format!("Could not read the palette file: {e}")))?;
        let colors = palette
            .colors()
            .iter()
            .map(|c| ColorRef::Hex(c.to_hex(true)))
            .collect();
        self.apply(&[Op::SetPalette { colors: Some(colors), preset: None }], Some("import palette"))
    }

    /// Saves the sprite as a `.spritestudio` project.
    pub fn save(&self) -> Result<Vec<u8>, EngineError> {
        save_project_bytes(&self.doc).map_err(|e| EngineError::internal(e.to_string()))
    }

    /// Saves the sprite like `save`, as consecutive pieces of at most 1 MiB that join to the
    /// same bytes, without ever holding them in one buffer.
    pub fn save_chunks(&self) -> Result<Vec<Vec<u8>>, EngineError> {
        save_project_chunks(&self.doc).map_err(|e| EngineError::internal(e.to_string()))
    }

    /// The document, read only.
    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// Applies a batch of operations atomically. If any operation fails, the sprite is unchanged,
    /// no record is produced, and the error's `op_index` names the failing operation. `label`
    /// names the undo step; it defaults to the operation names.
    pub fn apply(&mut self, ops: &[Op], label: Option<&str>) -> Result<(ApplyResult, UndoRecord), EngineError> {
        if ops.is_empty() {
            return Err(EngineError::invalid("ops must contain at least one operation"));
        }
        let label = label.map(str::to_owned).unwrap_or_else(|| default_label(ops));
        let mut created = Vec::new();
        let drawing = |op: &Op| matches!(op.name(), "pixels" | "pixels_grid" | "line" | "rect" | "ellipse" | "polygon" | "curve" | "ribbon" | "fill" | "gradient" | "text");
        // Covering existing art is only a likely mistake when the batch drew without asking to replace.
        let replaces = |op: &Op| match op {
            Op::Gradient { overwrite, .. } => *overwrite,
            Op::PixelsGrid { mode, .. } => matches!(mode, crate::ops::GridMode::Replace | crate::ops::GridMode::ReplaceCel),
            other => !drawing(other) && other.target().is_some() || matches!(other.name(), "outline" | "flatten" | "merge_down" | "set_palette" | "set_palette_color" | "quantize_palette" | "set_color_mode" | "resize_canvas" | "scale_sprite" | "delete_frame" | "delete_layer"),
        };
        let hints = crate::lint::ReportHints {
            overwrites: !ops.iter().any(replaces),
            strays: !ops.iter().any(|op| matches!(op, Op::Text { .. })),
            drew: ops.iter().any(drawing),
            finished: ops.iter().any(|op| matches!(op, Op::Finish { .. })),
        };
        let (record, mut report, palette_changed) = self.edit(&label, hints, |doc| {
            for (i, op) in ops.iter().enumerate() {
                apply_op(doc, op, &mut created).map_err(|e| e.at_op(i))?;
            }
            Ok(())
        })?;
        report.notes.extend(crate::lint::op_notes(&self.doc, ops));
        let result = ApplyResult {
            applied: ops.len(),
            summary: self.summary(),
            created,
            report,
            palette_changed,
        };
        Ok((result, record))
    }

    /// Pastes another sprite into this one as a new top layer, as one undo step: each source
    /// frame, flattened as it renders, lands on the frame `spec.frame` plus its index, with its
    /// top-left corner at `spec.x`, `spec.y`. Pixels outside the canvas are cut off.
    pub fn paste(&mut self, source: &Document, spec: &PasteSpec) -> Result<(ApplyResult, UndoRecord), EngineError> {
        let name = spec.name.clone().unwrap_or_else(|| source.name.clone());
        crate::refs::check_name("Layer name", &name)?;
        if name.is_empty() {
            return Err(EngineError::invalid("The pasted layer needs a name"));
        }
        let limit: i32 = 4096;
        if spec.x.abs() > limit || spec.y.abs() > limit {
            return Err(EngineError::invalid(format!("paste x and y must be -{limit}..={limit}, got {}, {}", spec.x, spec.y)));
        }
        let mut created = Vec::new();
        let mut left_out = 0usize;
        let (record, mut report, palette_changed) = self.edit("paste layer", crate::lint::ReportHints::default(), |doc| {
            let first = crate::refs::resolve_frame(doc, spec.frame)?;
            let id = doc.add_image_layer(name.clone(), None)?;
            let fits = (doc.frame_count() - first).min(source.frame_count());
            left_out = source.frame_count() - fits;
            for i in 0..fits {
                let image = source.composite_frame(i, false);
                let buf = doc.ensure_editable_cel_buffer(id, first + i)?;
                for y in 0..image.height() as i32 {
                    for x in 0..image.width() as i32 {
                        let px = image.get_pixel(x, y);
                        if px.a != 0 {
                            buf.set_pixel(x + spec.x, y + spec.y, px);
                        }
                    }
                }
                doc.coerce_cel(id, first + i);
            }
            created.push(CreatedRef::Layer { id, name: name.clone(), tileset_id: None });
            Ok(())
        })?;
        if left_out > 0 {
            report.notes.push(format!(
                "{left_out} source frame{} did not fit after frame {} and {} left out; add frames first to paste a whole animation.",
                if left_out == 1 { "" } else { "s" },
                spec.frame,
                if left_out == 1 { "was" } else { "were" },
            ));
        }
        let result = ApplyResult {
            applied: 1,
            summary: self.summary(),
            created,
            report,
            palette_changed,
        };
        Ok((result, record))
    }

    /// Runs `edit` on a copy of the document, applies the palette lock, and keeps the copy only
    /// if `edit` succeeds and the result is a valid document. Returns the undo record, a report
    /// of what changed, and whether the palette changed.
    fn edit(
        &mut self,
        label: &str,
        hints: crate::lint::ReportHints,
        edit: impl FnOnce(&mut Document) -> Result<(), EngineError>,
    ) -> Result<(UndoRecord, crate::lint::EditReport, bool), EngineError> {
        let mut doc = self.doc.clone();
        edit(&mut doc)?;
        let mut snapped = crate::apply::palette::enforce_palette_lock(&self.doc, &mut doc);
        if snapped.pixels == 0 {
            let indexed = crate::apply::palette::enforce_indexed(&self.doc, &mut doc);
            if indexed.pixels > 0 {
                snapped = indexed;
            }
        }
        doc.validate()
            .map_err(|e| EngineError::internal(format!("edit left the sprite invalid: {e}")))?;
        let report = crate::lint::edit_report(&self.doc, &doc, &snapped, hints);
        let palette_changed = self.doc.palette != doc.palette;
        let record = UndoRecord::capture(label, &self.doc, &doc);
        self.doc = doc;
        Ok((record, report, palette_changed))
    }

    /// Runs `edit` on a copy of the document and keeps the copy only if `edit` succeeds and the
    /// result is a valid document. Returns the record that undoes the edit. Copying the document
    /// copies no pixels; cels are shared until edited.
    pub fn apply_with(
        &mut self,
        label: &str,
        edit: impl FnOnce(&mut Document) -> Result<(), EngineError>,
    ) -> Result<UndoRecord, EngineError> {
        Ok(self.edit(label, crate::lint::ReportHints::default(), edit)?.0)
    }

    /// Restores the sprite to the state before `record`'s edit and returns the inverse record,
    /// which reapplies the edit (redo). A record that does not match the current sprite fails with
    /// `invalid_input` and changes nothing.
    pub fn revert(&mut self, record: &UndoRecord) -> Result<UndoRecord, EngineError> {
        let restored = record.restore(&self.doc)?;
        let inverse = UndoRecord::capture(&record.label, &self.doc, &restored);
        self.doc = restored;
        Ok(inverse)
    }

    /// Renders a PNG preview. Read only: the sprite is unchanged and no record is produced.
    pub fn render(&self, opts: &PreviewOptions) -> Result<RenderedImage, EngineError> {
        crate::render::render(&self.doc, opts)
    }

    /// Reads the sprite's structure, palette, or a pixel region. Read only.
    pub fn read(&self, req: &ReadRequest) -> Result<ReadResult, EngineError> {
        crate::read::read(self, req)
    }

    /// Overview of the sprite: size, frames, layers, tags, palette, and memory use.
    pub fn summary(&self) -> SpriteSummary {
        let doc = &self.doc;
        SpriteSummary {
            width: doc.width(),
            height: doc.height(),
            color_mode: match doc.color_mode {
                ColorMode::Rgba => ColorModeSpec::Rgba,
                ColorMode::Indexed { .. } => ColorModeSpec::Indexed,
                ColorMode::Grayscale => ColorModeSpec::Grayscale,
            },
            frames: doc.frame_count(),
            layers: doc
                .layers()
                .iter()
                .map(|l| LayerSummary {
                    id: l.id,
                    name: l.name.clone(),
                    kind: match l.kind {
                        LayerKind::Image => LayerKindName::Image,
                        LayerKind::Group => LayerKindName::Group,
                        LayerKind::Tilemap { .. } => LayerKindName::Tilemap,
                        LayerKind::Reference => LayerKindName::Reference,
                    },
                    visible: l.visible,
                    locked: l.locked,
                    opacity: l.opacity,
                    blend_mode: l.blend_mode.into(),
                    parent: l.parent_id,
                })
                .collect(),
            tags: doc
                .tags()
                .iter()
                .map(|t| TagSummary {
                    name: t.name.clone(),
                    from: t.from,
                    to: t.to,
                    direction: t.direction.into(),
                })
                .collect(),
            palette_size: doc.palette.len(),
            palette: doc.palette.colors().iter().map(|c| c.to_hex(c.a != 255).to_lowercase()).collect(),
            palette_lock: doc.palette_lock,
            transparent_index: crate::read::transparent_index(doc),
            cel_bytes: doc.cel_pixel_bytes(),
            selection: doc.selection().and_then(|m| {
                let (x, y, width, height) = m.bounds()?;
                Some(SelectionSummary {
                    x,
                    y,
                    width,
                    height,
                    pixels: m.selected_count(),
                })
            }),
        }
    }
}

/// Whether the sprite has no palette to keep to: an rgba sprite whose palette holds no visible
/// color. `.aseprite` files always carry a palette, so this survives saving and loading.
pub(crate) fn palette_unset(doc: &Document) -> bool {
    doc.color_mode == ColorMode::Rgba && doc.palette.colors().iter().all(|c| c.a == 0)
}

pub(crate) fn build_palette(spec: &PaletteSpec) -> Result<Palette, EngineError> {
    match spec {
        PaletteSpec::Preset(name) => Palette::preset(name).ok_or_else(|| {
            EngineError::invalid(format!(
                "Unknown palette preset '{name}'. Presets: {}",
                Palette::preset_names().join(", ")
            ))
        }),
        PaletteSpec::Colors(list) => {
            if list.is_empty() || list.len() > 256 {
                return Err(EngineError::invalid(format!(
                    "A palette needs 1 to 256 colors, got {}",
                    list.len()
                )));
            }
            let colors = list.iter().map(|c| parse_hex_color(c)).collect::<Result<Vec<_>, _>>()?;
            Ok(Palette::from_colors("Custom", colors))
        }
    }
}

fn default_label(ops: &[Op]) -> String {
    match ops.len() {
        1 => ops[0].name().to_owned(),
        n => format!("{} + {} more", ops[0].name(), n - 1),
    }
}
