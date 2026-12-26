//! Exports: `.aseprite`, PNG frames, animated GIF, SVG, and sprite sheets (PNG plus JSON) laid out
//! exactly like `aseprite -b --sheet --data`. Exports never change the sprite.

use crate::{
    error::{EngineError, ErrorCode},
    refs::{find_tag, resolve_frames, resolve_layer, FrameSel, LayerRef},
};
use schemars::JsonSchema;
use serde::{de::Error as _, Deserialize, Serialize, Deserializer};
use serde_json::Value;
use sprite_core::{
    codecs::{
        aseprite::encode_aseprite,
        gif_codec::encode_gif_frames,
        png_atlas::{encode_png_canvas, export_spritesheet, AtlasJsonFormat, AtlasLayout, SpritesheetExportOptions},
        sheet::export_view,
        svg_codec::{svg_len, SvgPieces},
    },
    document::{Document, LayerId},
    error::{validate_buffer_dimensions, SpriteError, LIMIT_EXPORT_BYTES, MAX_EXPORT_BYTES},
};

/// Largest export scale factor.
pub const MAX_EXPORT_SCALE: u8 = 16;

/// File format of an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// The whole sprite as an `.aseprite` file, readable by Aseprite and by `import`.
    Aseprite,
    /// One PNG per selected frame.
    Png,
    /// One animated GIF of the selected frames (a tag plays in its direction).
    Gif,
    /// A sprite sheet PNG and its JSON data, identical to Aseprite's `--sheet --data` output.
    Sheet,
    /// One SVG per selected frame, one rectangle per run of same-colored pixels.
    Svg,
}

/// How a sprite sheet arranges frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SheetLayout {
    /// All frames in one row (Aseprite `--sheet-type horizontal`). The default.
    #[default]
    Horizontal,
    /// All frames in one column (`--sheet-type vertical`).
    Vertical,
    /// Rows of at most `columns` frames (`--sheet-type rows --sheet-columns N`). Each row is as
    /// tall as its tallest frame. With `split_layers` or `split_tags`, each layer or tag starts a
    /// new row.
    Rows {
        /// Frames per row, at least 1.
        columns: u32,
    },
    /// Columns of at most `rows` frames (`--sheet-type columns --sheet-rows N`). With
    /// `split_layers` or `split_tags`, each layer or tag starts a new column.
    Columns {
        /// Frames per column, at least 1.
        rows: u32,
    },
    /// Frames packed tightly (`--sheet-type packed`). Valid but not placed like Aseprite does.
    Packed,
}

/// Shape of the JSON `frames` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SheetJson {
    /// An object keyed by frame name (Aseprite `json-hash`). The default.
    #[default]
    Hash,
    /// A list of frames with a `filename` field (Aseprite `json-array`).
    Array,
    /// No JSON file, only the image.
    None,
}

/// The JSON forms `sheet.json` takes: a shape by name, or whether to write the file at all.
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)] // Only describes the schema; `sheet_json` reads the value.
enum SheetJsonForm {
    /// The shape of the JSON file.
    Shape(SheetJson),
    /// `true` for the default shape, or `false` for no JSON file.
    Write(bool),
}

/// Reads `sheet.json`: `false` writes no JSON file and `true` is the default shape.
fn sheet_json<'de, D: Deserializer<'de>>(de: D) -> Result<SheetJson, D::Error> {
    match Value::deserialize(de)? {
        Value::Bool(true) => Ok(SheetJson::Hash),
        Value::Bool(false) => Ok(SheetJson::None),
        other => SheetJson::deserialize(&other).map_err(|_| D::Error::custom("expected \"hash\", \"array\", \"none\", true, or false")),
    }
}

/// Reads a switch given as `true` or `false`, or as 1 or 0.
fn switch<'de, D: Deserializer<'de>>(de: D) -> Result<bool, D::Error> {
    let value = Value::deserialize(de)?;
    match (value.as_bool(), value.as_u64()) {
        (Some(on), _) => Ok(on),
        (_, Some(0)) => Ok(false),
        (_, Some(1)) => Ok(true),
        _ => Err(D::Error::custom(format!("expected true or false, got {value}"))),
    }
}

