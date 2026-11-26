//! Sprite sheet export that matches `aseprite -b --sheet --data` for the strip, rows, and columns
//! layouts: the same frame placement, pixels, and JSON (`json-hash` or `json-array`, with
//! `--list-tags --list-layers --list-slices`). The `packed` layout is a simple shelf packer.
//!
//! Behavior verified against Aseprite 1.3.18:
//! - Rows and columns are filled in order with the size of each frame's cell (frame plus inner
//!   padding plus extrusion); a row is as tall as its tallest cell. With `split_layers` or
//!   `split_tags`, each new layer or tag starts a new row (rows layout) or column (columns
//!   layout). The horizontal and vertical strips never split.
//! - Trimming crops each frame to its visible pixels; an empty frame becomes 1x1 at (0, 0).
//! - `frame` in the JSON includes inner padding; `spriteSourceSize` is the trimmed rectangle.
//! - Extrusion repeats the frame's edge pixels one pixel outward, around the image itself.
//! - Hidden layers are not rendered or listed; reference layers are listed but not rendered.
//! - `frameTags` always lists every tag with its sprite frame numbers, sorted like Aseprite
//!   (by first frame, longer tags first). `{frame}` in names counts from 0 within each output
//!   group (the tag, or the selected frames).

use crate::{
    blend::BlendMode,
    canvas::CanvasBuffer,
    color::Rgba,
    document::{CelData, ColorMode, Document, FrameTag, LayerId, LayerKind, PlaybackDirection},
    error::{validate_buffer_dimensions, SpriteError, LIMIT_EXPORT_PIXELS, LIMIT_SHEET_FRAMES, MAX_BUFFER_DIM},
    userdata::{PropertyMap, PropertyValue, UserData},
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fmt::Write};

/// Most frames one sheet may hold (after splitting by layer and tag).
pub const MAX_SHEET_FRAMES: usize = 8192;
/// Most source pixels a sheet export may composite (frames times sprite area, counted once per
/// rendering pass). This is the work of compositing 512 frames of a 1024x1024 sprite.
pub const MAX_EXPORT_PIXELS: u64 = 512 * 1024 * 1024;
/// Longest `filename_format`, in bytes.
pub const MAX_FILENAME_FORMAT_BYTES: usize = 256;
/// Longest expanded frame name, in bytes.
pub const MAX_FRAME_NAME_BYTES: usize = 1024;

/// How frames are arranged on the sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AtlasLayout {
    /// One row (`--sheet-type horizontal`).
    HorizontalStrip,
    /// One column (`--sheet-type vertical`).
    VerticalStrip,
    /// Rows of at most `columns` frames (`--sheet-type rows --sheet-columns N`).
    Rows { columns: u32 },
    /// Columns of at most `rows` frames (`--sheet-type columns --sheet-rows N`).
    Columns { rows: u32 },
    /// Shelf packing (valid, not identical to Aseprite's packer).
    Packed,
}

/// Shape of the JSON `frames` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AtlasJsonFormat {
    /// `json-hash`: an object keyed by frame name.
    #[default]
    Hash,
    /// `json-array`: a list with a `filename` field.
    Array,
}

/// Sprite sheet options, named after the Aseprite CLI flags they match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpritesheetExportOptions {
    pub layout: AtlasLayout,
    pub json_format: AtlasJsonFormat,
    /// `--trim`.
    pub trim: bool,
    /// `--border-padding`.
    pub border_padding: u32,
    /// `--shape-padding`.
    pub shape_padding: u32,
    /// `--inner-padding`.
    pub inner_padding: u32,
    /// `--extrude`.
    pub extrude: bool,
    /// `--scale` (integer, applied to the sprite before export like Aseprite does).
    pub scale: u32,
    /// Frames to export (`--frame-range`), any order; `None` exports every frame.
    pub frames: Option<Vec<usize>>,
    /// Export one tag's frames (`--tag`), named with the tag.
    pub tag_id: Option<u32>,
    /// Layers to render (`--layer` for each); `None` renders the visible layers.
    pub layers: Option<Vec<LayerId>>,
    /// `--split-layers`.
    pub split_layers: bool,
    /// `--split-tags`.
    pub split_tags: bool,
    /// `--filename-format`; `None` uses Aseprite's default for the export.
    pub filename_format: Option<String>,
    /// File name written to `meta.image`.
    pub image_name: String,
}

impl Default for SpritesheetExportOptions {
    fn default() -> Self {
        Self {
            layout: AtlasLayout::HorizontalStrip,
            json_format: AtlasJsonFormat::Hash,
            trim: false,
            border_padding: 0,
            shape_padding: 0,
            inner_padding: 0,
            extrude: false,
            scale: 1,
            frames: None,
            tag_id: None,
            layers: None,
            split_layers: false,
            split_tags: false,
            filename_format: None,
            image_name: "sheet.png".into(),
        }
    }
}

/// An exported sheet: the PNG, its JSON data file, and the sheet size.
#[derive(Debug, Clone)]
pub struct SpritesheetArtifact {
    pub png_bytes: Vec<u8>,
    pub metadata_json: String,
    pub width: u32,
    pub height: u32,
}

fn invalid(message: impl Into<String>) -> SpriteError {
    SpriteError::InvalidArgument { message: message.into() }
}

/// Tags in the order Aseprite keeps them: by first frame, and for equal first frames the longer
/// tag first; ties keep document order.
pub fn aseprite_tag_order(doc: &Document) -> Vec<&FrameTag> {
    let mut tags: Vec<&FrameTag> = doc.tags().iter().collect();
    tags.sort_by(|a, b| a.from.cmp(&b.from).then(b.to.cmp(&a.to)));
    tags
}

