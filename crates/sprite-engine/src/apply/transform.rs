//! Transforms: move, copy, flip, rotate, scale, and clear the selected pixels of a cel (or the
//! whole cel when nothing is selected).
//!
//! A transform lifts the selected pixels into a block (canvas coordinates), transforms the block
//! and a matching mask image, then draws the block back over the cel. Blocks are at most
//! `MAX_BUFFER_DIM` (2048) pixels on a side: `scale` rejects anything larger, and RotSprite in
//! `sprite_core::transform` lowers its upscale passes so its working buffer stays within
//! 2048 x 2048 (16 MB), whatever the selection size.

use super::{cel_offset, draw::drawable, mask_in_buffer};
use crate::{
    error::{EngineError, ErrorCode},
    ops::{FlipAxis, Op, RotationSpec},
    refs::{resolve_frame, resolve_layer, Target},
};
use sprite_core::{
    blend::{blend_pixel, BlendMode},
    canvas::CanvasBuffer,
    color::Rgba,
    document::{CelData, Document, LayerId, LayerKind},
    error::MAX_BUFFER_DIM,
    selection::{SelectionMask, SelectionMode},
    transform::{FloatingSelection, RotationAlgorithm},
};
use std::sync::Arc;

/// Offsets are clamped to this magnitude; anything further is off any canvas.
const SHIFT_LIMIT: i32 = 8192;

pub(super) fn apply(doc: &mut Document, op: &Op) -> Result<(), EngineError> {
    match op {
        Op::Move { target, dx, dy, region } => {
            let (dx, dy) = (clamp_shift(*dx), clamp_shift(*dy));
            match region {
                None => in_place(doc, target, false, |b, _| {
                    b.x = b.x.saturating_add(dx);
                    b.y = b.y.saturating_add(dy);
                    Ok(())
                }),
                Some(bounds) => {
                    if bounds.w == 0 || bounds.h == 0 {
                        return Err(EngineError::invalid("move region w and h must be at least 1"));
                    }
                    let (layer, frame) = drawable(doc, target)?;
                    let (dw, dh) = (doc.width(), doc.height());
                    let mut mask = SelectionMask::new(dw, dh);
                    mask.select_rect(bounds.x, bounds.y, bounds.w as i32, bounds.h as i32, SelectionMode::Replace);
                    if let Some(active) = doc.selection() {
                        for y in 0..dh as i32 {
                            for x in 0..dw as i32 {
                                if mask.contains(x, y) && !active.contains(x, y) {
                                    mask.set(x, y, false);
                                }
                            }
                        }
                    }
                    if mask.is_empty() {
                        return Ok(());
                    }
                    let Some(mut block) = lift(doc, layer, frame, Some(&mask), false)? else {
                        return Ok(());
                    };
                    block.x = block.x.saturating_add(dx);
                    block.y = block.y.saturating_add(dy);
                    if let Some(foot) = footprint(doc, &block) {
                        rebase_if_needed(doc, layer, frame, foot)?;
                    }
                    clear_selected(doc, layer, frame, &mask)?;
                    stamp(doc, layer, frame, &block)
                }
            }
        }
        Op::Flip { target, axis } => in_place(doc, target, false, |b, _| {
            match axis {
                FlipAxis::Horizontal => b.each(CanvasBuffer::flip_horizontal),
                FlipAxis::Vertical => b.each(CanvasBuffer::flip_vertical),
            }
            Ok(())
        }),
        Op::Rotate {
            target,
            degrees,
            algorithm,
        } => {
            if !degrees.is_finite() {
                return Err(EngineError::invalid(format!("degrees must be a finite number, got {degrees}")));
            }
            let turn = degrees.rem_euclid(360.0);
            let quarters = (turn / 90.0).round();
            let algorithm = match algorithm {
                RotationSpec::Rotsprite => RotationAlgorithm::RotSprite,
                RotationSpec::Nearest => RotationAlgorithm::NearestNeighbor,
            };
            in_place(doc, target, true, |b, _| {
                if (turn - quarters * 90.0).abs() < 1e-3 {
                    b.quarter_turns(quarters as u32 % 4);
                } else {
                    b.rotate(turn, algorithm);
                }
                Ok(())
            })
        }
        Op::Scale { target, sx, sy } => {
            for (name, v) in [("sx", sx), ("sy", sy)] {
                if !v.is_finite() || *v <= 0.0 {
                    return Err(EngineError::invalid(format!("{name} must be a number more than 0, got {v}")));
                }
            }
            in_place(doc, target, true, |b, selected| b.scale(*sx, *sy, !selected))
        }
        Op::CopyTo { target, to, dx, dy } => {
            let (src_layer, src_frame) = readable(doc, target)?;
            let (dst_layer, dst_frame) = drawable(doc, &to.target())?;
            let selection = doc.selection();
            let Some(mut block) = lift(doc, src_layer, src_frame, selection.as_deref(), false)? else {
                return Ok(());
            };
            block.x = block.x.saturating_add(clamp_shift(*dx));
            block.y = block.y.saturating_add(clamp_shift(*dy));
            stamp(doc, dst_layer, dst_frame, &block)
        }
        Op::Clear { target } => {
            let (layer, frame) = drawable(doc, target)?;
            match doc.selection() {
                Some(sel) => clear_selected(doc, layer, frame, &sel),
                None => Ok(doc.clear_cel(layer, frame)?),
            }
        }
        other => Err(EngineError::internal(format!("'{}' is not a transform operation", other.name()))),
    }
}