/// Sprite sheet settings, matching the Aseprite CLI flags in each description.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SheetOptions {
    /// Frame arrangement: `"horizontal"` (default), `"vertical"`, `{ "rows": { "columns": n } }`,
    /// `{ "columns": { "rows": n } }`, or `"packed"`.
    #[serde(default)]
    pub layout: SheetLayout,
    /// Transparent pixels around the whole sheet (`--border-padding`). Default 0.
    #[serde(default)]
    pub border_padding: u32,
    /// Transparent pixels between frames (`--shape-padding`). Default 0.
    #[serde(default)]
    pub shape_padding: u32,
    /// Transparent pixels inside each frame, around the image; counted in the JSON frame
    /// rectangle (`--inner-padding`). Default 0.
    #[serde(default)]
    pub inner_padding: u32,
    /// Crop each frame to its visible pixels; the JSON `spriteSourceSize` gives the crop. An empty
    /// frame becomes 1x1 (`--trim`). Default false.
    #[serde(default, deserialize_with = "switch")]
    pub trim: bool,
    /// Repeat each frame's edge pixels one pixel outward, to stop texture bleeding
    /// (`--extrude`). Default false.
    #[serde(default, deserialize_with = "switch")]
    pub extrude: bool,
    /// `"hash"` (default) or `"array"`. `"none"` or `false` writes only the image.
    #[serde(default, deserialize_with = "sheet_json")]
    #[schemars(with = "SheetJsonForm")]
    pub json: SheetJson,
    /// One set of frames per visible layer, bottom layer first (`--split-layers`). Default false.
    #[serde(default, deserialize_with = "switch")]
    pub split_layers: bool,
    /// One set of frames per tag, so frames in two tags appear twice and untagged frames are left
    /// out (`--split-tags`). Ignored when `frames` selects a tag. Default false.
    #[serde(default, deserialize_with = "switch")]
    pub split_tags: bool,
    /// Frame names in the JSON (`--filename-format`). Placeholders: `{title}` (sprite name),
    /// `{frame}` (counts from 0 in each tag or selection; `{frame1}` counts from 1, `{frame001}`
    /// pads to 3 digits), `{tag}`, `{tagframe}`, `{layer}`, `{group}`, `{outertag}`,
    /// `{duration}`, `{extension}` (`aseprite`), `{name}` (`{title}.aseprite`). Defaults to
    /// Aseprite's format: `"{title} {frame}.{extension}"` with ` ({layer})` and ` #{tag}`
    /// inserted when splitting by layer or tag, and no frame number when a set has one frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename_format: Option<String>,
}

fn default_frames() -> FrameSel {
    FrameSel::All("all".into())
}

fn default_scale() -> u8 {
    1
}

/// What to export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportOptions {
    /// `"aseprite"`, `"png"`, `"gif"`, `"sheet"`, or `"svg"`.
    pub format: ExportFormat,
    /// Frames to export: an index, a list, `{ "from", "to" }`, `{ "tag": "walk" }`, or `"all"`
    /// (the default). Must be `"all"` for `aseprite`. In a sheet, a tag names its frames with
    /// the tag, like Aseprite's `--tag`.
    #[serde(default = "default_frames")]
    pub frames: FrameSel,
    /// Render only these layers (ids or exact names), even hidden ones, plus the visible children
    /// of listed groups. Defaults to the visible layers. Not allowed for `aseprite`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<Vec<LayerRef>>,
    /// Nearest-neighbor scale, 1..=16 (default 1). Output images may be at most 2048 px per
    /// side. For `svg` only the width and height attributes change. Must be 1 for `aseprite`.
    #[serde(default = "default_scale")]
    #[schemars(range(min = 1, max = 16))]
    pub scale: u8,
    /// Sprite sheet settings. Only for `sheet`; defaults apply when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<SheetOptions>,
    /// Base name of the output files (no extension). Defaults to the sprite name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
}

/// One exported file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExportFile {
    /// File name, such as `"hero.png"` or `"hero3.png"` (frame 3 of several).
    pub name: String,
    /// Media type: `image/png`, `application/json`, `image/gif`, `image/svg+xml`, or
    /// `application/x-aseprite`.
    pub mime: String,
    /// File contents.
    pub bytes: Vec<u8>,
}