/// Which layers an export shows, by position in `doc.layers()`. With no selection these are the
/// effectively visible layers. With a selection they are the selected layers (even if hidden),
/// their ancestors, and the visible descendants of selected groups.
pub fn shown_layers(doc: &Document, selected: Option<&[LayerId]>) -> Result<Vec<bool>, SpriteError> {
    let layers = doc.layers();
    let Some(selected) = selected else {
        return Ok(layers.iter().map(|l| doc.is_layer_effectively_visible(l.id)).collect());
    };
    for id in selected {
        if doc.layer(*id).is_none() {
            return Err(SpriteError::LayerNotFound { layer_id: *id });
        }
    }
    let parent_of = |id: LayerId| doc.layer(id).and_then(|l| l.parent_id);
    let mut shown: Vec<bool> = layers.iter().map(|l| selected.contains(&l.id)).collect();
    for (i, layer) in layers.iter().enumerate() {
        if shown[i] {
            continue;
        }
        // A descendant of a selected group, visible all the way up to that group.
        let mut visible = layer.visible;
        let mut cur = layer.parent_id;
        for _ in 0..layers.len() {
            let Some(pid) = cur else { break };
            if selected.contains(&pid) {
                shown[i] = visible;
                break;
            }
            visible &= doc.layer(pid).is_some_and(|p| p.visible);
            cur = parent_of(pid);
        }
    }
    // Ancestors of every shown layer are shown.
    let index: HashMap<LayerId, usize> = layers.iter().enumerate().map(|(i, l)| (l.id, i)).collect();
    for i in 0..layers.len() {
        if !shown[i] {
            continue;
        }
        let mut cur = layers[i].parent_id;
        for _ in 0..layers.len() {
            let Some(pid) = cur else { break };
            if let Some(&pi) = index.get(&pid) {
                shown[pi] = true;
            }
            cur = parent_of(pid);
        }
    }
    Ok(shown)
}

/// Layers listed in `meta.layers`: the shown layers, except that with a selection only the
/// selected layers and their ancestors are listed (children of a selected group are rendered
/// but not listed, as in Aseprite).
fn listed_layers(doc: &Document, selected: Option<&[LayerId]>, shown: &[bool]) -> Vec<bool> {
    let Some(selected) = selected else {
        return shown.to_vec();
    };
    let layers = doc.layers();
    let mut listed: Vec<bool> = layers.iter().map(|l| selected.contains(&l.id)).collect();
    for i in 0..layers.len() {
        if !selected.contains(&layers[i].id) {
            continue;
        }
        let mut cur = layers[i].parent_id;
        for _ in 0..layers.len() {
            let Some(pid) = cur else { break };
            if let Some(pi) = layers.iter().position(|l| l.id == pid) {
                listed[pi] = true;
            }
            cur = doc.layer(pid).and_then(|l| l.parent_id);
        }
    }
    listed
}

/// True for layers that are listed but never rendered in exports.
fn is_reference(doc: &Document, i: usize) -> bool {
    let l = &doc.layers()[i];
    l.reference_layer || l.kind == LayerKind::Reference
}

/// A copy of `doc` (sharing all pixels) whose layer visibility renders exactly the layers an
/// export with this selection shows. Reference layers are hidden.
pub fn export_view(doc: &Document, layers: Option<&[LayerId]>) -> Result<Document, SpriteError> {
    let shown = shown_layers(doc, layers)?;
    let mut view = doc.clone();
    set_view_visibility(doc, &mut view, &shown, None);
    Ok(view)
}

/// Sets `view`'s layer visibility to `shown`, limited to `only` and its ancestors when given.
fn set_view_visibility(doc: &Document, view: &mut Document, shown: &[bool], only: Option<usize>) {
    let keep: Option<Vec<bool>> = only.map(|leaf| {
        let mut keep = vec![false; shown.len()];
        keep[leaf] = true;
        let mut cur = doc.layers()[leaf].parent_id;
        for _ in 0..shown.len() {
            let Some(pid) = cur else { break };
            if let Some(pi) = doc.layers().iter().position(|l| l.id == pid) {
                keep[pi] = true;
            }
            cur = doc.layer(pid).and_then(|l| l.parent_id);
        }
        keep
    });
    let ids: Vec<LayerId> = doc.layers().iter().map(|l| l.id).collect();
    for (i, id) in ids.into_iter().enumerate() {
        let visible = shown[i] && !is_reference(doc, i) && keep.as_ref().is_none_or(|k| k[i]);
        if let Some(l) = view.layer_mut(id) {
            l.visible = visible;
        }
    }
}

/// One frame on the sheet.
struct Sample {
    frame: usize,
    /// Layer index (split layers), or `None` for every shown layer.
    layer: Option<usize>,
    /// Index into the Aseprite-ordered tag list.
    tag: Option<usize>,
    name: String,
    /// Source rectangle in scaled sprite pixels.
    src: (u32, u32, u32, u32),
    trimmed: bool,
    /// Trimmed to nothing: a transparent 1x1 frame.
    empty: bool,
    /// Cell origin on the sheet.
    cell: (u32, u32),
}

impl Sample {
    fn group(&self) -> (Option<usize>, Option<usize>) {
        (self.layer, self.tag)
    }
}