fn clamp_shift(v: i32) -> i32 {
    v.clamp(-SHIFT_LIMIT, SHIFT_LIMIT)
}

/// Checks that a target is an image cel that can be read (it may be hidden or locked).
fn readable(doc: &Document, target: &Target) -> Result<(LayerId, usize), EngineError> {
    let layer = resolve_layer(doc, &target.layer)?;
    let frame = resolve_frame(doc, target.frame)?;
    let l = doc.layer(layer).ok_or_else(|| EngineError::internal("resolved layer vanished"))?;
    if l.kind != LayerKind::Image {
        return Err(EngineError::new(
            ErrorCode::IncompatibleLayer,
            format!("Layer '{}' is not an image layer; only image cels can be copied", l.name),
        ));
    }
    Ok((layer, frame))
}

/// Lifts the selected pixels (or the whole cel), clears them, transforms the block with `edit`,
/// draws it back, and moves the selection along with it. `tight` lifts only the drawn area when
/// nothing is selected; `edit` is told whether there is a selection.
fn in_place(
    doc: &mut Document,
    target: &Target,
    tight: bool,
    edit: impl FnOnce(&mut Block, bool) -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let (layer, frame) = drawable(doc, target)?;
    let selection = doc.selection();
    let Some(mut block) = lift(doc, layer, frame, selection.as_deref(), tight)? else {
        return Ok(());
    };
    edit(&mut block, selection.is_some())?;
    // Make room for the result first, so a re-base (which may split linked cels) happens
    // before the source pixels are cleared.
    if let Some(foot) = footprint(doc, &block) {
        rebase_if_needed(doc, layer, frame, foot)?;
    }
    match &selection {
        Some(sel) => clear_selected(doc, layer, frame, sel)?,
        None => {
            if doc.cel_image_buffer(layer, frame)?.is_some() {
                doc.ensure_editable_cel_buffer(layer, frame)?.fill(Rgba::TRANSPARENT);
            }
        }
    }
    stamp(doc, layer, frame, &block)?;
    if selection.is_some() {
        let moved = block.selection(doc.width(), doc.height());
        doc.set_selection(Some(moved))?;
    }
    Ok(())
}

/// Pixels lifted off a cel. `(x, y)` is the canvas position of the block's top-left pixel.
struct Block {
    x: i32,
    y: i32,
    pixels: CanvasBuffer,
    /// Opaque where the block was selected; `None` when the whole cel was lifted.
    mask: Option<CanvasBuffer>,
}

impl Block {
    /// Applies an in-place buffer edit to the pixels and the mask.
    fn each(&mut self, f: impl Fn(&mut CanvasBuffer)) {
        f(&mut self.pixels);
        if let Some(m) = &mut self.mask {
            f(m);
        }
    }

