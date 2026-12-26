//! What a batch changed, and checks for common pixel art problems.
//!
//! A calling model cannot count pixels in a preview image, so every edit reports in words what
//! it changed (`EditReport`), and `read` can check the whole sprite (`LintReport`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sprite_core::{
    canvas::CanvasBuffer,
    color::Rgba,
    document::{CelData, ColorMode, Document, LayerId, LayerKind},
};
use std::{
    collections::{BTreeSet, HashSet},
    sync::Arc,
};

/// Most cel changes listed in one report.
const MAX_CHANGES: usize = 12;
/// Most example colors or pixels listed.
const MAX_EXAMPLES: usize = 6;
/// Most frames a lint looks at.
pub const MAX_LINT_FRAMES: usize = 64;
/// Squared OKLab distance under which two colors look the same.
const SAME_COLOR_DISTANCE_SQ: f32 = 0.000_4;

/// One cel a batch changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CelChange {
    /// Layer id.
    pub layer: LayerId,
    /// Layer name.
    pub layer_name: String,
    /// Frame index.
    pub frame: usize,
    /// Number of pixels whose color changed.
    pub pixels_changed: u64,
    /// Bounding box of the changed pixels as `[x, y, w, h]` in canvas pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<[i32; 4]>,
}

/// What a batch did to the sprite's pixels.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct EditReport {
    /// The cels whose pixels changed, at most 12.
    pub changes: Vec<CelChange>,
    /// Changed cels left out of `changes`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more_changes: usize,
    /// Distinct colors in the changed cels.
    pub colors: usize,
    /// Colors in the changed cels that are not in the palette, as `#rrggbb` (at most 6 listed).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub off_palette: Vec<String>,
    /// How many colors in the changed cels are not in the palette.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub off_palette_count: usize,
    /// Pixels the palette lock recolored to the nearest palette color.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub snapped_pixels: u64,
    /// Things worth a second look, in plain words: off-palette colors, a cel mostly overwritten,
    /// stray single pixels, a selection left active.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

/// A pixel position in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FramePixel {
    /// Frame index.
    pub frame: usize,
    /// Canvas x.
    pub x: i32,
    /// Canvas y.
    pub y: i32,
}

/// Checks of the whole sprite as it renders (visible layers merged, up to 64 frames).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct LintReport {
    /// Frames checked (the first 64).
    pub frames_checked: usize,
    /// Distinct opaque colors in the checked frames.
    pub colors: usize,
    /// Colors that are not in the palette, as `#rrggbb` (at most 16 listed).
    pub off_palette: Vec<String>,
    /// How many colors are not in the palette.
    pub off_palette_count: usize,
    /// Pairs of different colors that look the same (at most 8 listed): merge them with
    /// `replace_color`.
    pub near_duplicate_colors: Vec<[String; 2]>,
    /// Opaque pixels with no opaque neighbor (at most 16 listed): often strays.
    pub isolated_pixels: Vec<FramePixel>,
    /// How many isolated pixels there are.
    pub isolated_pixel_count: usize,
    /// Pixels that are partly transparent. Pixel art usually has none; they come from blurs,
    /// smooth rotation, or imported images.
    pub partial_alpha_pixels: u64,
    /// Single pixels that stick out of, or are missing from, an otherwise straight edge of the
    /// silhouette (at most 16 listed): the usual cause of a jagged outline.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edge_bumps: Vec<FramePixel>,
    /// How many such bumps and notches there are.
    #[serde(default)]
    pub edge_bump_count: usize,
    /// Top-left pixels of places where three or more bands of different colors line up exactly,
    /// one under or beside the other (at most 16 listed): shading that follows an edge in
    /// parallel stripes looks flat ("banding").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub banding: Vec<FramePixel>,
    /// How many such stacks of bands there are.
    #[serde(default)]
    pub banding_count: usize,
    /// Transparent pixels completely surrounded on all four cardinal sides by opaque pixels
    /// (at most 16 listed): often unintentional pinholes between shapes or layers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinholes: Vec<FramePixel>,
    /// How many such interior transparent pinholes there are.
    #[serde(default)]
    pub pinhole_count: usize,
    /// The findings in plain words, with what to do about each. Empty when nothing was found.
    pub notes: Vec<String>,
}