/// Values for `--filename-format` placeholders.
struct NameInfo<'a> {
    title: &'a str,
    layer: &'a str,
    group: &'a str,
    tag: &'a str,
    outer_tag: &'a str,
    frame: usize,
    tag_frame: usize,
    duration: u16,
}

/// Aseprite's default name format for one output group.
fn default_format(has_layer: bool, has_tag: bool, has_frames: bool) -> String {
    let mut f = String::from("{title}");
    if has_layer {
        f.push_str(" ({layer})");
    }
    if has_tag {
        f.push_str(" #{tag}");
    }
    if has_frames {
        f.push_str(" {frame}");
    }
    f.push_str(".{extension}");
    f
}

/// Formats a frame counter: `{frame}` counts from 0; `{frame01}` counts from 1, padded to 2.
fn counter(n: usize, digits: &str) -> Option<String> {
    if digits.is_empty() {
        return Some(n.to_string());
    }
    if !digits.bytes().all(|b| b.is_ascii_digit()) || digits.len() > 9 {
        return None;
    }
    let start: usize = digits.parse().ok()?;
    Some(format!("{:0width$}", n + start, width = digits.len()))
}

fn format_name(format: &str, info: &NameInfo) -> String {
    let mut out = String::with_capacity(format.len() + 16);
    let mut rest = format;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let key = &after[..close];
        let value = match key {
            "title" => Some(info.title.to_owned()),
            "name" => Some(format!("{}.aseprite", info.title)),
            "extension" => Some("aseprite".to_owned()),
            "path" => Some(String::new()),
            "layer" => Some(info.layer.to_owned()),
            "group" => Some(info.group.to_owned()),
            "tag" | "innertag" => Some(info.tag.to_owned()),
            "outertag" => Some(info.outer_tag.to_owned()),
            "duration" => Some(info.duration.to_string()),
            _ => {
                if let Some(d) = key.strip_prefix("tagframe") {
                    counter(info.tag_frame, d)
                } else if let Some(d) = key.strip_prefix("frame") {
                    counter(info.frame, d)
                } else {
                    None
                }
            }
        };
        match value {
            Some(v) => out.push_str(&v),
            None => {
                out.push('{');
                out.push_str(key);
                out.push('}');
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// The innermost (shortest) or outermost (longest) tag containing `frame`; ties go to the first
/// tag in Aseprite order.
fn tag_at<'a>(tags: &[&'a FrameTag], frame: usize, inner: bool) -> Option<&'a FrameTag> {
    let mut found: Option<&FrameTag> = None;
    for t in tags {
        if frame < t.from || frame > t.to {
            continue;
        }
        let better = match found {
            None => true,
            Some(f) if inner => t.to - t.from < f.to - f.from,
            Some(f) => t.to - t.from > f.to - f.from,
        };
        if better {
            found = Some(t);
        }
    }
    found
}

fn checked_add(parts: &[u64]) -> u64 {
    parts.iter().fold(0u64, |a, b| a.saturating_add(*b))
}

/// Places every sample's cell and returns the sheet size (in u64 so oversize sheets are caught
/// by the caller instead of overflowing).
fn layout(samples: &mut [Sample], opts: &SpritesheetExportOptions, cell_size: impl Fn(&Sample) -> (u64, u64)) -> (u64, u64) {
    let bp = opts.border_padding as u64;
    let sp = opts.shape_padding as u64;
    let split = opts.split_layers || opts.split_tags;
    let (mut right, mut bottom) = (0u64, 0u64);
    let mut place = |s: &mut Sample, x: u64, y: u64, size: (u64, u64)| {
        s.cell = (x.min(u32::MAX as u64) as u32, y.min(u32::MAX as u64) as u32);
        right = right.max(x.saturating_add(size.0));
        bottom = bottom.max(y.saturating_add(size.1));
    };
    match opts.layout {
        AtlasLayout::HorizontalStrip | AtlasLayout::Rows { .. } => {
            let (limit, split) = match opts.layout {
                AtlasLayout::Rows { columns } => (columns.max(1) as usize, split),
                _ => (usize::MAX, false),
            };
            let (mut x, mut y, mut row_h, mut in_row) = (bp, bp, 0u64, 0usize);
            let mut prev = None;
            for s in samples.iter_mut() {
                let size = cell_size(s);
                if in_row > 0 && (in_row >= limit || (split && prev != Some(s.group()))) {
                    x = bp;
                    y = checked_add(&[y, row_h, sp]);
                    row_h = 0;
                    in_row = 0;
                }
                prev = Some(s.group());
                place(s, x, y, size);
                x = checked_add(&[x, size.0, sp]);
                row_h = row_h.max(size.1);
                in_row += 1;
            }
        }
        AtlasLayout::VerticalStrip | AtlasLayout::Columns { .. } => {
            let (limit, split) = match opts.layout {
                AtlasLayout::Columns { rows } => (rows.max(1) as usize, split),
                _ => (usize::MAX, false),
            };
            let (mut x, mut y, mut col_w, mut in_col) = (bp, bp, 0u64, 0usize);
            let mut prev = None;
            for s in samples.iter_mut() {
                let size = cell_size(s);
                if in_col > 0 && (in_col >= limit || (split && prev != Some(s.group()))) {
                    y = bp;
                    x = checked_add(&[x, col_w, sp]);
                    col_w = 0;
                    in_col = 0;
                }
                prev = Some(s.group());
                place(s, x, y, size);
                y = checked_add(&[y, size.1, sp]);
                col_w = col_w.max(size.0);
                in_col += 1;
            }
        }
        AtlasLayout::Packed => {
            let sizes: Vec<(u64, u64)> = samples.iter().map(&cell_size).collect();
            let area: u64 = sizes
                .iter()
                .map(|(w, h)| w.saturating_add(sp).saturating_mul(h.saturating_add(sp)))
                .fold(0u64, |a, b| a.saturating_add(b));
            let widest = sizes.iter().map(|s| s.0).max().unwrap_or(1);
            let target = ((area as f64).sqrt().ceil() as u64).max(widest);
            let (mut x, mut y, mut shelf_h) = (bp, bp, 0u64);
            for (s, size) in samples.iter_mut().zip(sizes) {
                if x > bp && x.saturating_add(size.0) > bp.saturating_add(target) {
                    x = bp;
                    y = checked_add(&[y, shelf_h, sp]);
                    shelf_h = 0;
                }
                place(s, x, y, size);
                x = checked_add(&[x, size.0, sp]);
                shelf_h = shelf_h.max(size.1);
            }
        }
    }
    (right.saturating_add(bp), bottom.saturating_add(bp))
}