    /// Exact clockwise quarter turns around the block's center.
    fn quarter_turns(&mut self, quarters: u32) {
        let (w, h) = (self.pixels.width() as i32, self.pixels.height() as i32);
        match quarters {
            1 => self.each(CanvasBuffer::rotate_90_cw),
            2 => self.each(CanvasBuffer::rotate_180),
            3 => self.each(CanvasBuffer::rotate_90_ccw),
            _ => return,
        }
        if quarters % 2 == 1 {
            // Truncating division is odd, so the two offsets cancel over repeated turns.
            self.x = self.x.saturating_add((w - h) / 2);
            self.y = self.y.saturating_add((h - w) / 2);
        }
    }

    /// Resampled clockwise rotation by `degrees` around the block's center.
    fn rotate(&mut self, degrees: f32, algorithm: RotationAlgorithm) {
        let render = |src: &CanvasBuffer| {
            let mut floating = FloatingSelection::from_buffer(0, 0, src.clone());
            floating.rotate(degrees, algorithm);
            floating.rendered_buffer()
        };
        let rendered = render(&self.pixels);
        let pad_x = (rendered.width() as i32 - self.pixels.width() as i32) / 2;
        let pad_y = (rendered.height() as i32 - self.pixels.height() as i32) / 2;
        self.mask = self.mask.as_ref().map(render);
        self.pixels = rendered;
        self.x = self.x.saturating_sub(pad_x);
        self.y = self.y.saturating_sub(pad_y);
    }

    /// Nearest neighbor scale. `centered` keeps the block's center in place; otherwise its
    /// top-left corner stays.
    fn scale(&mut self, sx: f32, sy: f32, centered: bool) -> Result<(), EngineError> {
        let size = |len: u32, f: f32| ((len as f64 * f as f64).round().max(1.0)).min(u32::MAX as f64) as u32;
        let (w, h) = (size(self.pixels.width(), sx), size(self.pixels.height(), sy));
        if w > MAX_BUFFER_DIM || h > MAX_BUFFER_DIM {
            let requested = w.max(h);
            return Err(EngineError::new(
                ErrorCode::LimitExceeded,
                format!(
                    "Scaling this {}x{} block gives {w}x{h}, over the limit of {MAX_BUFFER_DIM} pixels per side; use a smaller factor or select less",
                    self.pixels.width(),
                    self.pixels.height()
                ),
            )
            .with_details(serde_json::json!({ "what": "scaled size", "limit": MAX_BUFFER_DIM, "requested": requested })));
        }
        let (old_w, old_h) = (self.pixels.width() as i32, self.pixels.height() as i32);
        self.pixels = self.pixels.scale_nearest(w, h)?;
        if let Some(m) = &self.mask {
            self.mask = Some(m.scale_nearest(w, h)?);
        }
        if centered {
            self.x = self.x.saturating_add((old_w - w as i32) / 2);
            self.y = self.y.saturating_add((old_h - h as i32) / 2);
        }
        Ok(())
    }

    /// The block's mask as a canvas selection (cut off at the canvas edges).
    fn selection(&self, width: u32, height: u32) -> SelectionMask {
        let mut out = SelectionMask::new(width, height);
        let Some(mask) = &self.mask else {
            return out;
        };
        let (lx0, lx1) = visible_span(self.x, mask.width(), width);
        let (ly0, ly1) = visible_span(self.y, mask.height(), height);
        for ly in ly0..ly1 {
            for lx in lx0..lx1 {
                if mask.get_pixel(lx, ly).a != 0 {
                    out.set(self.x + lx, self.y + ly, true);
                }
            }
        }
        out
    }
}

/// The range of block indexes `0..len` that land on `0..canvas` when the block starts at `start`.
fn visible_span(start: i32, len: u32, canvas: u32) -> (i32, i32) {
    let lo = (-(start as i64)).clamp(0, len as i64);
    let hi = (canvas as i64 - start as i64).clamp(lo, len as i64);
    (lo as i32, hi as i32)
}

