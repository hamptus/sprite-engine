//! Preview images: how the calling model sees its sprite. Frames are composited exactly as
//! exported, scaled up with nearest neighbor, and drawn over a checkerboard with an optional
//! pixel grid, frame labels, and onion skin.

use crate::{
    error::{EngineError, ErrorCode},
    refs::{resolve_frames, resolve_layer, FrameSel, LayerRef},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sprite_core::{
    blend::{blend_pixel, BlendMode},
    canvas::CanvasBuffer,
    codecs::png_atlas::encode_png_compact,
    color::Rgba,
    document::{Document, LayerId},
};
use std::{borrow::Cow, collections::HashSet};

/// Largest preview width or height, in output pixels.
pub const MAX_PREVIEW_DIM: u32 = 2048;
/// The default scale is the largest one that keeps the longest side within this many pixels.
pub const DEFAULT_PREVIEW_DIM: u32 = 512;
/// The default scale of a `"clean"` preview keeps the longest side within this many pixels.
pub const CLEAN_PREVIEW_DIM: u32 = 256;
/// Largest scale factor.
pub const MAX_PREVIEW_SCALE: u8 = 16;
/// Most onion skin frames on each side.
pub const MAX_ONION_FRAMES: u8 = 8;

/// Grid lines: mid gray at 40% alpha.
pub const GRID_COLOR: Rgba = Rgba::new(128, 128, 128, 102);
/// Light checkerboard square.
pub const CHECKER_LIGHT: Rgba = Rgba::new(0xd8, 0xd8, 0xd8, 255);
/// Dark checkerboard square.
pub const CHECKER_DARK: Rgba = Rgba::new(0xb0, 0xb0, 0xb0, 255);
/// 1 px lines between frame cells.
pub const SEPARATOR_COLOR: Rgba = Rgba::new(0x40, 0x40, 0x40, 255);
/// Background of the frame number band.
pub const LABEL_BACKGROUND: Rgba = Rgba::new(0x20, 0x20, 0x20, 255);
/// Frame number digits.
pub const LABEL_COLOR: Rgba = Rgba::new(0xf0, 0xf0, 0xf0, 255);
/// Previous onion frames are mixed 50% with this color.
pub const ONION_PREV_TINT: Rgba = Rgba::new(0xff, 0x20, 0x20, 255);
/// Next onion frames are mixed 50% with this color.
pub const ONION_NEXT_TINT: Rgba = Rgba::new(0x20, 0x60, 0xff, 255);
/// Opacity of the nearest onion frame; the frame `n` steps away gets `ONION_ALPHA / n`.
pub const ONION_ALPHA: u8 = 96;

/// How several frames are arranged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PreviewLayout {
    /// One frame on its own.
    Single,
    /// All frames in one row, left to right.
    Strip,
    /// Frames in rows of `ceil(sqrt(n))` columns, left to right then top to bottom.
    Grid,
}

/// What a preview is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PreviewStyle {
    /// For editing: large, with a pixel grid, coordinate rulers, and a checkerboard behind
    /// transparent pixels.
    #[default]
    Inspect,
    /// For judging the art the way a viewer sees it: no grid, no rulers, a flat background, and a
    /// default scale that keeps the image within 256 px per side.
    Clean,
}

/// Onion skin: neighboring frames drawn faintly behind each rendered frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OnionSpec {
    /// Previous frames to show, 0..=8, tinted red. The nearest is drawn at 96/255 opacity and the
    /// frame `n` steps back at `96 / n`.
    #[serde(default)]
    pub prev: u8,
    /// Next frames to show, 0..=8, tinted blue, with the same falloff.
    #[serde(default)]
    pub next: u8,
}

