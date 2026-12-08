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
    /// The findings in plain words, with what to do about each. Empty when nothing was found.
    pub notes: Vec<String>,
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

/// What kind of batch a report is for, which decides the notes worth making.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ReportHints {
    /// The batch only drew, so existing art covered by it may be a mistake.
    pub overwrites: bool,
    /// Single pixels with no neighbors are worth mentioning (not after `text`, whose dots are meant).
    pub strays: bool,
    /// The batch held a drawing operation, so changing nothing is worth mentioning.
    pub drew: bool,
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
                    let aligned = prior.filter(|(b, off)| b.width() == buf.width() && b.height() == buf.height() && *off == (cel.x, cel.y));
                    let (w, raw) = (buf.width() as usize, buf.raw_rgba());
                    let was = |i: usize| aligned.map(|(b, _)| &b.raw_rgba()[i * 4..i * 4 + 4]);
                    let differs = |i: usize| match was(i) {
                        Some(p) => p != &raw[i * 4..i * 4 + 4],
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
    if after.color_mode == ColorMode::Rgba {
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
            "The palette lock recolored {} pixel{} to the nearest palette color ({}).",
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
    }
    report.colors = colors.len();
    // Only RGBA sprites can leave their palette: indexed pixels are palette entries and
    // grayscale sprites do not draw from one.
    let palette = palette_set(doc);
    let rgba = doc.color_mode == ColorMode::Rgba;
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