/// Exports a sprite sheet PNG and its Aseprite-compatible JSON. Memory holds the sheet, one
/// frame composite, and the encoded output; with `trim`, frames are composited twice (once to
/// measure, once to draw) instead of being kept.
pub fn export_spritesheet(doc: &Document, opts: &SpritesheetExportOptions) -> Result<SpritesheetArtifact, SpriteError> {
    if !(1..=32).contains(&opts.scale) {
        return Err(invalid(format!("Sheet scale must be 1..=32, got {}", opts.scale)));
    }
    match opts.layout {
        AtlasLayout::Rows { columns: 0 } => return Err(invalid("Rows layout needs at least 1 column")),
        AtlasLayout::Columns { rows: 0 } => return Err(invalid("Columns layout needs at least 1 row")),
        _ => {}
    }
    for (what, n) in [
        ("border_padding", opts.border_padding),
        ("shape_padding", opts.shape_padding),
        ("inner_padding", opts.inner_padding),
    ] {
        if n > MAX_BUFFER_DIM {
            return Err(invalid(format!("{what} is {n}; the most is {MAX_BUFFER_DIM}")));
        }
    }
    if let Some(f) = &opts.filename_format {
        if f.len() > MAX_FILENAME_FORMAT_BYTES {
            return Err(invalid(format!(
                "filename_format is {} bytes; the most is {MAX_FILENAME_FORMAT_BYTES}",
                f.len()
            )));
        }
    }
    let scale = opts.scale;
    let total = doc.frame_count();
    let selected: Option<Vec<usize>> = match &opts.frames {
        Some(list) => {
            let mut list = list.clone();
            list.sort_unstable();
            list.dedup();
            if let Some(&bad) = list.iter().find(|&&f| f >= total) {
                return Err(SpriteError::FrameOutOfRange { frame: bad, total });
            }
            if list.is_empty() {
                return Err(invalid("No frames selected"));
            }
            Some(list)
        }
        None => None,
    };
    let in_selection = |f: usize| selected.as_ref().is_none_or(|s| s.binary_search(&f).is_ok());

    let tags = aseprite_tag_order(doc);
    let tag_items: Vec<Option<usize>> = if let Some(tid) = opts.tag_id {
        let i = tags
            .iter()
            .position(|t| t.id == tid)
            .ok_or_else(|| invalid(format!("Tag {tid} not found")))?;
        vec![Some(i)]
    } else if opts.split_tags && !tags.is_empty() {
        (0..tags.len()).map(Some).collect()
    } else {
        vec![None]
    };

    let shown = shown_layers(doc, opts.layers.as_deref())?;
    let layers = doc.layers();
    let layer_items: Vec<Option<usize>> = if opts.split_layers {
        (0..layers.len())
            .filter(|&i| shown[i] && layers[i].kind != LayerKind::Group)
            .map(Some)
            .collect()
    } else {
        vec![None]
    };
    // A single selected layer names the frames like `--layer` does.
    let named_layer: Option<usize> = match opts.layers.as_deref() {
        Some([one]) if !opts.split_layers => layers.iter().position(|l| l.id == *one),
        _ => None,
    };

    let mut samples: Vec<Sample> = Vec::new();
    for &tag_item in &tag_items {
        for &layer_item in &layer_items {
            let frames: Vec<usize> = match tag_item {
                Some(ti) => (tags[ti].from..=tags[ti].to.min(total.saturating_sub(1)))
                    .filter(|&f| in_selection(f))
                    .collect(),
                None => match &selected {
                    Some(s) => s.clone(),
                    None => (0..total).collect(),
                },
            };
            if frames.is_empty() {
                continue;
            }
            if samples.len() + frames.len() > MAX_SHEET_FRAMES {
                return Err(SpriteError::limit(
                    LIMIT_SHEET_FRAMES,
                    MAX_SHEET_FRAMES as u64,
                    (samples.len() + frames.len()) as u64,
                ));
            }
            let name_layer = layer_item.or(named_layer);
            let layer_name = name_layer.map_or("", |i| layers[i].name.as_str());
            let group_name = name_layer
                .and_then(|i| layers[i].parent_id)
                .and_then(|p| doc.layer(p))
                .map_or("", |l| l.name.as_str());
            let item_tag = tag_item.map(|ti| tags[ti]);
            let format = opts.filename_format.clone().unwrap_or_else(|| {
                default_format(
                    name_layer.is_some(),
                    item_tag.is_some_and(|t| !t.name.is_empty()),
                    frames.len() > 1,
                )
            });
            for (out_frame, &frame) in frames.iter().enumerate() {
                let inner = item_tag.or_else(|| tag_at(&tags, frame, true));
                let outer = tag_at(&tags, frame, false);
                let name = format_name(
                    &format,
                    &NameInfo {
                        title: &doc.name,
                        layer: layer_name,
                        group: group_name,
                        tag: inner.map_or("", |t| t.name.as_str()),
                        outer_tag: outer.map_or("", |t| t.name.as_str()),
                        frame: out_frame,
                        tag_frame: inner.map_or(out_frame, |t| frame.saturating_sub(t.from)),
                        duration: doc.frames()[frame].duration_ms,
                    },
                );
                if name.len() > MAX_FRAME_NAME_BYTES {
                    return Err(invalid(format!(
                        "Frame name '{}...' is {} bytes; names may be at most {MAX_FRAME_NAME_BYTES} bytes (use a shorter filename_format)",
                        name.chars().take(32).collect::<String>(),
                        name.len()
                    )));
                }
                samples.push(Sample {
                    frame,
                    layer: layer_item,
                    tag: tag_item,
                    name,
                    src: (0, 0, 0, 0),
                    trimmed: false,
                    empty: false,
                    cell: (0, 0),
                });
            }
        }
    }
    if samples.is_empty() {
        return Err(invalid("Nothing to export: no frames or layers match the selection"));
    }

    let (sprite_w, sprite_h) = (doc.width() * scale, doc.height() * scale);
    let passes = if opts.trim { 2 } else { 1 };
    let work = (samples.len() as u64)
        .saturating_mul(doc.width() as u64 * doc.height() as u64)
        .saturating_mul(passes);
    if work > MAX_EXPORT_PIXELS {
        return Err(SpriteError::limit(LIMIT_EXPORT_PIXELS, MAX_EXPORT_PIXELS, work));
    }

    let mut view = doc.clone();
    let mut view_layer: Option<Option<usize>> = None;
    let mut composite = |view: &mut Document, s: &Sample| -> CanvasBuffer {
        if view_layer != Some(s.layer) {
            set_view_visibility(doc, view, &shown, s.layer);
            view_layer = Some(s.layer);
        }
        view.composite_frame(s.frame, false)
    };

    // Measure.
    for s in samples.iter_mut() {
        if opts.trim {
            let comp = composite(&mut view, s);
            match comp.trim_bounds() {
                Some((x, y, w, h)) => {
                    s.src = (x * scale, y * scale, w * scale, h * scale);
                    s.trimmed = (w, h) != (doc.width(), doc.height());
                }
                None => {
                    s.src = (0, 0, 1, 1);
                    s.trimmed = true;
                    s.empty = true;
                }
            }
        } else {
            s.src = (0, 0, sprite_w, sprite_h);
        }
    }

    let ext = u64::from(opts.extrude);
    let ip = opts.inner_padding as u64;
    let (sheet_w, sheet_h) = layout(&mut samples, opts, |s| {
        (s.src.2 as u64 + 2 * (ip + ext), s.src.3 as u64 + 2 * (ip + ext))
    });
    let clamp = |v: u64| v.min(u32::MAX as u64) as u32;
    validate_buffer_dimensions(clamp(sheet_w.max(1)), clamp(sheet_h.max(1)))?;
    let (sheet_w, sheet_h) = (sheet_w as u32, sheet_h as u32);

    // Draw.
    let mut sheet = CanvasBuffer::new(sheet_w, sheet_h)?;
    let (ext, ip) = (ext as i32, ip as i32);
    for s in samples.iter().filter(|s| !s.empty) {
        let (sx, sy, sw, sh) = s.src;
        let comp = composite(&mut view, s);
        let img_x = s.cell.0 as i32 + ext + ip;
        let img_y = s.cell.1 as i32 + ext + ip;
        let (sw, sh) = (sw as i32, sh as i32);
        let sc = scale as i32;
        for dy in -ext..sh + ext {
            let cy = dy.clamp(0, sh - 1);
            let src_y = (sy as i32 + cy) / sc;
            for dx in -ext..sw + ext {
                let cx = dx.clamp(0, sw - 1);
                let px = comp.get_pixel((sx as i32 + cx) / sc, src_y);
                if px.a != 0 {
                    sheet.set_pixel(img_x + dx, img_y + dy, px);
                }
            }
        }
    }
    drop(view);

    let (png_bytes, indexed) = encode_sheet_png(doc, &sheet)?;
    drop(sheet);
    let listed = listed_layers(doc, opts.layers.as_deref(), &shown);
    let metadata_json = write_json(doc, opts, &samples, &tags, &listed, (sheet_w, sheet_h), indexed);
    Ok(SpritesheetArtifact {
        png_bytes,
        metadata_json,
        width: sheet_w,
        height: sheet_h,
    })
}