/// Copies the selected pixels of a cel (or the whole cel) into a block. `None` when there is
/// nothing to lift: no selection and an empty cel. `tight` takes only the drawn area of an
/// unselected cel.
fn lift(
    doc: &Document,
    layer: LayerId,
    frame: usize,
    selection: Option<&SelectionMask>,
    tight: bool,
) -> Result<Option<Block>, EngineError> {
    let buf = doc.cel_image_buffer(layer, frame)?;
    let offset = cel_offset(doc, layer, frame);
    let (x, y, w, h) = match (selection, buf) {
        (Some(sel), _) => {
            let Some((x, y, w, h)) = sel.bounds() else {
                return Ok(None);
            };
            (x as i32, y as i32, w, h)
        }
        // For a turn or a resize the block is the drawn area, so it happens around the art and
        // not around the middle of the cel.
        (None, Some(buf)) if tight => {
            let Some((bx, by, bw, bh)) = buf.trim_bounds() else {
                return Ok(None);
            };
            (offset.0.saturating_add(bx as i32), offset.1.saturating_add(by as i32), bw, bh)
        }
        (None, Some(buf)) => (offset.0, offset.1, buf.width(), buf.height()),
        (None, None) => return Ok(None),
    };
    let mut pixels = CanvasBuffer::new(w, h)?;
    let mut mask = match selection {
        Some(_) => Some(CanvasBuffer::new(w, h)?),
        None => None,
    };
    for ly in 0..h as i32 {
        for lx in 0..w as i32 {
            let (cx, cy) = (x + lx, y + ly);
            if let Some(m) = &mut mask {
                if !selection.is_some_and(|s| s.contains(cx, cy)) {
                    continue;
                }
                m.set_pixel(lx, ly, Rgba::WHITE);
            }
            if let Some(buf) = buf {
                pixels.set_pixel(lx, ly, buf.get_pixel(cx.saturating_sub(offset.0), cy.saturating_sub(offset.1)));
            }
        }
    }
    Ok(Some(Block { x, y, pixels, mask }))
}

/// Erases the selected pixels of a cel.
fn clear_selected(doc: &mut Document, layer: LayerId, frame: usize, selection: &SelectionMask) -> Result<(), EngineError> {
    if doc.cel_image_buffer(layer, frame)?.is_none() {
        return Ok(());
    }
    let offset = cel_offset(doc, layer, frame);
    let buf = doc.ensure_editable_cel_buffer(layer, frame)?;
    let mask = mask_in_buffer(selection, offset, buf.width(), buf.height());
    for y in 0..buf.height() as i32 {
        for x in 0..buf.width() as i32 {
            if mask.contains(x, y) {
                buf.set_pixel(x, y, Rgba::TRANSPARENT);
            }
        }
    }
    Ok(())
}

/// Draws a block over a cel (normal blending; transparent block pixels leave the cel as is).
/// Clipping is to the canvas: a cel whose buffer is offset so that it does not cover the
/// block's on-canvas area is first moved onto a buffer at (0, 0), keeping its visible pixels.
fn stamp(doc: &mut Document, layer: LayerId, frame: usize, block: &Block) -> Result<(), EngineError> {
    if block.pixels.is_empty() {
        return Ok(());
    }
    let Some(foot) = footprint(doc, block) else {
        return Ok(());
    };
    rebase_if_needed(doc, layer, frame, foot)?;
    let offset = cel_offset(doc, layer, frame);
    // Block position inside the cel buffer.
    let (bx, by) = (block.x.saturating_sub(offset.0), block.y.saturating_sub(offset.1));
    let buf = doc.ensure_editable_cel_buffer(layer, frame)?;
    let (lx0, lx1) = visible_span(bx, block.pixels.width(), buf.width());
    let (ly0, ly1) = visible_span(by, block.pixels.height(), buf.height());
    for ly in ly0..ly1 {
        for lx in lx0..lx1 {
            let src = block.pixels.get_pixel(lx, ly);
            if src.a == 0 {
                continue;
            }
            let (x, y) = (bx + lx, by + ly);
            let dst = buf.get_pixel(x, y);
            buf.set_pixel(x, y, blend_pixel(dst, src, BlendMode::Normal, 255));
        }
    }
    doc.coerce_cel(layer, frame);
    Ok(())
}