/// What to render and how.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewOptions {
    /// Frames to render: an index, a list, `{ "from", "to" }`, `{ "tag": "walk" }`, or `"all"`.
    /// Defaults to frame 0. Frames are rendered in ascending order.
    #[serde(default = "default_frames")]
    pub frames: FrameSel,
    /// `"single"`, `"strip"`, or `"grid"`. Defaults to `"single"` for one frame and `"grid"` for
    /// several. `"single"` with more than one frame is an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<PreviewLayout>,
    /// Output pixels per sprite pixel, from 1 to 16. Defaults to the largest scale that keeps the whole
    /// image within 512 px per side (at least 1). The image may not exceed 2048 px per side; an
    /// explicit scale over either limit is reduced to the largest that fits, and the result says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub scale: Option<u32>,
    /// `"inspect"` (the default) or `"clean"`. `"clean"` shows the sprite as a viewer sees it: no
    /// grid, no rulers, a flat `background` (mid gray unless given), and a default scale that
    /// keeps the image within 256 px per side. Use it to judge shapes, shading, and readability; use `"inspect"` to find
    /// coordinates.
    #[serde(default)]
    pub style: PreviewStyle,
    /// A flat `#rrggbb` color behind transparent pixels in place of the checkerboard, to see the
    /// sprite on the background it will be used on. Defaults to none (`"clean"`: `#808080`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    /// Draw coordinate rulers along the top and left of each frame: ticks labeled with the
    /// sprite x and y they sit on, so positions can be read off the image. They add a dark
    /// margin to the image. Defaults to on in the `"inspect"` style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rulers: Option<bool>,
    /// Draw a 1 px pixel grid (mid gray, 40% alpha) on each sprite pixel's top and left edge,
    /// inside the frame. Defaults to on when the scale is 4 or more in the `"inspect"` style;
    /// never drawn at scale 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<bool>,
    /// Draw a gray checkerboard behind transparent pixels. Defaults to true. When false,
    /// transparent pixels stay transparent in the PNG.
    #[serde(default = "default_true")]
    pub checkerboard: bool,
    /// Onion skin of neighboring frames behind each rendered frame. Frames past either end are
    /// skipped (no wrap around).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub onion: Option<OnionSpec>,
    /// Render only these layers (ids or exact names). Named layers render even when hidden; the
    /// children of a named group render when visible (or always with `include_hidden`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<Vec<LayerRef>>,
    /// Render hidden layers too. Defaults to false.
    #[serde(default)]
    pub include_hidden: bool,
    /// In `"strip"` and `"grid"` layouts, put 1 px dark separators between frames and a dark band
    /// above each frame showing its frame index (starting at 0, as in operations). The band and
    /// separators are part of the image size but not of any frame. Never drawn in `"single"`.
    /// Defaults to true.
    #[serde(default = "default_true")]
    pub frame_labels: bool,
}

impl Default for PreviewOptions {
    fn default() -> Self {
        Self {
            frames: default_frames(),
            layout: None,
            scale: None,
            style: PreviewStyle::Inspect,
            background: None,
            rulers: None,
            grid: None,
            checkerboard: true,
            onion: None,
            layers: None,
            include_hidden: false,
            frame_labels: true,
        }
    }
}

fn default_frames() -> FrameSel {
    FrameSel::One(0)
}

fn default_true() -> bool {
    true
}

/// A rendered preview. Only the metadata is serialized; the PNG travels separately.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RenderedImage {
    /// The PNG file bytes.
    #[serde(skip)]
    #[schemars(skip)]
    pub png: Vec<u8>,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Output pixels per sprite pixel.
    pub scale: u8,
    /// The frames shown, in the order they appear.
    pub frames: Vec<usize>,
    /// Whether coordinate rulers were drawn.
    #[serde(default)]
    pub rulers: bool,
    /// The scale that was asked for, when it was over the scale or size limit and `scale` is the
    /// largest that fits instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduced_from: Option<u32>,
}

/// Cell arrangement of a preview at one scale.
struct Layout {
    cols: u32,
    cell_w: u32,
    cell_h: u32,
    /// Height of the label band above each cell (0 without labels).
    band: u32,
    label_scale: u32,
    /// Separator width between cells (0 or 1).
    sep: u32,
    /// Width of the ruler left of each frame (0 without rulers).
    ruler_w: u32,
    /// Height of the ruler above each frame (0 without rulers).
    ruler_h: u32,
    /// Sprite pixels between ruler labels.
    ruler_step: u32,
    width: u64,
    height: u64,
}

fn digits(n: u32) -> u32 {
    n.max(1).ilog10() + 1
}