/// Encodes the sheet as an indexed PNG when the sprite is indexed and every pixel is a palette
/// color (as Aseprite does), otherwise as RGBA. Returns the bytes and whether they are indexed.
fn encode_sheet_png(doc: &Document, sheet: &CanvasBuffer) -> Result<(Vec<u8>, bool), SpriteError> {
    if let ColorMode::Indexed { transparent_index } = doc.color_mode {
        if let Some(bytes) = encode_indexed(doc, sheet, transparent_index)? {
            return Ok((bytes, true));
        }
    }
    Ok((super::png_atlas::encode_png_canvas(sheet, 1)?, false))
}

fn encode_indexed(doc: &Document, sheet: &CanvasBuffer, transparent: u8) -> Result<Option<Vec<u8>>, SpriteError> {
    let colors = doc.palette.colors();
    let entries = colors.len().max(transparent as usize + 1).min(256);
    let mut lookup: HashMap<Rgba, u8> = HashMap::new();
    for (i, c) in colors.iter().enumerate().take(entries) {
        if i != transparent as usize {
            lookup.entry(*c).or_insert(i as u8);
        }
    }
    let mut indexes = Vec::with_capacity(sheet.raw_rgba().len() / 4);
    for px in sheet.raw_rgba().chunks_exact(4) {
        if px[3] == 0 {
            indexes.push(transparent);
            continue;
        }
        match lookup.get(&Rgba::new(px[0], px[1], px[2], px[3])) {
            Some(&i) => indexes.push(i),
            None => return Ok(None),
        }
    }
    let mut plte = Vec::with_capacity(entries * 3);
    let mut trns = Vec::with_capacity(entries);
    for i in 0..entries {
        let c = colors.get(i).copied().unwrap_or(Rgba::TRANSPARENT);
        plte.extend_from_slice(&[c.r, c.g, c.b]);
        trns.push(if i == transparent as usize { 0 } else { c.a });
    }
    let err = |e: png::EncodingError| SpriteError::CodecError {
        format: "png".into(),
        message: format!("PNG encode error: {e}"),
    };
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, sheet.width(), sheet.height());
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_palette(plte);
        encoder.set_trns(trns);
        let mut writer = encoder.write_header().map_err(err)?;
        writer.write_image_data(&indexes).map_err(err)?;
    }
    Ok(Some(out))
}