fn file(name: String, mime: &str, mut bytes: Vec<u8>) -> ExportFile {
    bytes.shrink_to_fit();
    ExportFile {
        name,
        mime: mime.into(),
        bytes,
    }
}

/// A safe base file name: path separators and control characters removed, `"sprite"` if empty.
fn base_name(requested: Option<&str>, doc: &Document) -> String {
    let raw = requested.unwrap_or(&doc.name);
    let raw = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim().trim_matches('.');
    if cleaned.is_empty() {
        "sprite".into()
    } else {
        cleaned.chars().take(120).collect()
    }
}

/// Fails when a frame scaled by `scale` is wider or taller than the export buffer cap.
fn check_scaled(doc: &Document, scale: u32) -> Result<(), EngineError> {
    validate_buffer_dimensions(doc.width() * scale, doc.height() * scale).map_err(|e| {
        let mut err = EngineError::from(e);
        err.message = format!(
            "{}. A {}x{} frame at scale {scale} is {}x{} px; use a smaller scale",
            err.message.trim_end_matches('.'),
            doc.width(),
            doc.height(),
            doc.width() * scale,
            doc.height() * scale
        );
        err
    })
}

/// The `limit_exceeded` error for an export whose files would pass `MAX_EXPORT_BYTES`.
fn over_budget(requested: u64) -> EngineError {
    EngineError::new(
        ErrorCode::LimitExceeded,
        format!(
            "The export would be over {} MB; export fewer frames, one tag, a smaller scale, or a sprite sheet",
            MAX_EXPORT_BYTES / (1024 * 1024)
        ),
    )
    .with_details(serde_json::json!({ "what": LIMIT_EXPORT_BYTES, "limit": MAX_EXPORT_BYTES, "requested": requested }))
}

/// Fails when `total` output bytes are over the export budget.
fn check_budget(total: u64) -> Result<(), EngineError> {
    if total > MAX_EXPORT_BYTES {
        return Err(over_budget(total));
    }
    Ok(())
}

fn is_all(sel: &FrameSel) -> bool {
    matches!(sel, FrameSel::All(w) if w == "all")
}

/// An export in progress, producing its files one at a time with [`ExportJob::next_file`], so a
/// caller can store each file and drop it before the next is made. PNG and SVG exports encode one
/// frame per call; the other formats make their files up front. The job holds its own view of
/// the sprite, so later edits do not change what it exports.
pub struct ExportJob {
    pending: std::vec::IntoIter<ExportFile>,
    frames: Option<FrameFiles>,
}

/// The rest of a PNG or SVG export: one file per frame.
struct FrameFiles {
    view: Document,
    frames: std::vec::IntoIter<usize>,
    format: ExportFormat,
    scale: u32,
    base: String,
    single: bool,
    total: u64,
}

impl ExportJob {
    fn ready(files: Vec<ExportFile>) -> Self {
        Self { pending: files.into_iter(), frames: None }
    }

    /// The next file, or `None` when the export is complete. Fails with `limit_exceeded` once the
    /// files made so far pass `MAX_EXPORT_BYTES`; the job then makes no more files.
    pub fn next_file(&mut self) -> Result<Option<ExportFile>, EngineError> {
        Ok(self.next_streamed()?.map(|f| {
            let bytes = match f.body {
                FileBody::Bytes(bytes) => bytes,
                FileBody::Svg(mut pieces) => {
                    let mut text = String::with_capacity(f.size as usize);
                    while let Some(piece) = pieces.next_piece(SVG_PIECE_BYTES) {
                        text.push_str(&piece);
                    }
                    text.into_bytes()
                }
            };
            file(f.name, &f.mime, bytes)
        }))
    }