fn layout(doc: &Document, frames: usize, kind: PreviewLayout, scale: u32, labels: bool, rulers: bool) -> Layout {
    let n = frames as u64;
    let (cols, rows) = match kind {
        PreviewLayout::Single => (1, 1),
        PreviewLayout::Strip => (n, 1),
        PreviewLayout::Grid => {
            let mut c = 1u64;
            while c * c < n {
                c += 1;
            }
            (c, n.div_ceil(c))
        }
    };
    let cell_w = doc.width() * scale;
    let cell_h = doc.height() * scale;
    let labeled = labels && kind != PreviewLayout::Single;
    let label_scale = (cell_w / 32).clamp(1, 3);
    let band = if labeled { 7 * label_scale } else { 0 };
    let sep = u32::from(labeled);
    // Left ruler: 1 px margin, the widest y label, 1 px gap, 2 px tick. Top ruler: 1 px margin,
    // a 5 px label, 1 px gap, 2 px tick.
    let (ruler_w, ruler_h) = if rulers { (digits(doc.height() - 1) * 4 + 3, 9) } else { (0, 0) };
    // Labels sit a power of two apart, far enough that neighbors never touch.
    let room = (digits(doc.width() - 1) * 4 + 1).max(7);
    let mut ruler_step = 1;
    while ruler_step * scale < room {
        ruler_step *= 2;
    }
    let width = cols * (ruler_w + cell_w) as u64 + (cols - 1) * sep as u64;
    let height = rows * (band + ruler_h + cell_h) as u64 + (rows - 1) * sep as u64;
    Layout {
        // `cols` only exceeds u32 when `width` is already far past the cap, which is checked first.
        cols: cols.min(u32::MAX as u64) as u32,
        cell_w,
        cell_h,
        band,
        label_scale,
        sep,
        ruler_w,
        ruler_h,
        ruler_step,
        width,
        height,
    }
}

fn too_large(width: u64, height: u64, hint: &str) -> EngineError {
    EngineError::new(
        ErrorCode::LimitExceeded,
        format!("The preview would be {width}x{height} px, over the {MAX_PREVIEW_DIM} px limit per side; {hint}"),
    )
    .with_details(serde_json::json!({
        "what": "preview size",
        "limit": MAX_PREVIEW_DIM,
        "requested": width.max(height),
    }))
}

/// A copy of the document with layer visibility overridden for isolation or `include_hidden`, or
/// the document itself when neither is asked for. Cels are shared, so the copy is cheap.
fn visibility_doc<'a>(doc: &'a Document, opts: &PreviewOptions) -> Result<Cow<'a, Document>, EngineError> {
    if opts.layers.is_none() && !opts.include_hidden {
        return Ok(Cow::Borrowed(doc));
    }
    let Some(refs) = &opts.layers else {
        let mut copy = doc.clone();
        let ids: Vec<LayerId> = copy.layers().iter().map(|l| l.id).collect();
        for id in ids {
            if let Some(l) = copy.layer_mut(id) {
                l.visible = true;
            }
        }
        return Ok(Cow::Owned(copy));
    };
    if refs.is_empty() {
        return Err(EngineError::invalid("layers must name at least one layer; omit it to render all layers"));
    }
    let isolated: HashSet<LayerId> = refs.iter().map(|r| resolve_layer(doc, r)).collect::<Result<_, _>>()?;
    // Groups that contain an isolated layer must stay visible for the compositor to reach it.
    let mut ancestors = HashSet::new();
    for &id in &isolated {
        for parent in ancestors_of(doc, id) {
            ancestors.insert(parent);
        }
    }
    let mut copy = doc.clone();
    for layer in doc.layers() {
        let visible = if isolated.contains(&layer.id) || ancestors.contains(&layer.id) {
            true
        } else if ancestors_of(doc, layer.id).iter().any(|a| isolated.contains(a)) {
            opts.include_hidden || layer.visible
        } else {
            false
        };
        if let Some(l) = copy.layer_mut(layer.id) {
            l.visible = visible;
        }
    }
    Ok(Cow::Owned(copy))
}

/// The groups containing `id`, nearest first.
fn ancestors_of(doc: &Document, id: LayerId) -> Vec<LayerId> {
    let mut out = Vec::new();
    let mut cur = doc.layer(id).and_then(|l| l.parent_id);
    while let Some(p) = cur {
        if out.len() > doc.layers().len() || out.contains(&p) {
            break;
        }
        out.push(p);
        cur = doc.layer(p).and_then(|l| l.parent_id);
    }
    out
}