// --- JSON writer, in Aseprite's layout ---

fn js(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

/// Formats a number like C++ `std::ostream << double` with the default precision (`%g`, 6
/// significant digits), which is how Aseprite writes float properties.
fn fmt_g(v: f64) -> String {
    if !v.is_finite() {
        return "null".into();
    }
    if v == 0.0 {
        return "0".into();
    }
    let sci = format!("{v:.5e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let trim = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            s.to_owned()
        }
    };
    if !(-4..6).contains(&exp) {
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{}e{sign}{:02}", trim(mantissa), exp.abs())
    } else {
        trim(&format!("{v:.*}", (5 - exp) as usize))
    }
}

fn write_property(out: &mut String, value: &PropertyValue) {
    match value {
        PropertyValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        PropertyValue::Int8(v) => out.push_str(&v.to_string()),
        PropertyValue::Uint8(v) => out.push_str(&v.to_string()),
        PropertyValue::Int16(v) => out.push_str(&v.to_string()),
        PropertyValue::Uint16(v) => out.push_str(&v.to_string()),
        PropertyValue::Int32(v) => out.push_str(&v.to_string()),
        PropertyValue::Uint32(v) => out.push_str(&v.to_string()),
        PropertyValue::Int64(v) => out.push_str(&v.to_string()),
        PropertyValue::Uint64(v) => out.push_str(&v.to_string()),
        PropertyValue::Fixed(raw) => out.push_str(&fmt_g(*raw as f64 / 65536.0)),
        PropertyValue::Float(v) => out.push_str(&fmt_g(*v as f64)),
        PropertyValue::Double(v) => out.push_str(&fmt_g(*v)),
        PropertyValue::String(s) => out.push_str(&js(s)),
        PropertyValue::Map(map) => write_map(out, &mut map.iter().map(|(k, v)| (k.as_str(), MapEntry::Value(v)))),
        // Aseprite 1.3.18 writes these types as this string.
        PropertyValue::Point { .. }
        | PropertyValue::Size { .. }
        | PropertyValue::Rect { .. }
        | PropertyValue::Vector(_)
        | PropertyValue::Uuid(_) => out.push_str("\"[unsupported type]\""),
    }
}

enum MapEntry<'a> {
    Value(&'a PropertyValue),
    Map(&'a PropertyMap),
}

fn write_map<'a>(out: &mut String, entries: &mut dyn Iterator<Item = (&'a str, MapEntry<'a>)>) {
    out.push('{');
    for (i, (k, v)) in entries.enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(&js(k));
        out.push_str(": ");
        match v {
            MapEntry::Value(v) => write_property(out, v),
            MapEntry::Map(m) => write_map(out, &mut m.iter().map(|(k, v)| (k.as_str(), MapEntry::Value(v)))),
        }
    }
    out.push('}');
}

fn has_content(color: Option<Rgba>, ud: &UserData) -> bool {
    color.is_some_and(|c| c.a != 0)
        || ud.text.as_deref().is_some_and(|t| !t.is_empty())
        || ud.properties.iter().any(|(_, m)| !m.is_empty())
}