    /// Like `next_file`, but an SVG comes back as pieces to read one at a time, with its exact
    /// size known up front, so a large SVG is never held whole.
    pub fn next_streamed(&mut self) -> Result<Option<StreamedFile>, EngineError> {
        if let Some(f) = self.pending.next() {
            return Ok(Some(StreamedFile { size: f.bytes.len() as u64, name: f.name, mime: f.mime, body: FileBody::Bytes(f.bytes) }));
        }
        let Some(job) = self.frames.as_mut() else { return Ok(None) };
        let Some(f) = job.frames.next() else {
            self.frames = None;
            return Ok(None);
        };
        let canvas = job.view.composite_frame(f, false);
        let (ext, mime) = match job.format {
            ExportFormat::Png => ("png", "image/png"),
            _ => ("svg", "image/svg+xml"),
        };
        let encoded = match job.format {
            ExportFormat::Png => encode_png_canvas(&canvas, job.scale).map(|bytes| {
                let mut bytes = bytes;
                bytes.shrink_to_fit();
                (bytes.len() as u64, FileBody::Bytes(bytes))
            }).map_err(EngineError::from),
            // Measured first, so an SVG over the budget is refused before any of it is made.
            _ => {
                let size = svg_len(&canvas, job.scale) as u64;
                Ok((size, FileBody::Svg(SvgPieces::new(canvas, job.scale))))
            }
        };
        let (size, body) = match encoded {
            Ok(done) => done,
            Err(e) => {
                self.frames = None;
                return Err(e);
            }
        };
        job.total += size;
        if let Err(e) = check_budget(job.total) {
            self.frames = None;
            return Err(e);
        }
        let name = if job.single { format!("{}.{ext}", job.base) } else { format!("{}{f}.{ext}", job.base) };
        Ok(Some(StreamedFile { name, mime: mime.into(), size, body }))
    }
}

/// Target size of each SVG piece from `StreamedFile`.
pub const SVG_PIECE_BYTES: usize = 1024 * 1024;

/// A file from `ExportJob::next_streamed`.
pub struct StreamedFile {
    pub name: String,
    pub mime: String,
    /// Size in bytes of the whole file.
    pub size: u64,
    pub body: FileBody,
}

/// The contents of a `StreamedFile`.
pub enum FileBody {
    /// The whole file.
    Bytes(Vec<u8>),
    /// An SVG to read with `SvgPieces::next_piece`; the pieces add up to `size` bytes.
    Svg(SvgPieces),
}

/// Runs an export and returns every file at once. Read only: the sprite is unchanged.
pub fn export(doc: &Document, opts: &ExportOptions) -> Result<Vec<ExportFile>, EngineError> {
    let mut job = start(doc, opts)?;
    let mut files = Vec::new();
    while let Some(file) = job.next_file()? {
        files.push(file);
    }
    Ok(files)
}