/// Transparent pixels surrounded on all four cardinal sides by opaque pixels.
fn pinholes(buf: &CanvasBuffer, mut each: impl FnMut(i32, i32)) {
    let (w, h) = (buf.width() as i32, buf.height() as i32);
    if w < 3 || h < 3 {
        return;
    }
    let raw = buf.raw_rgba();
    let solid = |x: i32, y: i32| raw[(y as usize * w as usize + x as usize) * 4 + 3] != 0;
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            if !solid(x, y) && solid(x - 1, y) && solid(x + 1, y) && solid(x, y - 1) && solid(x, y + 1) {
                each(x, y);
            }
        }
    }
}

/// Single-pixel bumps on, and notches in, straight edges of the silhouette of `buf`. A bump is an
/// opaque pixel alone on its row (or column) sitting on an edge at least five pixels long; a
/// notch is the same shape cut out of the edge.
fn edge_bumps(buf: &CanvasBuffer, mut each: impl FnMut(i32, i32)) {
    let (w, h) = (buf.width() as i32, buf.height() as i32);
    let raw = buf.raw_rgba();
    let solid = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h && raw[(y as usize * w as usize + x as usize) * 4 + 3] != 0;
    for y in 0..h {
        for x in 0..w {
            let here = solid(x, y);
            // (nx, ny) points out of the shape; (tx, ty) runs along the edge.
            let found = [(0, -1), (0, 1), (-1, 0), (1, 0)].into_iter().any(|(nx, ny)| {
                let (tx, ty) = (ny, nx);
                let at = |along: i32, out: i32| solid(x + tx * along + nx * out, y + ty * along + ny * out);
                if here {
                    // A bump: clear beside and beyond it, a straight edge under it.
                    !at(-1, 0) && !at(1, 0) && !at(0, 1) && (-2..=2).all(|a| at(a, -1))
                } else {
                    // A notch: the edge continues on both sides and below, clear above.
                    (-2..=2).all(|a| a == 0 || at(a, 0)) && at(0, -1) && (-1..=1).all(|a| !at(a, 1))
                }
            });
            if found {
                each(x, y);
            }
        }
    }
}