/// `, "color": ..., "data": ..., "properties": {...}` for the parts that are set, like
/// Aseprite's user data writer. User properties come first, then each extension's map under its
/// extension id.
fn user_data_json(color: Option<Rgba>, ud: &UserData) -> String {
    let mut out = String::new();
    if let Some(c) = color.filter(|c| c.a != 0) {
        let _ = write!(out, ", \"color\": \"#{:02x}{:02x}{:02x}{:02x}\"", c.r, c.g, c.b, c.a);
    }
    if let Some(text) = ud.text.as_deref().filter(|t| !t.is_empty()) {
        let _ = write!(out, ", \"data\": {}", js(text));
    }
    let user = ud.properties_for("");
    let extensions: Vec<&(String, PropertyMap)> =
        ud.properties.iter().filter(|(k, m)| !k.is_empty() && !m.is_empty()).collect();
    if user.is_some_and(|m| !m.is_empty()) || !extensions.is_empty() {
        out.push_str(", \"properties\": ");
        let user_entries = user
            .into_iter()
            .flat_map(|m| m.iter().map(|(k, v)| (k.as_str(), MapEntry::Value(v))));
        let ext_entries = extensions.iter().map(|(k, m)| (k.as_str(), MapEntry::Map(m)));
        write_map(&mut out, &mut user_entries.chain(ext_entries));
    }
    out
}

/// Cels of `layer` (as `(frame, user data)`) whose user data Aseprite would print. A linked cel
/// shares its source cel's data.
fn cels_with_user_data(layer: &crate::document::Layer) -> Vec<(usize, &UserData)> {
    layer
        .cels
        .iter()
        .enumerate()
        .filter_map(|(f, cel)| {
            let ud = match cel.data {
                CelData::Empty => return None,
                CelData::Linked { source_frame } if cel.user_data.is_empty() => &layer.cels.get(source_frame)?.user_data,
                _ => &cel.user_data,
            };
            has_content(ud.color, ud).then_some((f, ud))
        })
        .collect()
}

/// True when `id` is inside group `group` at any depth.
fn is_descendant(doc: &Document, id: LayerId, group: LayerId) -> bool {
    let mut cur = doc.layer(id).and_then(|l| l.parent_id);
    for _ in 0..doc.layers().len() {
        match cur {
            Some(p) if p == group => return true,
            Some(p) => cur = doc.layer(p).and_then(|l| l.parent_id),
            None => return false,
        }
    }
    false
}

fn direction_name(d: PlaybackDirection) -> &'static str {
    match d {
        PlaybackDirection::Forward => "forward",
        PlaybackDirection::Reverse => "reverse",
        PlaybackDirection::PingPong => "pingpong",
        PlaybackDirection::PingPongReverse => "pingpong_reverse",
    }
}

/// Blend mode names as Aseprite writes them.
pub fn blend_mode_name(mode: BlendMode) -> &'static str {
    match mode {
        BlendMode::Normal => "normal",
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::ColorDodge => "color_dodge",
        BlendMode::ColorBurn => "color_burn",
        BlendMode::HardLight => "hard_light",
        BlendMode::SoftLight => "soft_light",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Hue => "hsl_hue",
        BlendMode::Saturation => "hsl_saturation",
        BlendMode::Color => "hsl_color",
        BlendMode::Luminosity => "hsl_luminosity",
        BlendMode::Addition => "addition",
        BlendMode::Subtract => "subtract",
        BlendMode::Divide => "divide",
    }
}

fn rect_json(
    x: impl std::fmt::Display,
    y: impl std::fmt::Display,
    w: impl std::fmt::Display,
    h: impl std::fmt::Display,
) -> String {
    format!("{{ \"x\": {x}, \"y\": {y}, \"w\": {w}, \"h\": {h} }}")
}

