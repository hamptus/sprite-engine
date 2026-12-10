//! Pixel effects (outline, color adjustments, filters) over one or more frames of a layer,
//! masked by the active selection.
//!
//! Work is bounded by the document: each distinct cel image is processed once (linked cels share
//! one image), with one temporary copy of a cel at a time.

use super::{cel_offset, draw::drawable, mask_in_buffer};
use crate::{
    error::EngineError,
    ops::{ConvolvePreset, FinishOutline, LightSpec, Op, OutlineMatrixSpec, OutlinePlace, ShadeBy},
    refs::{resolve_color, resolve_frames, FrameSel, LayerRef, Target},
};
use sprite_core::{
    canvas::CanvasBuffer,
    color::Rgba,
    document::{Document, LayerId},
    fx::{apply_fx, ConvolutionPreset, OutlineMatrix, PixelFx},
    selection::SelectionMask,
};
use std::collections::{BTreeSet, HashMap};

const CROSS: &[(i32, i32)] = &[(-1, 0), (1, 0), (0, -1), (0, 1)];
const SQUARE: &[(i32, i32)] = &[(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];

/// What an effect does to one cel buffer.
enum Effect {
    Fx(PixelFx),
    InsideOutline { color: Rgba, neighbors: &'static [(i32, i32)] },
}

pub(super) fn apply(doc: &mut Document, op: &Op) -> Result<(), EngineError> {
    if let Op::Shade { target, light, by, frames } = op {
        return shade(doc, target, *light, *by, frames.as_ref());
    }
    let (target, frames, effect, touches_empty) = match op {
        Op::Outline {
            target,
            color,
            matrix,
            place,
            frames,
        } => {
            let color = resolve_color(doc, color)?;
            let effect = match place {
                OutlinePlace::Outside => Effect::Fx(PixelFx::Outline {
                    color,
                    matrix: match matrix {
                        OutlineMatrixSpec::Cross => OutlineMatrix::Cross4,
                        OutlineMatrixSpec::Square => OutlineMatrix::Square8,
                    },
                }),
                OutlinePlace::Inside => Effect::InsideOutline {
                    color,
                    neighbors: match matrix {
                        OutlineMatrixSpec::Cross => CROSS,
                        OutlineMatrixSpec::Square => SQUARE,
                    },
                },
            };
            (target, frames, effect, false)
        }
        Op::BrightnessContrast {
            target,
            brightness,
            contrast,
            frames,
        } => {
            for (name, v) in [("brightness", brightness), ("contrast", contrast)] {
                if !(-100..=100).contains(v) {
                    return Err(EngineError::invalid(format!("{name} must be -100..=100, got {v}")));
                }
            }
            let fx = PixelFx::BrightnessContrast {
                brightness: i32::from(*brightness),
                contrast: i32::from(*contrast),
            };
            (target, frames, Effect::Fx(fx), false)
        }
        Op::Hsv {
            target,
            hue,
            saturation,
            value,
            frames,
        } => {
            check_range("hue", *hue, 180.0)?;
            check_range("saturation", *saturation, 1.0)?;
            check_range("value", *value, 1.0)?;
            let fx = PixelFx::HsvAdjust {
                hue_delta: *hue,
                sat_delta: *saturation,
                val_delta: *value,
            };
            (target, frames, Effect::Fx(fx), false)
        }
        Op::Invert { target, frames } => (target, frames, Effect::Fx(PixelFx::Invert), false),
        Op::ReplaceColor {
            target,
            from,
            to,
            tolerance,
            frames,
        } => {
            let from = resolve_color(doc, from)?;
            let to = resolve_color(doc, to)?;
            // Matching transparent pixels means empty cels change too.
            let touches_empty = Rgba::TRANSPARENT.max_channel_diff(from) <= *tolerance;
            let fx = PixelFx::ReplaceColor {
                from,
                to,
                tolerance: *tolerance,
            };
            (target, frames, Effect::Fx(fx), touches_empty)
        }
        Op::Convolve { target, preset, frames } => {
            let preset = match preset {
                ConvolvePreset::Blur => ConvolutionPreset::Blur,
                ConvolvePreset::Sharpen => ConvolutionPreset::Sharpen,
                ConvolvePreset::Emboss => ConvolutionPreset::Emboss,
                ConvolvePreset::Edge => ConvolutionPreset::EdgeDetect,
            };
            (target, frames, Effect::Fx(PixelFx::Convolution { preset }), false)
        }
        Op::Despeckle { target, frames } => (target, frames, Effect::Fx(PixelFx::Despeckle), false),
        other => return Err(EngineError::internal(format!("'{}' is not an effect", other.name()))),
    };
    run(doc, target, frames.as_ref(), &effect, touches_empty)
}

fn check_range(name: &str, v: f32, limit: f32) -> Result<(), EngineError> {
    if !v.is_finite() || v < -limit || v > limit {
        return Err(EngineError::invalid(format!("{name} must be -{limit}..={limit}, got {v}")));
    }
    Ok(())
}

/// Applies `effect` to the target layer on each selected frame, once per distinct image.
fn run(doc: &mut Document, target: &Target, frames: Option<&FrameSel>, effect: &Effect, touches_empty: bool) -> Result<(), EngineError> {
    let (layer, frame) = drawable(doc, target)?;
    let frames = match frames {
        Some(sel) => resolve_frames(doc, sel)?,
        None => vec![frame],
    };
    let selection = doc.selection();
    let mut done = BTreeSet::new();
    for f in frames {
        // Linked cels share their source's image: process it once.
        let source = doc.resolve_cel_source_frame(layer, f)?;
        if !done.insert(source) {
            continue;
        }
        if doc.cel_image_buffer(layer, f)?.is_none() && !touches_empty {
            continue;
        }
        let offset = cel_offset(doc, layer, f);
        // Cel buffers are canvas sized, so the mask can be built before touching the cel.
        let mask = selection.as_deref().map(|s| mask_in_buffer(s, offset, doc.width(), doc.height()));
        if mask.as_ref().is_some_and(|m| m.is_empty()) {
            // The selection misses this (offset) cel; core would read an empty mask as "no mask".
            continue;
        }
        let buf = doc.ensure_editable_cel_buffer(layer, f)?;
        apply_to_buffer(buf, effect, mask.as_deref());
        doc.coerce_cel(layer, f);
    }
    Ok(())
}

fn apply_to_buffer(buf: &mut CanvasBuffer, effect: &Effect, mask: Option<&SelectionMask>) {
    match effect {
        Effect::Fx(fx) => apply_fx(buf, fx, mask),
        Effect::InsideOutline { color, neighbors } => {
            let orig = buf.clone();
            for y in 0..buf.height() as i32 {
                for x in 0..buf.width() as i32 {
                    if mask.is_some_and(|m| !m.contains(x, y)) || orig.get_pixel(x, y).a == 0 {
                        continue;
                    }
                    // Off-buffer neighbors read as transparent, so the canvas edge counts as an edge.
                    if neighbors.iter().any(|&(dx, dy)| orig.get_pixel(x + dx, y + dy).a == 0) {
                        buf.set_pixel(x, y, *color);
                    }
                }
            }
        }
    }
}

/// Lighter and darker tones for `shade`, matched to the palette when it has a close color.
struct Tones {
    cache: HashMap<(Rgba, i8), Rgba>,
    palette: Vec<Rgba>,
    added: Vec<Rgba>,
}

impl Tones {
    /// `step` -2..=2: how many tones lighter (positive) or darker (negative).
    fn get(&mut self, base: Rgba, step: i8) -> Rgba {
        if let Some(c) = self.cache.get(&(base, step)) {
            return *c;
        }
        let [l, a, b] = base.to_oklab();
        let k = f32::from(step);
        // Hue shift: light tones lean warm, dark tones lean cool, as in hand-shaded pixel art.
        let want = if step > 0 {
            [l + 0.09 * k, a * (1.0 - 0.04 * k), b + 0.012 * k]
        } else if k > -3.0 {
            [l + 0.1 * k, a * (1.0 + 0.04 * k) - 0.002 * k, b + 0.014 * k]
        } else {
            // The outline tone: deep and a little cool.
            [l + 0.1 * k, a * (1.0 + 0.05 * k) - 0.004 * k, b + 0.03 * k]
        };
        let wanted = Rgba::from_oklab(want, base.a);
        let close = self
            .palette
            .iter()
            .chain(self.added.iter())
            .copied()
            .filter(|p| p.a == 255 && *p != base)
            .filter(|p| {
                let pl = p.to_oklab()[0];
                if step > 0 { pl > l + 0.03 } else { pl < l - 0.03 }
            })
            .map(|p| (p.perceptual_distance_sq(wanted), p))
            .min_by(|x, y| x.0.total_cmp(&y.0));
        let tone = match close {
            Some((d, p)) if d < 0.0025 => p,
            _ => {
                if !self.palette.is_empty() && self.palette.len() + self.added.len() < 256 {
                    self.added.push(wanted);
                }
                wanted
            }
        };
        self.cache.insert((base, step), tone);
        tone
    }
}

/// Pixels to write to one cel: `(x, y, color)`.
type PixelEdits = Vec<(i32, i32, Rgba)>;

fn shade(doc: &mut Document, target: &Target, light: LightSpec, by: ShadeBy, frames: Option<&FrameSel>) -> Result<(), EngineError> {
    // The light as a 3D direction: x right, y down, z toward the viewer.
    let (lx, ly) = match light {
        LightSpec::TopLeft => (-1.0f32, -1.0f32),
        LightSpec::Top => (0.0, -1.0),
        LightSpec::TopRight => (1.0, -1.0),
        LightSpec::Left => (-1.0, 0.0),
        LightSpec::Right => (1.0, 0.0),
    };
    let lz = 1.3f32;
    let norm = (lx * lx + ly * ly + lz * lz).sqrt();
    let (lx, ly, lz) = (lx / norm, ly / norm, lz / norm);
    let (layer, frame) = drawable(doc, target)?;
    let hi_res = doc.width().max(doc.height()) > 48;
    let frames = match frames {
        Some(sel) => resolve_frames(doc, sel)?,
        None => vec![frame],
    };
    let selection = doc.selection();
    let mut tones = Tones { cache: HashMap::new(), palette: doc.palette.colors().to_vec(), added: Vec::new() };
    let mut done = BTreeSet::new();
    let mut edits: Vec<(usize, PixelEdits)> = Vec::new();
    for f in frames {
        let source = doc.resolve_cel_source_frame(layer, f)?;
        if !done.insert(source) {
            continue;
        }
        let Some(buf) = doc.cel_image_buffer(layer, f)? else {
            continue;
        };
        let offset = cel_offset(doc, layer, f);
        let mask = selection.as_deref().map(|s| mask_in_buffer(s, offset, buf.width(), buf.height()));
        let same = |x: i32, y: i32, base: Rgba| {
            let p = buf.get_pixel(x, y);
            match by {
                ShadeBy::Parts => p.a != 0 && p == base,
                ShadeBy::Whole => p.a != 0,
            }
        };
        // Steps from (x, y) until the form ends along (dx, dy): 1 for an edge pixel.
        let run = |x: i32, y: i32, base: Rgba, dx: i32, dy: i32| {
            let mut k = 1;
            while k < 128 && same(x + dx * k, y + dy * k, base) {
                k += 1;
            }
            k
        };
        let mut changes = Vec::new();
        for y in 0..buf.height() as i32 {
            for x in 0..buf.width() as i32 {
                let base = buf.get_pixel(x, y);
                if base.a == 0 || mask.as_ref().is_some_and(|m| !m.contains(x, y)) || base.to_oklab()[0] < 0.2 {
                    continue;
                }
                // Treat each form as a rounded volume: where the pixel sits across the form in x and
                // y gives a surface normal, and the light on that normal picks the tone. Bands
                // follow the form's curve instead of cutting straight across it.
                let (l, r) = (run(x, y, base, -1, 0), run(x, y, base, 1, 0));
                let (u, d) = (run(x, y, base, 0, -1), run(x, y, base, 0, 1));
                let (w, h) = (l + r - 1, u + d - 1);
                let axis = |near: i32, len: i32| if len <= 1 { 0.0 } else { 2.0 * (near as f32 - 0.5) / len as f32 - 1.0 };
                let (nx, ny) = (axis(l, w) * 0.85, axis(u, h) * 0.85);
                let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
                let mut lit = nx * lx + ny * ly + nz * lz;
                let wide = w.min(h) >= 6;
                // Wobble the band edges in 2 to 3 px clumps so tones read as clusters (leaves,
                // shingles, fur) rather than smooth stripes. That suits low-resolution sprites; on a
                // canvas over 48 px the clumps read as mottling, so they fade out on forms from 24
                // to 40 px and big forms get smooth bands.
                let size = w.min(h);
                if size >= 10 {
                    let amount = if hi_res { ((40 - size) as f32 / 16.0).clamp(0.0, 1.0) } else { 1.0 };
                    lit += 0.2 * amount * clump_noise(x, y);
                }
                let step: i8 = if wide && lit > 0.97 {
                    2
                } else if lit > 0.84 {
                    1
                } else if wide && lit < 0.05 {
                    -2
                } else if lit < 0.42 {
                    -1
                } else {
                    0
                };
                if step == 0 {
                    continue;
                }
                let tone = tones.get(base, step);
                if tone != base {
                    changes.push((x, y, tone));
                }
            }
        }
        edits.push((f, changes));
    }
    for c in std::mem::take(&mut tones.added) {
        doc.palette.push(c);
    }
    for (f, changes) in edits {
        if changes.is_empty() {
            continue;
        }
        let buf = doc.ensure_editable_cel_buffer(layer, f)?;
        for (x, y, c) in changes {
            buf.set_pixel(x, y, c);
        }
        doc.coerce_cel(layer, f);
    }
    Ok(())
}

/// `finish`: shade, then a colored outline, on every frame of the given layers.
pub(super) fn finish(doc: &mut Document, layers: &[LayerId], light: LightSpec, outline: FinishOutline) -> Result<(), EngineError> {
    let all = FrameSel::All("all".into());
    for &layer in layers {
        let target = Target { layer: LayerRef::Id(layer), frame: 0, frames: None };
        shade(doc, &target, light, ShadeBy::Parts, Some(&all))?;
        if outline != FinishOutline::None {
            colored_outline(doc, layer, outline)?;
        }
    }
    Ok(())
}

/// An outside outline where each outline pixel is a deep, cool shade of the color it borders
/// (or the darkest palette color with `"dark"`).
fn colored_outline(doc: &mut Document, layer: LayerId, style: FinishOutline) -> Result<(), EngineError> {
    let darkest = doc
        .palette
        .colors()
        .iter()
        .copied()
        .filter(|c| c.a == 255)
        .min_by(|a, b| a.to_oklab()[0].total_cmp(&b.to_oklab()[0]))
        .unwrap_or(Rgba::new(20, 16, 28, 255));
    let mut tones = Tones { cache: HashMap::new(), palette: doc.palette.colors().to_vec(), added: Vec::new() };
    let mut done = BTreeSet::new();
    let mut edits = Vec::new();
    for f in 0..doc.frame_count() {
        let source = doc.resolve_cel_source_frame(layer, f)?;
        if !done.insert(source) {
            continue;
        }
        let Some(buf) = doc.cel_image_buffer(layer, f)? else {
            continue;
        };
        let mut changes = Vec::new();
        for y in 0..buf.height() as i32 {
            for x in 0..buf.width() as i32 {
                if buf.get_pixel(x, y).a != 0 {
                    continue;
                }
                // The darkest opaque side neighbor sets the outline color.
                let next = CROSS
                    .iter()
                    .map(|&(dx, dy)| buf.get_pixel(x + dx, y + dy))
                    .filter(|p| p.a != 0)
                    .min_by(|a, b| a.to_oklab()[0].total_cmp(&b.to_oklab()[0]));
                let Some(next) = next else {
                    continue;
                };
                let color = match style {
                    FinishOutline::Dark => darkest,
                    _ => {
                        let mut c = tones.get(Rgba::new(next.r, next.g, next.b, 255), -3);
                        if c.to_oklab()[0] > 0.3 || next.to_oklab()[0] < 0.3 {
                            c = darkest;
                        }
                        c
                    }
                };
                changes.push((x, y, color));
            }
        }
        edits.push((f, changes));
    }
    for c in std::mem::take(&mut tones.added) {
        doc.palette.push(c);
    }
    for (f, changes) in edits {
        if changes.is_empty() {
            continue;
        }
        let buf = doc.ensure_editable_cel_buffer(layer, f)?;
        for (x, y, c) in changes {
            buf.set_pixel(x, y, c);
        }
        doc.coerce_cel(layer, f);
    }
    Ok(())
}

/// Smooth value noise in -1..=1 with features about 3 px across, the same for the same pixel.
fn clump_noise(x: i32, y: i32) -> f32 {
    fn hash(x: i32, y: i32) -> f32 {
        let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        h ^= h >> 12;
        (h & 0xFFFF) as f32 / 32767.5 - 1.0
    }
    let (fx, fy) = (x as f32 / 3.0, y as f32 / 3.0);
    let (x0, y0) = (fx.floor() as i32, fy.floor() as i32);
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let top = hash(x0, y0) * (1.0 - sx) + hash(x0 + 1, y0) * sx;
    let bottom = hash(x0, y0 + 1) * (1.0 - sx) + hash(x0 + 1, y0 + 1) * sx;
    top * (1.0 - sy) + bottom * sy
}