/// Places in `buf` where at least three runs of different colors, each 3 to 24 pixels long, sit
/// exactly one under the other with the same start and end (and the same for columns).
fn banding(buf: &CanvasBuffer, mut each: impl FnMut(i32, i32)) {
    let (w, h) = (buf.width() as i32, buf.height() as i32);
    for vertical in [false, true] {
        let (lines, len) = if vertical { (w, h) } else { (h, w) };
        let px = |line: i32, at: i32| if vertical { buf.get_pixel(line, at) } else { buf.get_pixel(at, line) };
        // The run of one color on `line` that starts at `start`, as its last position and color.
        let run = |line: i32, start: i32| -> Option<(i32, Rgba)> {
            let color = px(line, start);
            if color.a == 0 || (start > 0 && px(line, start - 1) == color) {
                return None;
            }
            let mut end = start;
            while end + 1 < len && px(line, end + 1) == color {
                end += 1;
            }
            Some((end, color))
        };
        for line in 0..lines - 2 {
            for start in 0..len {
                let Some((end, first)) = run(line, start) else {
                    continue;
                };
                if !(3..=24).contains(&(end - start + 1)) {
                    continue;
                }
                // Only the top of a stack counts, so a tall stack is reported once.
                if line > 0 && run(line - 1, start).is_some_and(|(e, c)| e == end && c != first) {
                    continue;
                }
                let (mut depth, mut last) = (1, first);
                while line + depth < lines {
                    match run(line + depth, start) {
                        Some((e, c)) if e == end && c != last => {
                            depth += 1;
                            last = c;
                        }
                        _ => break,
                    }
                }
                if depth >= 3 {
                    if vertical {
                        each(line, start);
                    } else {
                        each(start, line);
                    }
                }
            }
        }
    }
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn palette_set(doc: &Document) -> HashSet<[u8; 3]> {
    doc.palette.colors().iter().filter(|c| c.a != 0).map(|c| [c.r, c.g, c.b]).collect()
}

/// Opaque pixels of `buf` whose eight neighbors are all transparent, as buffer coordinates.
fn isolated(buf: &CanvasBuffer, mut each: impl FnMut(i32, i32)) {
    let (w, h) = (buf.width() as i32, buf.height() as i32);
    let raw = buf.raw_rgba();
    let alpha = |x: i32, y: i32| -> u8 {
        if x < 0 || y < 0 || x >= w || y >= h {
            0
        } else {
            raw[(y as usize * w as usize + x as usize) * 4 + 3]
        }
    };
    for y in 0..h {
        for x in 0..w {
            if alpha(x, y) == 0 {
                continue;
            }
            let alone = (-1..=1).all(|dy| (-1..=1).all(|dx| (dx == 0 && dy == 0) || alpha(x + dx, y + dy) == 0));
            if alone {
                each(x, y);
            }
        }
    }
}

fn image_at(doc: &Document, layer: LayerId, frame: usize) -> Option<(&Arc<CanvasBuffer>, (i32, i32))> {
    let cel = doc.layer(layer)?.cels.get(frame)?;
    match &cel.data {
        CelData::Image(a) => Some((a, (cel.x, cel.y))),
        _ => None,
    }
}

/// Notes about single operations of a batch, read off the sprite after it: text that ran past
/// the canvas, and drawing on a cel whose offset leaves part of the canvas out of reach.
pub(crate) fn op_notes(doc: &Document, ops: &[crate::ops::Op]) -> Vec<String> {
    use crate::ops::{FontSpec, Op};
    let mut notes = Vec::new();
    let (w, h) = (i64::from(doc.width()), i64::from(doc.height()));
    let mut offset_noted = false;
    let repalettes = ops.iter().any(|op| matches!(op, Op::SetPalette { .. } | Op::SetPaletteColor { .. } | Op::QuantizePalette { .. }));
    if repalettes && doc.color_mode == ColorMode::Rgba && !doc.palette_lock {
        let off = lint(doc).off_palette_count;
        if off > 0 {
            notes.push(format!(
                "The palette changed, but pixels keep their colors in an rgba sprite: {off} color{} in the sprite {} not in the palette now. Run snap_to_palette to move the art onto it.",
                if off == 1 { "" } else { "s" },
                if off == 1 { "is" } else { "are" }
            ));
        }
    }
    for op in ops {
        if let Op::Text { x, y, text, font, spacing, .. } = op {
            let (cell_w, cell_h) = crate::font::cell(*font);
            let glyph_h = match font {
                FontSpec::Standard => 7,
                FontSpec::Tiny => 5,
            };
            let gap = i64::from(spacing.unwrap_or(1));
            let lines: Vec<&str> = text.split('\n').collect();
            let longest = lines.iter().map(|l| l.chars().filter(|c| *c != '\r').count() as i64).max().unwrap_or(0);
            if longest == 0 {
                continue;
            }
            let tw = longest * (i64::from(cell_w) + gap) - gap;
            let th = (lines.len() as i64 - 1) * (i64::from(cell_h) + 1) + glyph_h;
            let (x, y) = (i64::from(*x), i64::from(*y));
            if x < 0 || y < 0 || x + tw > w || y + th > h {
                notes.push(format!(
                    "The text at ({x}, {y}) is {tw}x{th} px and runs past the {w}x{h} canvas, so part of it was cut off. Move it, shorten it, break the line with \\n, or use font \"3x5\"."
                ));
            }
        }
        let draws = matches!(op.name(), "pixels" | "pixels_grid" | "line" | "rect" | "ellipse" | "polygon" | "curve" | "fill" | "gradient" | "text" | "erase");
        let (true, false, Some(target)) = (draws, offset_noted, op.target()) else {
            continue;
        };
        let (Ok(layer), Ok(frame)) = (crate::refs::resolve_layer(doc, &target.layer), crate::refs::resolve_frame(doc, target.frame)) else {
            continue;
        };
        let Some(l) = doc.layer(layer) else {
            continue;
        };
        let Some(cel) = l.cels.get(frame) else {
            continue;
        };
        if (cel.x, cel.y) != (0, 0) {
            offset_noted = true;
            notes.push(format!(
                "Layer '{}' frame {frame} is offset by ({}, {}), and its image has pixels off the canvas or is shared with linked frames, so the part of the canvas it moved away from cannot be drawn on: anything drawn there was dropped. Draw that part on a new layer, or move the cel back with set_cel x: 0, y: 0.",
                l.name, cel.x, cel.y
            ));
        }
    }
    notes
}

/// What kind of batch a report is for, which decides the notes worth making.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ReportHints {
    /// The batch only drew, so existing art covered by it may be a mistake.
    pub overwrites: bool,
    /// Single pixels with no neighbors are worth mentioning (not after `text`, whose dots are meant).
    pub strays: bool,
    /// The batch held a drawing operation, so changing nothing is worth mentioning.
    pub drew: bool,
    /// The batch ran `finish`, so art touching the canvas edge has its outline cut off there.
    pub finished: bool,
}