fn write_json(
    doc: &Document,
    opts: &SpritesheetExportOptions,
    samples: &[Sample],
    tags: &[&FrameTag],
    listed: &[bool],
    size: (u32, u32),
    indexed: bool,
) -> String {
    let scale = opts.scale;
    let ext = u32::from(opts.extrude);
    let ip = opts.inner_padding;
    let (src_w, src_h) = (doc.width() * scale, doc.height() * scale);
    let hash = opts.json_format == AtlasJsonFormat::Hash;
    let mut out = String::with_capacity(512 + samples.len() * 320);
    out.push_str(if hash { "{ \"frames\": {\n" } else { "{ \"frames\": [\n" });
    for (i, s) in samples.iter().enumerate() {
        if i > 0 {
            out.push_str(",\n");
        }
        if hash {
            let _ = writeln!(out, "   {}: {{", js(&s.name));
        } else {
            let _ = writeln!(out, "   {{\n    \"filename\": {},", js(&s.name));
        }
        let (sx, sy, sw, sh) = s.src;
        let _ = writeln!(
            out,
            "    \"frame\": {},",
            rect_json(s.cell.0 + ext, s.cell.1 + ext, sw + 2 * ip, sh + 2 * ip)
        );
        out.push_str("    \"rotated\": false,\n");
        let _ = writeln!(out, "    \"trimmed\": {},", s.trimmed);
        let _ = writeln!(out, "    \"spriteSourceSize\": {},", rect_json(sx, sy, sw, sh));
        let _ = writeln!(out, "    \"sourceSize\": {{ \"w\": {src_w}, \"h\": {src_h} }},");
        let _ = write!(out, "    \"duration\": {}\n   }}", doc.frames()[s.frame].duration_ms);
    }
    out.push_str(if hash { "\n },\n" } else { "\n ],\n" });
    out.push_str(" \"meta\": {\n");
    out.push_str("  \"app\": \"sprite-engine\",\n");
    let _ = writeln!(out, "  \"version\": {},", js(crate::ENGINE_VERSION));
    let _ = writeln!(out, "  \"image\": {},", js(&opts.image_name));
    let _ = writeln!(out, "  \"format\": \"{}\",", if indexed { "I8" } else { "RGBA8888" });
    let _ = writeln!(out, "  \"size\": {{ \"w\": {}, \"h\": {} }},", size.0, size.1);
    out.push_str("  \"scale\": \"1\",\n");

    out.push_str("  \"frameTags\": [");
    for (i, t) in tags.iter().enumerate() {
        out.push_str(if i > 0 { ",\n" } else { "\n" });
        let _ = write!(
            out,
            "   {{ \"name\": {}, \"from\": {}, \"to\": {}, \"direction\": \"{}\"",
            js(&t.name),
            t.from,
            t.to,
            direction_name(t.direction)
        );
        if t.repeat > 0 {
            let _ = write!(out, ", \"repeat\": \"{}\"", t.repeat);
        }
        let _ = write!(out, "{} }}", user_data_json(Some(t.color), &t.user_data));
    }
    out.push_str("\n  ],\n");

    out.push_str("  \"layers\": [");
    let mut first = true;
    for (i, layer) in doc.layers().iter().enumerate() {
        if !listed[i] {
            continue;
        }
        out.push_str(if first { "\n" } else { ",\n" });
        first = false;
        let _ = write!(out, "   {{ \"name\": {}", js(&layer.name));
        if let Some(parent) = layer.parent_id.and_then(|p| doc.layer(p)) {
            let _ = write!(out, ", \"group\": {}", js(&parent.name));
        }
        if layer.kind != LayerKind::Group {
            let _ = write!(
                out,
                ", \"opacity\": {}, \"blendMode\": \"{}\"",
                layer.opacity,
                blend_mode_name(layer.blend_mode)
            );
        }
        out.push_str(&user_data_json(layer.user_data.color, &layer.user_data));
        // Like Aseprite's `Layer::getCels`, a group reports the cels of every layer inside it.
        let cels: Vec<(usize, &UserData)> = if layer.kind == LayerKind::Group {
            doc.layers()
                .iter()
                .filter(|l| l.kind != LayerKind::Group && is_descendant(doc, l.id, layer.id))
                .flat_map(cels_with_user_data)
                .collect()
        } else {
            cels_with_user_data(layer)
        };
        if !cels.is_empty() {
            out.push_str(", \"cels\": [");
            for (j, (f, ud)) in cels.iter().enumerate() {
                if j > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "{{ \"frame\": {f}{} }}", user_data_json(ud.color, ud));
            }
            out.push(']');
        }
        out.push_str(" }");
    }
    out.push_str("\n  ],\n");

    out.push_str("  \"slices\": [");
    // Slice coordinates come from decoded files, so scale them in 64 bits.
    let (s, su) = (scale as i64, scale as u64);
    // Aseprite reads slices into the reverse of their file order, which is the reverse of
    // document order, and lists them in that order.
    for (i, slice) in doc.slices().iter().rev().enumerate() {
        out.push_str(if i > 0 { ",\n" } else { "\n" });
        let _ = write!(
            out,
            "   {{ \"name\": {}{}, \"keys\": [",
            js(&slice.name),
            user_data_json(Some(slice.color), &slice.user_data)
        );
        let keys = std::iter::once((slice.key_frame, &slice.key)).chain(slice.later_keys.iter().map(|(f, k)| (*f, k)));
        for (j, (frame, key)) in keys.enumerate() {
            if j > 0 {
                out.push_str(", ");
            }
            let _ = write!(
                out,
                "{{ \"frame\": {frame}, \"bounds\": {}",
                rect_json(key.x as i64 * s, key.y as i64 * s, key.width as u64 * su, key.height as u64 * su)
            );
            // Aseprite omits an empty center (a key in a slice whose other keys have one).
            if let Some((cx, cy, cw, ch)) = key.center.filter(|c| c.2 > 0 && c.3 > 0) {
                let _ = write!(out, ", \"center\": {}", rect_json(cx as i64 * s, cy as i64 * s, cw as u64 * su, ch as u64 * su));
            }
            if let Some((px, py)) = key.pivot {
                let _ = write!(out, ", \"pivot\": {{ \"x\": {}, \"y\": {} }}", px as i64 * s, py as i64 * s);
            }
            out.push_str(" }");
        }
        out.push_str("] }");
    }
    out.push_str("\n  ]\n }\n}\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_g_matches_cpp_default_stream_format() {
        for (v, s) in [
            (0.1, "0.1"),
            (1.5, "1.5"),
            (0.123456789, "0.123457"),
            (1234567.0, "1.23457e+06"),
            (0.00001234, "1.234e-05"),
            (100000.0, "100000"),
            (999999.5, "1e+06"),
            (-2.0 / 3.0, "-0.666667"),
            (0.0001, "0.0001"),
            (3.0, "3"),
        ] {
            assert_eq!(fmt_g(v), s, "{v}");
        }
        assert_eq!(fmt_g(f64::NAN), "null");
    }

    #[test]
    fn name_placeholders() {
        let info = NameInfo {
            title: "hero",
            layer: "arm",
            group: "body",
            tag: "walk",
            outer_tag: "all",
            frame: 4,
            tag_frame: 1,
            duration: 90,
        };
        assert_eq!(
            format_name("{title}|{name}|{layer}|{group}|{tag}|{outertag}|{frame}|{frame1}|{frame001}|{tagframe}|{tagframe01}|{duration}|{extension}|{nope}|{", &info),
            "hero|hero.aseprite|arm|body|walk|all|4|5|005|1|02|90|aseprite|{nope}|{"
        );
        assert_eq!(default_format(true, true, true), "{title} ({layer}) #{tag} {frame}.{extension}");
        assert_eq!(default_format(false, false, false), "{title}.{extension}");
    }
}
