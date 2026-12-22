//! Applies operations to a document. Each family of operations has its own module.

mod draw;
mod effects;
pub(crate) mod palette;
mod select;
mod sprite;
mod structure;
mod transform;

use crate::{
    error::EngineError,
    ops::Op,
    refs::{check_name, resolve_frames, resolve_layer},
    session::CreatedRef,
};
use sprite_core::{
    document::{Document, LayerId},
    selection::SelectionMask,
};
use std::borrow::Cow;

/// Applies one operation to `doc`, recording anything it creates in `created`. On error `doc` may
/// be partly changed; callers apply batches to a copy and discard it on failure.
pub(crate) fn apply_op(doc: &mut Document, op: &Op, created: &mut Vec<CreatedRef>) -> Result<(), EngineError> {
    // `target.frames` repeats the operation on each frame.
    if let Some(sel) = op.target().and_then(|t| t.frames.as_ref()) {
        if op.own_frames().is_some() {
            return Err(EngineError::invalid(format!(
                "{} has both `frames` and `target.frames`; give the frames once",
                op.name()
            )));
        }
        // Every frame starts from the same selection: a transform moves the selection with the
        // pixels, and the next frame must not see it already moved.
        let selection = doc.selection();
        let layer = op.target().map(|t| resolve_layer(doc, &t.layer)).transpose()?;
        let mut done = std::collections::HashSet::new();
        for (n, frame) in resolve_frames(doc, sel)?.into_iter().enumerate() {
            // Linked cels share one image, so an image edit reaches all of them the first time.
            if op.edits_image() {
                let root = layer.and_then(|id| doc.resolve_cel_source_frame(id, frame).ok()).unwrap_or(frame);
                if !done.insert(root) {
                    continue;
                }
            }
            if n > 0 && doc.selection() != selection {
                doc.set_selection(selection.as_deref().cloned())?;
            }
            apply_one(doc, &op.at_frame(frame), created)?;
        }
        return Ok(());
    }
    apply_one(doc, op, created)
}

fn apply_one(doc: &mut Document, op: &Op, created: &mut Vec<CreatedRef>) -> Result<(), EngineError> {
    match op {
        Op::AddLayer { name, .. } | Op::RenameLayer { name, .. } => check_name("Layer name", name)?,
        Op::AddTag { name, .. } => check_name("Tag name", name)?,
        Op::AddSlice { name, .. } => check_name("Slice name", name)?,
        Op::SetUserData { text: Some(text), .. } => check_name("User data text", text)?,
        _ => {}
    }
    match op {
        Op::Pixels { .. }
        | Op::PixelsGrid { .. }
        | Op::Line { .. }
        | Op::Rect { .. }
        | Op::Ellipse { .. }
        | Op::Polygon { .. }
        | Op::Curve { .. }
        | Op::Ribbon { .. }
        | Op::Fill { .. }
        | Op::Gradient { .. }
        | Op::Text { .. }
        | Op::Erase { .. } => {
            // Every drawing operation is masked by the active selection, like Aseprite.
            let selection = doc.selection();
            draw::apply(doc, op, selection.as_deref())
        }
        Op::Select { .. }
        | Op::Deselect {}
        | Op::InvertSelection {}
        | Op::GrowSelection { .. }
        | Op::ShrinkSelection { .. } => select::apply(doc, op),
        Op::Move { .. } | Op::CopyTo { .. } | Op::Flip { .. } | Op::Rotate { .. } | Op::Scale { .. } | Op::Clear { .. } => {
            transform::apply(doc, op)
        }
        Op::Outline { .. }
        | Op::BrightnessContrast { .. }
        | Op::Hsv { .. }
        | Op::Invert { .. }
        | Op::ReplaceColor { .. }
        | Op::Convolve { .. }
        | Op::Despeckle { .. }
        | Op::Shade { .. } => effects::apply(doc, op),
        Op::Finish { layer, light, outline } => {
            let layers: Vec<_> = match layer {
                Some(r) => vec![crate::refs::resolve_layer(doc, r)?],
                None => doc
                    .layers()
                    .iter()
                    .filter(|l| l.kind == sprite_core::document::LayerKind::Image && l.visible && !l.locked)
                    .map(|l| l.id)
                    .collect(),
            };
            effects::finish(doc, &layers, *light, *outline)
        }
        Op::SetPalette { .. }
        | Op::SetPaletteColor { .. }
        | Op::SortPalette { .. }
        | Op::AddRamp { .. }
        | Op::QuantizePalette { .. }
        | Op::SnapToPalette { .. }
        | Op::SetPaletteLock { .. }
        | Op::SetColorMode { .. } => palette::apply(doc, op, created),
        Op::ResizeCanvas { .. } | Op::ScaleSprite { .. } | Op::AddSlice { .. } | Op::RemoveSlice { .. } => {
            sprite::apply(doc, op, created)
        }
        _ => structure::apply(doc, op, created),
    }
}

/// The `(x, y)` offset of a cel: canvas pixel `(x, y)` shows buffer pixel `(x - cel.x, y - cel.y)`.
fn cel_offset(doc: &Document, layer: LayerId, frame: usize) -> (i32, i32) {
    doc.cel(layer, frame).map_or((0, 0), |c| (c.x, c.y))
}

/// The canvas-space `selection` seen from a `width` x `height` cel buffer at `offset`: buffer
/// pixel `(x, y)` is selected when canvas pixel `(x + offset.0, y + offset.1)` is. Borrows when
/// the buffer lines up with the canvas, which is the usual case.
fn mask_in_buffer(selection: &SelectionMask, offset: (i32, i32), width: u32, height: u32) -> Cow<'_, SelectionMask> {
    if offset == (0, 0) && selection.width() == width && selection.height() == height {
        return Cow::Borrowed(selection);
    }
    let mut out = SelectionMask::new(width, height);
    for y in 0..height as i32 {
        for x in 0..width as i32 {
            if selection.contains(x.saturating_add(offset.0), y.saturating_add(offset.1)) {
                out.set(x, y, true);
            }
        }
    }
    Cow::Owned(out)
}