/// Starts an export: checks the options and returns a job that makes the files. Read only: the
/// sprite is unchanged.
pub fn start(doc: &Document, opts: &ExportOptions) -> Result<ExportJob, EngineError> {
    if !(1..=MAX_EXPORT_SCALE).contains(&opts.scale) {
        return Err(EngineError::invalid(format!(
            "scale must be 1..={MAX_EXPORT_SCALE}, got {}",
            opts.scale
        )));
    }
    if opts.sheet.is_some() && opts.format != ExportFormat::Sheet {
        return Err(EngineError::invalid("`sheet` settings are only used with format \"sheet\""));
    }
    let scale = u32::from(opts.scale);
    let frames = resolve_frames(doc, &opts.frames)?;
    let layers: Option<Vec<LayerId>> = opts
        .layers
        .as_ref()
        .map(|list| list.iter().map(|r| resolve_layer(doc, r)).collect::<Result<_, _>>())
        .transpose()?;
    if layers.as_ref().is_some_and(|l| l.is_empty()) {
        return Err(EngineError::invalid("`layers` must list at least one layer"));
    }
    let base = base_name(opts.filename.as_deref(), doc);

    match opts.format {
        ExportFormat::Aseprite => {
            if !is_all(&opts.frames) || layers.is_some() || scale != 1 {
                return Err(EngineError::invalid(
                    "An aseprite export always writes the whole sprite: leave frames, layers, and scale at their defaults",
                ));
            }
            let bytes = encode_aseprite(doc)?;
            Ok(ExportJob::ready(vec![file(format!("{base}.aseprite"), "application/x-aseprite", bytes)]))
        }
        ExportFormat::Png | ExportFormat::Svg => {
            if opts.format == ExportFormat::Png {
                check_scaled(doc, scale)?;
            }
            let view = export_view(doc, layers.as_deref())?;
            Ok(ExportJob {
                pending: Vec::new().into_iter(),
                frames: Some(FrameFiles {
                    view,
                    single: frames.len() == 1,
                    frames: frames.into_iter(),
                    format: opts.format,
                    scale,
                    base,
                    total: 0,
                }),
            })
        }
        ExportFormat::Gif => {
            check_scaled(doc, scale)?;
            let view = export_view(doc, layers.as_deref())?;
            let sequence = match &opts.frames {
                FrameSel::Tag { tag } => {
                    let id = find_tag(doc, tag)?.id;
                    view.playback_sequence(Some(id))?
                }
                _ => frames,
            };
            // Indexed pixels before compression: a GIF of noisy frames is about this large.
            let estimate = sequence.len() as u64 * u64::from(doc.width() * scale) * u64::from(doc.height() * scale);
            check_budget(estimate)?;
            let bytes = encode_gif_frames(&view, &sequence, scale, true, MAX_EXPORT_BYTES).map_err(|e| match e {
                SpriteError::LimitExceeded { what, requested, .. } if what == LIMIT_EXPORT_BYTES => over_budget(requested),
                other => EngineError::from(other),
            })?;
            Ok(ExportJob::ready(vec![file(format!("{base}.gif"), "image/gif", bytes)]))
        }
        ExportFormat::Sheet => {
            let sheet = opts.sheet.clone().unwrap_or_default();
            let layout = match sheet.layout {
                SheetLayout::Horizontal => AtlasLayout::HorizontalStrip,
                SheetLayout::Vertical => AtlasLayout::VerticalStrip,
                SheetLayout::Rows { columns } => {
                    if columns == 0 {
                        return Err(EngineError::invalid("rows layout needs columns >= 1"));
                    }
                    AtlasLayout::Rows { columns }
                }
                SheetLayout::Columns { rows } => {
                    if rows == 0 {
                        return Err(EngineError::invalid("columns layout needs rows >= 1"));
                    }
                    AtlasLayout::Columns { rows }
                }
                SheetLayout::Packed => AtlasLayout::Packed,
            };
            let (tag_id, frame_list) = match &opts.frames {
                FrameSel::Tag { tag } => (Some(find_tag(doc, tag)?.id), None),
                sel if is_all(sel) => (None, None),
                _ => (None, Some(frames)),
            };
            let image_name = format!("{base}.png");
            let core = SpritesheetExportOptions {
                layout,
                json_format: match sheet.json {
                    SheetJson::Hash | SheetJson::None => AtlasJsonFormat::Hash,
                    SheetJson::Array => AtlasJsonFormat::Array,
                },
                trim: sheet.trim,
                border_padding: sheet.border_padding,
                shape_padding: sheet.shape_padding,
                inner_padding: sheet.inner_padding,
                extrude: sheet.extrude,
                scale,
                frames: frame_list,
                tag_id,
                layers,
                split_layers: sheet.split_layers,
                split_tags: sheet.split_tags,
                filename_format: sheet.filename_format,
                image_name: image_name.clone(),
            };
            let artifact = export_spritesheet(doc, &core).map_err(|e| match e {
                SpriteError::InvalidArgument { message } => EngineError::new(ErrorCode::InvalidInput, message),
                other => {
                    let mut err = EngineError::from(other);
                    if err.code == ErrorCode::LimitExceeded {
                        err.message = format!(
                            "{}. The sheet is too wide or tall as one row or column; wrap it with sheet.layout {{\"rows\": {{\"columns\": n}}}} or \"packed\", or use a smaller scale or fewer frames",
                            err.message.trim_end_matches('.')
                        );
                    }
                    err
                }
            })?;
            check_budget(artifact.png_bytes.len() as u64 + artifact.metadata_json.len() as u64)?;
            let mut files = vec![file(image_name, "image/png", artifact.png_bytes)];
            if sheet.json != SheetJson::None {
                files.push(file(format!("{base}.json"), "application/json", artifact.metadata_json.into_bytes()));
            }
            Ok(ExportJob::ready(files))
        }
    }
}