/// Renders a preview of `doc`.
pub(crate) fn render(doc: &Document, opts: &PreviewOptions) -> Result<RenderedImage, EngineError> {
    let frames = resolve_frames(doc, &opts.frames)?;
    let kind = match opts.layout {
        Some(PreviewLayout::Single) if frames.len() > 1 => {
            return Err(EngineError::invalid(format!(
                "layout \"single\" shows one frame but {} were selected; use \"strip\" or \"grid\"",
                frames.len()
            )))
        }
        Some(kind) => kind,
        None if frames.len() == 1 => PreviewLayout::Single,
        None => PreviewLayout::Grid,
    };
    let onion = opts.onion.unwrap_or_default();
    if onion.prev > MAX_ONION_FRAMES || onion.next > MAX_ONION_FRAMES {
        return Err(EngineError::invalid(format!(
            "onion prev and next must be 0..={MAX_ONION_FRAMES}, got {} and {}",
            onion.prev, onion.next
        )));
    }

    let clean = opts.style == PreviewStyle::Clean;
    let background = match &opts.background {
        Some(hex) => {
            let c = Rgba::from_hex(hex).map_err(|_| EngineError::invalid(format!("background must be a \"#rrggbb\" color, got {hex:?}")))?;
            Some(Rgba::new(c.r, c.g, c.b, 255))
        }
        None if clean => Some(Rgba::new(0x80, 0x80, 0x80, 255)),
        None => None,
    };
    let rulers = opts.rulers.unwrap_or(!clean);
    let rulers_at = |_: u8| rulers;
    let lay_at = |s: u8| layout(doc, frames.len(), kind, s as u32, opts.frame_labels, rulers_at(s));
    let default_dim = if clean { CLEAN_PREVIEW_DIM } else { DEFAULT_PREVIEW_DIM };

    let (scale, lay) = match opts.scale {
        Some(0) => return Err(EngineError::invalid("scale must be at least 1")),
        Some(s) => {
            let fits = |l: &Layout| l.width <= MAX_PREVIEW_DIM as u64 && l.height <= MAX_PREVIEW_DIM as u64;
            let most = s.min(MAX_PREVIEW_SCALE.into()) as u8;
            match (1..=most).rev().map(|s| (s, lay_at(s))).find(|(_, l)| fits(l)) {
                Some(found) => found,
                None => {
                    let least = lay_at(1);
                    return Err(too_large(least.width, least.height, "render fewer frames or use the grid layout"));
                }
            }
        }
        None => {
            let fits = |l: &Layout, max: u32| l.width <= max as u64 && l.height <= max as u64;
            let chosen = (1..=MAX_PREVIEW_SCALE)
                .rev()
                .map(|s| (s, lay_at(s)))
                .find(|(s, l)| {
                    // A clean preview is for judging the art, so each frame gets the room.
                    let roomy = if clean {
                        l.cell_w <= default_dim && l.cell_h <= default_dim && fits(l, 2 * DEFAULT_PREVIEW_DIM)
                    } else {
                        fits(l, default_dim)
                    };
                    *s == 1 || roomy
                });
            let (s, lay) = chosen.ok_or_else(|| EngineError::internal("no preview scale considered"))?;
            if !fits(&lay, MAX_PREVIEW_DIM) {
                return Err(too_large(lay.width, lay.height, "render fewer frames or use the grid layout"));
            }
            (s, lay)
        }
    };
    let grid = scale >= 2 && opts.grid.unwrap_or(!clean && scale >= 4);

    let vdoc = visibility_doc(doc, opts)?;
    let vdoc: &Document = &vdoc;
    let mut out = CanvasBuffer::new(lay.width as u32, lay.height as u32)?;
    let s = scale as u32;
    let outer_w = lay.ruler_w + lay.cell_w;
    let pitch_x = outer_w + lay.sep;
    let pitch_y = lay.band + lay.ruler_h + lay.cell_h + lay.sep;

    if lay.sep > 0 {
        for col in 1..lay.cols {
            let x = (col * pitch_x - 1) as i32;
            for y in 0..out.height() as i32 {
                out.set_pixel(x, y, SEPARATOR_COLOR);
            }
        }
        let rows = (frames.len() as u32).div_ceil(lay.cols);
        for row in 1..rows {
            let y = (row * pitch_y - 1) as i32;
            for x in 0..out.width() as i32 {
                out.set_pixel(x, y, SEPARATOR_COLOR);
            }
        }
    }

    for (i, &frame) in frames.iter().enumerate() {
        let i = i as u32;
        let cell_x = (i % lay.cols) * pitch_x;
        let oy = (i / lay.cols) * pitch_y;
        if lay.band > 0 {
            fill_rect(&mut out, cell_x, oy, outer_w, lay.band, LABEL_BACKGROUND);
            draw_number(&mut out, frame, cell_x, oy, outer_w, lay.label_scale);
        }
        let ox = cell_x + lay.ruler_w;
        let iy = oy + lay.band + lay.ruler_h;
        if rulers {
            draw_rulers(&mut out, doc, &lay, cell_x, oy + lay.band, s);
        }
        if let Some(color) = background {
            fill_rect(&mut out, ox, iy, lay.cell_w, lay.cell_h, color);
        } else if opts.checkerboard {
            draw_checkerboard(&mut out, ox, iy, lay.cell_w, lay.cell_h, s);
        }
        // Farthest ghosts first so nearer ones land on top, then the frame itself. Each composite
        // is dropped before the next is made.
        for step in (1..=onion.prev as usize).rev() {
            if let Some(f) = frame.checked_sub(step) {
                let ghost = vdoc.composite_frame(f, false);
                blit_scaled(&mut out, &ghost, ox, iy, s, Some(ONION_PREV_TINT), ONION_ALPHA / step as u8);
            }
        }
        for step in (1..=onion.next as usize).rev() {
            let f = frame + step;
            if f < vdoc.frame_count() {
                let ghost = vdoc.composite_frame(f, false);
                blit_scaled(&mut out, &ghost, ox, iy, s, Some(ONION_NEXT_TINT), ONION_ALPHA / step as u8);
            }
        }
        let composite = vdoc.composite_frame(frame, false);
        blit_scaled(&mut out, &composite, ox, iy, s, None, 255);
        drop(composite);
        if grid {
            draw_grid(&mut out, ox, iy, lay.cell_w, lay.cell_h, s);
        }
    }

    let png = encode_png_compact(&out)?;
    Ok(RenderedImage {
        png,
        width: out.width(),
        height: out.height(),
        scale,
        frames,
        rulers,
        reduced_from: opts.scale.filter(|&asked| asked != u32::from(scale)),
    })
}