/// Most frames composited to confirm stray pixels.
const MAX_STRAY_FRAMES: usize = 8;

/// Compares the sprite before and after a batch.
pub(crate) fn edit_report(before: &Document, after: &Document, lock: &crate::apply::palette::LockOutcome, hints: ReportHints) -> EditReport {
    let old: HashSet<*const CanvasBuffer> = before
        .layers()
        .iter()
        .flat_map(|l| l.cels.iter())
        .filter_map(|c| match &c.data {
            CelData::Image(a) => Some(Arc::as_ptr(a)),
            _ => None,
        })
        .collect();
    let mut report = EditReport { snapped_pixels: lock.pixels, ..EditReport::default() };
    let mut colors: HashSet<[u8; 3]> = HashSet::new();
    // Changed pixels with no neighbor in their own cel, as (frame, x, y) on the canvas.
    let mut lonely: Vec<(usize, i32, i32)> = Vec::new();
    // Cels a drawing covered: (layer name, frame, pixels replaced, pixels there before).
    let mut covered: Vec<(String, usize, u64, u64)> = Vec::new();
    let mut seen: HashSet<*const CanvasBuffer> = HashSet::new();
    let mut total_changes = 0usize;

    for layer in after.layers() {
        if layer.kind != LayerKind::Image {
            continue;
        }
        for (frame, cel) in layer.cels.iter().enumerate() {
            let prior = image_at(before, layer.id, frame);
            let (changed, bounds, replaced, prior_opaque) = match &cel.data {
                CelData::Image(buf) if old.contains(&Arc::as_ptr(buf)) => {
                    // The same image: only a move of the cel changes what the frame shows.
                    if prior.is_none_or(|(b, off)| Arc::ptr_eq(b, buf) && off == (cel.x, cel.y)) {
                        continue;
                    }
                    let w = buf.width() as usize;
                    let mut n = 0u64;
                    let mut bb: Option<(i32, i32, i32, i32)> = None;
                    for (i, px) in buf.raw_rgba().chunks_exact(4).enumerate() {
                        if px[3] != 0 {
                            n += 1;
                            grow(&mut bb, (i % w) as i32 + cel.x, (i / w) as i32 + cel.y);
                        }
                    }
                    (n, bb, 0, 0)
                }
                CelData::Image(buf) => {
                    let fresh = seen.insert(Arc::as_ptr(buf));
                    let (w, raw) = (buf.width() as usize, buf.raw_rgba());
                    // The pixel the frame showed at the same canvas position before, wherever
                    // the earlier image sat.
                    let was = |i: usize| -> Option<[u8; 4]> {
                        let (b, off) = prior?;
                        let x = (i % w) as i64 + i64::from(cel.x) - i64::from(off.0);
                        let y = (i / w) as i64 + i64::from(cel.y) - i64::from(off.1);
                        if x < 0 || y < 0 || x >= i64::from(b.width()) || y >= i64::from(b.height()) {
                            return Some([0; 4]);
                        }
                        let at = (y as usize * b.width() as usize + x as usize) * 4;
                        b.raw_rgba()[at..at + 4].try_into().ok()
                    };
                    let differs = |i: usize| match was(i) {
                        Some(p) => (p[3] != 0 || raw[i * 4 + 3] != 0) && p[..] != raw[i * 4..i * 4 + 4],
                        None => raw[i * 4 + 3] != 0,
                    };
                    let mut n = 0u64;
                    let mut replaced = 0u64;
                    let mut prior_opaque = 0u64;
                    let mut bb: Option<(i32, i32, i32, i32)> = None;
                    for (i, px) in raw.chunks_exact(4).enumerate() {
                        let was_opaque = was(i).is_some_and(|p| p[3] != 0);
                        prior_opaque += u64::from(was_opaque);
                        if differs(i) {
                            n += 1;
                            replaced += u64::from(was_opaque);
                            grow(&mut bb, (i % w) as i32 + cel.x, (i / w) as i32 + cel.y);
                        }
                        if fresh && px[3] != 0 {
                            colors.insert([px[0], px[1], px[2]]);
                        }
                    }
                    if fresh && hints.strays {
                        isolated(buf, |x, y| {
                            if lonely.len() < 4096 && differs(y as usize * w + x as usize) {
                                lonely.push((frame, x + cel.x, y + cel.y));
                            }
                        });
                    }
                    (n, bb, replaced, prior_opaque)
                }
                CelData::Empty => match prior {
                    // A cel that was emptied.
                    Some((b, _)) => {
                        let n = b.raw_rgba().chunks_exact(4).filter(|p| p[3] != 0).count() as u64;
                        (n, None, n, n)
                    }
                    None => continue,
                },
                _ => continue,
            };
            if changed == 0 {
                continue;
            }
            total_changes += 1;
            if prior_opaque >= 16 && replaced * 2 > prior_opaque {
                covered.push((layer.name.clone(), frame, replaced, prior_opaque));
            }
            if report.changes.len() < MAX_CHANGES {
                report.changes.push(CelChange {
                    layer: layer.id,
                    layer_name: layer.name.clone(),
                    frame,
                    pixels_changed: changed,
                    bounds: bounds.map(|(x0, y0, x1, y1)| [x0, y0, x1 - x0 + 1, y1 - y0 + 1]),
                });
            }
        }
    }
    report.more_changes = total_changes - report.changes.len();
    report.colors = colors.len();

    if hints.drew && total_changes == 0 {
        report.notes.push(format!(
            "Nothing was drawn. Every pixel was outside the {}x{} canvas (x 0..={}, y 0..={}), outside the selection, or already that color.",
            after.width(),
            after.height(),
            after.width() - 1,
            after.height() - 1
        ));
    }
    if let (true, Some((name, frame, replaced, prior))) = (hints.overwrites, covered.first()) {
        let more = if covered.len() > 1 { format!(" The same goes for {} more cels.", covered.len() - 1) } else { String::new() };
        report.notes.push(format!(
            "Layer '{name}' frame {frame}: {replaced} of its {prior} existing pixels were drawn over.{more} If that was not intended, undo and draw on a new layer."
        ));
    }
    if after.color_mode == ColorMode::Rgba && !crate::session::palette_unset(after) {
        let palette = palette_set(after);
        let off: BTreeSet<[u8; 3]> = colors.iter().filter(|c| !palette.contains(*c)).copied().collect();
        report.off_palette_count = off.len();
        report.off_palette = off.iter().take(MAX_EXAMPLES).map(|c| hex(*c)).collect();
        if !off.is_empty() {
            report.notes.push(format!(
                "{} color{} in the edited cels {} not in the palette ({}{}). Draw with palette colors, run snap_to_palette, or turn on set_palette_lock; add_ramp or set_palette_color adds a color you do want.",
                off.len(),
                if off.len() == 1 { "" } else { "s" },
                if off.len() == 1 { "is" } else { "are" },
                report.off_palette.join(", "),
                if off.len() > MAX_EXAMPLES { ", ..." } else { "" },
            ));
        }
    }
    if lock.pixels > 0 {
        let list: Vec<String> = lock.examples.iter().map(|(from, to)| format!("{from} became {to}")).collect();
        report.notes.push(format!(
            "{} recolored {} pixel{} to the nearest palette color ({}).",
            if lock.indexed { "Indexed mode keeps every pixel a palette entry, so it" } else { "The palette lock" },
            lock.pixels,
            if lock.pixels == 1 { "" } else { "s" },
            list.join(", ")
        ));
    }
    // A pixel alone in its cel may still touch art on another layer, so check the rendered frame.
    let mut strays: Vec<(usize, i32, i32)> = Vec::new();
    let mut frames: Vec<usize> = lonely.iter().map(|p| p.0).collect();
    frames.dedup();
    frames.sort_unstable();
    frames.dedup();
    for frame in frames.into_iter().take(MAX_STRAY_FRAMES) {
        let canvas = after.composite_frame(frame, false);
        let (w, h) = (canvas.width() as i32, canvas.height() as i32);
        let opaque = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h && canvas.get_pixel(x, y).a != 0;
        for &(f, x, y) in lonely.iter().filter(|p| p.0 == frame) {
            let alone = (-1..=1).all(|dy| (-1..=1).all(|dx| (dx == 0 && dy == 0) || !opaque(x + dx, y + dy)));
            if alone && opaque(x, y) {
                strays.push((f, x, y));
            }
        }
    }
    if !strays.is_empty() {
        let list: Vec<String> = strays.iter().take(MAX_EXAMPLES).map(|(f, x, y)| format!("[{x}, {y}] frame {f}")).collect();
        report.notes.push(format!(
            "{} pixel{} drawn in this batch touch{} nothing else in the frame (at {}{}). Fine for sparkles or stars; otherwise erase or connect them.",
            strays.len(),
            if strays.len() == 1 { "" } else { "s" },
            if strays.len() == 1 { "es" } else { "" },
            list.join(", "),
            if strays.len() > MAX_EXAMPLES { ", ..." } else { "" },
        ));
    }
    if hints.finished {
        let mut sides: BTreeSet<&str> = BTreeSet::new();
        for frame in 0..after.frame_count().min(MAX_STRAY_FRAMES) {
            let canvas = after.composite_frame(frame, false);
            let (w, h) = (canvas.width() as i32, canvas.height() as i32);
            let opaque = |x: i32, y: i32| canvas.get_pixel(x, y).a != 0;
            if (0..h).any(|y| opaque(0, y)) { sides.insert("left"); }
            if (0..h).any(|y| opaque(w - 1, y)) { sides.insert("right"); }
            if (0..w).any(|x| opaque(x, 0)) { sides.insert("top"); }
            if (0..w).any(|x| opaque(x, h - 1)) { sides.insert("bottom"); }
        }
        if !sides.is_empty() {
            let list: Vec<&str> = sides.into_iter().collect();
            report.notes.push(format!(
                "The art touches the {} edge of the canvas, so its outline is cut off there. Unless the sprite is meant to run off the edge, undo and redraw it 1 px further in (or smaller) before finish.",
                list.join(", ")
            ));
        }
    }
    if let Some((x, y, w, h)) = after.selection().and_then(|m| m.bounds()) {
        report.notes.push(format!(
            "A selection is active ({w}x{h} at {x},{y}): drawing, effects, and transforms only touch selected pixels until you deselect."
        ));
    }
    report
}

