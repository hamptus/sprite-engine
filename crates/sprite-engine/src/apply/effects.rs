//! Pixel effects (outline, color adjustments, filters) over one or more frames of a layer,
//! masked by the active selection.
//!
//! Work is bounded by the document: each distinct cel image is processed once (linked cels share
//! one image), with one temporary copy of a cel at a time.

use super::{cel_offset, draw::drawable, mask_in_buffer};
use crate::{
    error::EngineError,
    ops::{ConvolvePreset, Op, OutlineMatrixSpec, OutlinePlace},
    refs::{resolve_color, resolve_frames, FrameSel, Target},
};
use sprite_core::{
    canvas::CanvasBuffer,
    color::Rgba,
    document::Document,
    fx::{apply_fx, ConvolutionPreset, OutlineMatrix, PixelFx},
    selection::SelectionMask,
};
use std::collections::BTreeSet;

const CROSS: &[(i32, i32)] = &[(-1, 0), (1, 0), (0, -1), (0, 1)];
const SQUARE: &[(i32, i32)] = &[(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];

/// What an effect does to one cel buffer.
enum Effect {
    Fx(PixelFx),
    InsideOutline { color: Rgba, neighbors: &'static [(i32, i32)] },
}

pub(super) fn apply(doc: &mut Document, op: &Op) -> Result<(), EngineError> {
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
