//! The engine session: one document, edited by atomic batches of operations.

use crate::{
    apply::apply_op,
    error::EngineError,
    ops::{BlendModeSpec, DirectionSpec, Op},
    read::{ReadRequest, ReadResult},
    refs::{parse_hex_color, resolve_color, ColorRef},
    render::{PreviewOptions, RenderedImage},
};
pub use crate::record::UndoRecord;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sprite_core::{
    codecs::project::{load_project_bytes, save_project_bytes},
    color::Rgba,
    document::{ColorMode, Document, LayerId, LayerKind},
    error::validate_dimensions,
    palette::Palette,
};

/// Pixel format of a sprite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ColorModeSpec {
    /// Full color with alpha (the default).
    #[default]
    Rgba,
    /// Palette indexes. Index 0 is the transparent color.
    Indexed,
    /// Shades of gray with alpha.
    Grayscale,
}

/// A palette: a preset name (`"endesga-32"`, `"pico-8"`, `"sweetie-16"`, `"db16"`, `"db32"`,
/// `"gameboy"`, `"grayscale-16"`) or a list of 1 to 256 hex colors.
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
    pub width: u32,
    /// Height in pixels, 1..=1024.
    pub height: u32,
    /// `"rgba"` (default), `"indexed"`, or `"grayscale"`.
    #[serde(default)]
    pub color_mode: ColorModeSpec,
    /// Palette preset or color list. Defaults to `"endesga-32"` (`"grayscale-16"` in grayscale).
    /// In indexed mode a transparent entry is added at index 0 when the first color is opaque.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<PaletteSpec>,
    /// Fill the first frame of the bottom layer (renamed `"Background"`) with this color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<ColorRef>,
    /// Sprite name. Defaults to `"Sprite"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Kind of a layer, as reported in summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayerKindName {
    Image,
    Group,
    Tilemap,
    Reference,
}

/// One layer in a sprite summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LayerSummary {
    pub id: LayerId,
    pub name: String,
    pub kind: LayerKindName,
    pub visible: bool,
    pub opacity: u8,
    pub blend_mode: BlendModeSpec,
    /// Id of the group this layer is in, if any.
    pub parent: Option<LayerId>,
}

/// One tag in a sprite summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TagSummary {
    pub name: String,
    pub from: usize,
    pub to: usize,
    pub direction: DirectionSpec,
}

/// Overview of a sprite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SpriteSummary {
    pub width: u32,
    pub height: u32,
    pub color_mode: ColorModeSpec,
    /// Number of frames.
    pub frames: usize,
    /// Layers from bottom to top. Group children follow the order of this list.
    pub layers: Vec<LayerSummary>,
    pub tags: Vec<TagSummary>,
    pub palette_size: usize,
    /// In indexed mode, the palette index that means transparent. When a sprite is created with
    /// an opaque first color, a transparent entry is put at index 0 and the given colors start at
    /// index 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transparent_index: Option<u8>,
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
        id: LayerId,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tileset_id: Option<u32>,
    },
    /// A new frame at this index (as of the end of the operation that made it).
    Frame { index: usize },
    /// A new tag.
    Tag { id: u32, name: String },
    /// A new slice.
    Slice { id: u32, name: String },
    /// Palette entries appended at indexes `first..first + count`.
    PaletteEntries { first: usize, count: usize },
}

/// Result of a successful batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ApplyResult {
    /// Number of operations applied (the whole batch).
    pub applied: usize,
    pub summary: SpriteSummary,
    pub created: Vec<CreatedRef>,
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
        let mut doc = Document::new(name, spec.width, spec.height, mode)?;
        if let Some(palette) = &spec.palette {
            doc.palette = build_palette(palette)?;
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

    /// Saves the sprite as a `.spritestudio` project.
    pub fn save(&self) -> Result<Vec<u8>, EngineError> {
        save_project_bytes(&self.doc).map_err(|e| EngineError::internal(e.to_string()))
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
        let record = self.apply_with(&label, |doc| {
            for (i, op) in ops.iter().enumerate() {
                apply_op(doc, op, &mut created).map_err(|e| e.at_op(i))?;
            }
            Ok(())
        })?;
        let result = ApplyResult {
            applied: ops.len(),
            summary: self.summary(),
            created,
        };
        Ok((result, record))
    }

    /// Runs `edit` on a copy of the document and keeps the copy only if `edit` succeeds and the
    /// result is a valid document. Returns the record that undoes the edit. Copying the document
    /// copies no pixels; cels are shared until edited.
    pub fn apply_with(
        &mut self,
        label: &str,
        edit: impl FnOnce(&mut Document) -> Result<(), EngineError>,
    ) -> Result<UndoRecord, EngineError> {
        let mut doc = self.doc.clone();
        edit(&mut doc)?;
        doc.validate()
            .map_err(|e| EngineError::internal(format!("edit left the sprite invalid: {e}")))?;
        let record = UndoRecord::capture(label, &self.doc, &doc);
        self.doc = doc;
        Ok(record)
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