fn grow(bb: &mut Option<(i32, i32, i32, i32)>, x: i32, y: i32) {
    *bb = Some(match *bb {
        None => (x, y, x, y),
        Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
    });
}

/// Checks the sprite as it renders.
pub(crate) fn lint(doc: &Document) -> LintReport {
    let frames = doc.frame_count().min(MAX_LINT_FRAMES);
    let mut colors: HashSet<[u8; 3]> = HashSet::new();
    let mut report = LintReport { frames_checked: frames, ..LintReport::default() };
    for frame in 0..frames {
        let canvas = doc.composite_frame(frame, false);
        for px in canvas.raw_rgba().chunks_exact(4) {
            if px[3] == 0 {
                continue;
            }
            if px[3] != 255 {
                report.partial_alpha_pixels += 1;
            }
            colors.insert([px[0], px[1], px[2]]);
        }
        isolated(&canvas, |x, y| {
            report.isolated_pixel_count += 1;
            if report.isolated_pixels.len() < 16 {
                report.isolated_pixels.push(FramePixel { frame, x, y });
            }
        });
        edge_bumps(&canvas, |x, y| {
            report.edge_bump_count += 1;
            if report.edge_bumps.len() < 16 {
                report.edge_bumps.push(FramePixel { frame, x, y });
            }
        });
        pinholes(&canvas, |x, y| {
            report.pinhole_count += 1;
            if report.pinholes.len() < 16 {
                report.pinholes.push(FramePixel { frame, x, y });
            }
        });
        // A frame with no transparency (a filled background) has no silhouette, so each layer
        // that is not itself filled is checked on its own.
        if canvas.raw_rgba().chunks_exact(4).all(|px| px[3] != 0) {
            for layer in doc.layers() {
                if layer.kind != LayerKind::Image || !doc.is_layer_effectively_visible(layer.id) {
                    continue;
                }
                let (Ok(Some(buf)), Some(cel)) = (doc.cel_image_buffer(layer.id, frame), doc.cel(layer.id, frame)) else {
                    continue;
                };
                if buf.raw_rgba().chunks_exact(4).all(|px| px[3] != 0) {
                    continue;
                }
                let (dx, dy) = (cel.x, cel.y);
                isolated(buf, |x, y| {
                    report.isolated_pixel_count += 1;
                    if report.isolated_pixels.len() < 16 {
                        report.isolated_pixels.push(FramePixel { frame, x: x + dx, y: y + dy });
                    }
                });
                edge_bumps(buf, |x, y| {
                    report.edge_bump_count += 1;
                    if report.edge_bumps.len() < 16 {
                        report.edge_bumps.push(FramePixel { frame, x: x + dx, y: y + dy });
                    }
                });
            }
        }
        banding(&canvas, |x, y| {
            report.banding_count += 1;
            if report.banding.len() < 16 {
                report.banding.push(FramePixel { frame, x, y });
            }
        });
    }
    report.colors = colors.len();
    // Only RGBA sprites with a palette can leave it: indexed pixels are palette entries and
    // grayscale sprites do not draw from one.
    let palette = palette_set(doc);
    let rgba = doc.color_mode == ColorMode::Rgba && !crate::session::palette_unset(doc);
    let off: BTreeSet<[u8; 3]> = colors.iter().filter(|c| rgba && !palette.contains(*c)).copied().collect();
    report.off_palette_count = off.len();
    report.off_palette = off.iter().take(16).map(|c| hex(*c)).collect();

    let sorted: Vec<[u8; 3]> = colors.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
    if sorted.len() <= 512 {
        let labs: Vec<[f32; 3]> = sorted.iter().map(|c| Rgba::new(c[0], c[1], c[2], 255).to_oklab()).collect();
        'pairs: for i in 0..sorted.len() {
            for j in i + 1..sorted.len() {
                let d = (labs[i][0] - labs[j][0]).powi(2) + (labs[i][1] - labs[j][1]).powi(2) + (labs[i][2] - labs[j][2]).powi(2);
                if d < SAME_COLOR_DISTANCE_SQ {
                    report.near_duplicate_colors.push([hex(sorted[i]), hex(sorted[j])]);
                    if report.near_duplicate_colors.len() >= 8 {
                        break 'pairs;
                    }
                }
            }
        }
    }

    if report.off_palette_count > 0 {
        report.notes.push(format!(
            "{} of {} colors are not in the palette. snap_to_palette recolors them to the nearest palette color; quantize_palette instead rebuilds the palette from the sprite.",
            report.off_palette_count, report.colors
        ));
    }
    if !report.near_duplicate_colors.is_empty() {
        report.notes.push("Some colors are so close they look the same; merge each pair with replace_color so shading reads as deliberate steps.".into());
    }
    if report.isolated_pixel_count > 0 {
        report.notes.push(format!(
            "{} isolated pixel{} with no opaque neighbors. Erase strays, or connect them to a shape.",
            report.isolated_pixel_count,
            if report.isolated_pixel_count == 1 { "" } else { "s" }
        ));
    }
    if report.edge_bump_count > 0 {
        report.notes.push(format!(
            "{} single-pixel bump{} or notch{} on straight edges of the silhouette (edge_bumps lists them). Unless they are details you meant, remove them so outlines read as clean lines and even steps.",
            report.edge_bump_count,
            if report.edge_bump_count == 1 { "" } else { "s" },
            if report.edge_bump_count == 1 { "" } else { "es" }
        ));
    }
    if report.banding_count > 0 {
        report.notes.push(format!(
            "{} place{} where three or more bands of color line up exactly (banding lists their top-left pixels). Shading that repeats an edge in parallel stripes looks flat; stagger where each shade starts and ends. Ignore this for stripes you meant, such as planks or flags.",
            report.banding_count,
            if report.banding_count == 1 { "" } else { "s" }
        ));
    }
    if report.pinhole_count > 0 {
        report.notes.push(format!(
            "{} transparent pinhole{} surrounded on all four sides by opaque pixels (pinholes lists them). Fill unintentional gaps, or ignore if meant.",
            report.pinhole_count,
            if report.pinhole_count == 1 { "" } else { "s" }
        ));
    }
    if report.partial_alpha_pixels > 0 {
        report.notes.push(format!(
            "{} partly transparent pixels. Pixel art edges are normally fully opaque or fully clear; redraw them, or avoid blur and smooth gradients to transparent.",
            report.partial_alpha_pixels
        ));
    }
    if report.colors > 32 {
        report.notes.push(format!(
            "{} colors is a lot for pixel art; quantize_palette with max_colors 16 or 32 usually reads cleaner.",
            report.colors
        ));
    }
    report
}