fn fill_rect(out: &mut CanvasBuffer, x0: u32, y0: u32, w: u32, h: u32, color: Rgba) {
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            out.set_pixel(x as i32, y as i32, color);
        }
    }
}

/// Checkerboard squares of `scale / 2` output pixels from scale 4 up (so a transparent sprite
/// pixel never looks like one solid gray pixel), else 4 output pixels. Light square first.
fn draw_checkerboard(out: &mut CanvasBuffer, x0: u32, y0: u32, w: u32, h: u32, scale: u32) {
    let size = if scale >= 4 { scale / 2 } else { 4 };
    for y in 0..h {
        for x in 0..w {
            let color = if (x / size + y / size) % 2 == 0 { CHECKER_LIGHT } else { CHECKER_DARK };
            out.set_pixel((x0 + x) as i32, (y0 + y) as i32, color);
        }
    }
}

/// Draws `src` into `out` at `(x0, y0)`, each pixel as a `scale` x `scale` block, with normal
/// blending at `opacity`. A tint mixes each color 50% with the tint color first.
fn blit_scaled(out: &mut CanvasBuffer, src: &CanvasBuffer, x0: u32, y0: u32, scale: u32, tint: Option<Rgba>, opacity: u8) {
    for sy in 0..src.height() {
        for sx in 0..src.width() {
            let mut px = src.get_pixel(sx as i32, sy as i32);
            if px.a == 0 {
                continue;
            }
            if let Some(t) = tint {
                let mix = |c: u8, t: u8| ((c as u16 + t as u16) / 2) as u8;
                px = Rgba::new(mix(px.r, t.r), mix(px.g, t.g), mix(px.b, t.b), px.a);
            }
            let bx = x0 + sx * scale;
            let by = y0 + sy * scale;
            for y in by..by + scale {
                for x in bx..bx + scale {
                    let cur = out.get_pixel(x as i32, y as i32);
                    out.set_pixel(x as i32, y as i32, blend_pixel(cur, px, BlendMode::Normal, opacity));
                }
            }
        }
    }
}