/// The canvas rectangle a block covers, as `[x0, x1) x [y0, y1)`, or `None` when it is off the
/// canvas or has no visible pixels.
fn footprint(doc: &Document, block: &Block) -> Option<(i32, i32, i32, i32)> {
    if block.pixels.is_empty() {
        return None;
    }
    let (cx0, cx1) = visible_span(block.x, block.pixels.width(), doc.width());
    let (cy0, cy1) = visible_span(block.y, block.pixels.height(), doc.height());
    (cx0 < cx1 && cy0 < cy1).then_some((block.x + cx0, block.y + cy0, block.x + cx1, block.y + cy1))
}

/// Makes sure the cel's buffer covers the canvas rectangle `foot`, by moving the cel to offset
/// (0, 0) and redrawing its image there when needed (pixels it held off the canvas are dropped,
/// as they could not be seen).
///
/// Linked cels share one image. When every cel sharing it has the same offset, the shared image
/// is re-based in place and all of them move to (0, 0), so the edit still reaches every link.
/// When their offsets differ, re-basing the shared image would shift the others, so this frame
/// gets its own re-based copy instead and the other links keep the old image and offsets.
/// New images go through `Document::set_cel_image`, which enforces the cel bytes budget.
fn rebase_if_needed(doc: &mut Document, layer: LayerId, frame: usize, foot: (i32, i32, i32, i32)) -> Result<(), EngineError> {
    let offset = cel_offset(doc, layer, frame);
    if offset == (0, 0) {
        return Ok(());
    }
    let (w, h) = (doc.width(), doc.height());
    let rebased = match doc.cel_image_buffer(layer, frame)? {
        None => None,
        Some(buf) => {
            let (ox, oy) = (i64::from(offset.0), i64::from(offset.1));
            let covered = ox <= i64::from(foot.0)
                && oy <= i64::from(foot.1)
                && ox + i64::from(buf.width()) >= i64::from(foot.2)
                && oy + i64::from(buf.height()) >= i64::from(foot.3);
            if covered {
                return Ok(());
            }
            let mut out = CanvasBuffer::new(w, h)?;
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    out.set_pixel(x, y, buf.get_pixel(x.saturating_sub(offset.0), y.saturating_sub(offset.1)));
                }
            }
            Some(Arc::new(out))
        }
    };
    let source = doc.resolve_cel_source_frame(layer, frame)?;
    let mut group = Vec::new();
    for f in 0..doc.frame_count() {
        if doc.resolve_cel_source_frame(layer, f)? == source {
            group.push(f);
        }
    }
    let same_offsets = group.iter().all(|&f| cel_offset(doc, layer, f) == offset);
    if same_offsets {
        if let Some(img) = rebased {
            doc.set_cel_image(layer, source, img)?;
        }
        let l = doc.layer_mut(layer).ok_or_else(|| EngineError::internal("resolved layer vanished"))?;
        for f in group {
            l.cels[f].x = 0;
            l.cels[f].y = 0;
        }
        return Ok(());
    }

    // Split this frame off. The others keep the old image, under a source other than `frame`.
    let others: Vec<usize> = group.iter().copied().filter(|&f| f != frame).collect();
    let keeper = if frame == source { others[0] } else { source };
    if frame == source {
        let old = doc.layer(layer).ok_or_else(|| EngineError::internal("resolved layer vanished"))?.cels[source].data.clone();
        match old {
            CelData::Image(img) => doc.set_cel_image(layer, keeper, img)?,
            other => {
                let l = doc.layer_mut(layer).ok_or_else(|| EngineError::internal("resolved layer vanished"))?;
                l.cels[keeper].data = other;
            }
        }
    }
    match rebased {
        Some(img) => doc.set_cel_image(layer, frame, img)?,
        None => {
            let l = doc.layer_mut(layer).ok_or_else(|| EngineError::internal("resolved layer vanished"))?;
            l.cels[frame].data = CelData::Empty;
        }
    }
    let l = doc.layer_mut(layer).ok_or_else(|| EngineError::internal("resolved layer vanished"))?;
    for &f in &others {
        if f != keeper {
            // Point straight at the keeper, so no link runs through this frame.
            l.cels[f].data = CelData::Linked { source_frame: keeper };
        }
    }
    l.cels[frame].x = 0;
    l.cels[frame].y = 0;
    Ok(())
}