/// Grid lines on the first row and column of every sprite pixel except the frame's first.
fn draw_grid(out: &mut CanvasBuffer, x0: u32, y0: u32, w: u32, h: u32, scale: u32) {
    for y in 0..h {
        let row_line = y > 0 && y % scale == 0;
        for x in 0..w {
            if row_line || (x > 0 && x % scale == 0) {
                let (px, py) = ((x0 + x) as i32, (y0 + y) as i32);
                let cur = out.get_pixel(px, py);
                out.set_pixel(px, py, blend_pixel(cur, GRID_COLOR, BlendMode::Normal, 255));
            }
        }
    }
}

/// 3x5 digit glyphs, one row per byte, high bit of the low three on the left.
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

/// Rulers for the frame whose ruler corner is at `(x0, y0)`: a dark margin above and left of the
/// frame, with a tick at the center of every `ruler_step`th sprite pixel and its coordinate.
fn draw_rulers(out: &mut CanvasBuffer, doc: &Document, lay: &Layout, x0: u32, y0: u32, scale: u32) {
    fill_rect(out, x0, y0, lay.ruler_w + lay.cell_w, lay.ruler_h, LABEL_BACKGROUND);
    fill_rect(out, x0, y0 + lay.ruler_h, lay.ruler_w, lay.cell_h, LABEL_BACKGROUND);
    let (ix, iy) = ((x0 + lay.ruler_w) as i32, (y0 + lay.ruler_h) as i32);
    for n in (0..doc.width()).step_by(lay.ruler_step as usize) {
        let cx = ix + (n * scale + scale / 2) as i32;
        out.set_pixel(cx, iy - 1, LABEL_COLOR);
        out.set_pixel(cx, iy - 2, LABEL_COLOR);
        let w = (digits(n) * 4 - 1) as i32;
        draw_digits(out, n, (cx - w / 2).max(x0 as i32 + 1), y0 as i32 + 1);
    }
    for n in (0..doc.height()).step_by(lay.ruler_step as usize) {
        let cy = iy + (n * scale + scale / 2) as i32;
        out.set_pixel(ix - 1, cy, LABEL_COLOR);
        out.set_pixel(ix - 2, cy, LABEL_COLOR);
        let w = (digits(n) * 4 - 1) as i32;
        draw_digits(out, n, ix - 3 - w, (cy - 2).max(y0 as i32 + 1));
    }
}

/// Writes `number` with its top-left corner at `(x, y)`, one output pixel per glyph pixel.
fn draw_digits(out: &mut CanvasBuffer, number: u32, x: i32, y: i32) {
    for (i, ch) in number.to_string().bytes().enumerate() {
        let glyph = &DIGITS[(ch - b'0') as usize];
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..3 {
                if bits & (0b100 >> col) != 0 {
                    out.set_pixel(x + i as i32 * 4 + col, y + row as i32, LABEL_COLOR);
                }
            }
        }
    }
}

/// Writes `number` in the band at `(x0, y0)`, `label_scale` px per glyph pixel, inset by one
/// glyph pixel and clipped to the cell width.
fn draw_number(out: &mut CanvasBuffer, number: usize, x0: u32, y0: u32, cell_w: u32, ls: u32) {
    let text = number.to_string();
    for (i, ch) in text.bytes().enumerate() {
        let glyph = &DIGITS[(ch - b'0') as usize];
        let gx = x0 + ls + i as u32 * 4 * ls;
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..3u32 {
                if bits & (0b100 >> col) == 0 {
                    continue;
                }
                let px = gx + col * ls;
                let py = y0 + ls + row as u32 * ls;
                for y in py..py + ls {
                    for x in px..px + ls {
                        if x < x0 + cell_w {
                            out.set_pixel(x as i32, y as i32, LABEL_COLOR);
                        }
                    }
                }
            }
        }
    }
}
