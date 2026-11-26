//! Selection operations. The selection lives on the document (canvas pixels), so it is saved
//! with the sprite and restored by undo.

use crate::{
    error::{EngineError, ErrorCode},
    ops::{Bounds, Op, Point, SelectModeSpec, SelectShape},
    refs::{resolve_frame, resolve_layer, Target},
};
use sprite_core::{
    canvas::CanvasBuffer,
    document::{Document, LayerKind},
    selection::{SelectionMask, SelectionMode},
};
use std::borrow::Cow;

/// Every input coordinate is clamped to this magnitude first.
const COORD_LIMIT: i32 = 4096;
/// Most polygon vertices.
const MAX_POLYGON_VERTICES: usize = 1024;

pub(super) fn apply(doc: &mut Document, op: &Op) -> Result<(), EngineError> {
    match op {
        Op::Select { shape, mode } => {
            let mode = match mode {
                SelectModeSpec::Replace => SelectionMode::Replace,
                SelectModeSpec::Add => SelectionMode::Add,
                SelectModeSpec::Subtract => SelectionMode::Subtract,
                SelectModeSpec::Intersect => SelectionMode::Intersect,
            };
            let mut mask = current_or_empty(doc);
            match shape {
                SelectShape::Rect(b) => {
                    let (x, y, w, h) = rect(b)?;
                    mask.select_rect(x, y, w, h, mode);
                }
                SelectShape::Ellipse(b) => {
                    let (x, y, w, h) = rect(b)?;
                    mask.select_ellipse(x, y, w, h, mode);
                }
                SelectShape::Polygon { points } => {
                    if points.len() < 3 || points.len() > MAX_POLYGON_VERTICES {
                        return Err(EngineError::invalid(format!(
                            "A polygon selection needs 3 to {MAX_POLYGON_VERTICES} points, got {}",
                            points.len()
                        )));
                    }
                    let vertices: Vec<(i32, i32)> = points.iter().map(|p| clamp(*p)).collect();
                    mask.select_lasso(&vertices, mode);
                }
                SelectShape::Color {
                    target,
                    at,
                    tolerance,
                    contiguous,
                } => {
                    let incoming = color_mask(doc, target, *at, *tolerance, *contiguous)?;
                    mask.combine(incoming.raw(), mode);
                }
                SelectShape::All => {
                    let mut all = SelectionMask::new(doc.width(), doc.height());
                    all.select_all();
                    mask.combine(all.raw(), mode);
                }
            }
            Ok(doc.set_selection(Some(mask))?)
        }
        Op::Deselect {} => Ok(doc.set_selection(None)?),
        Op::InvertSelection {} => {
            let mut mask = current_or_empty(doc);
            mask.invert();
            Ok(doc.set_selection(Some(mask))?)
        }
        Op::GrowSelection { px } => {
            let mut mask = current(doc, "grow_selection")?;
            mask.expand(u32::from(*px));
            Ok(doc.set_selection(Some(mask))?)
        }
        Op::ShrinkSelection { px } => {
            let mut mask = current(doc, "shrink_selection")?;
            mask.contract(u32::from(*px));
            Ok(doc.set_selection(Some(mask))?)
        }
        other => Err(EngineError::internal(format!("'{}' is not a selection operation", other.name()))),
    }
}

fn clamp([x, y]: Point) -> (i32, i32) {
    (x.clamp(-COORD_LIMIT, COORD_LIMIT), y.clamp(-COORD_LIMIT, COORD_LIMIT))
}

/// A checked rectangle with clamped corner and size, safe for core arithmetic.
fn rect(b: &Bounds) -> Result<(i32, i32, i32, i32), EngineError> {
    if b.w == 0 || b.h == 0 {
        return Err(EngineError::invalid(format!("A rectangle needs w and h of at least 1, got {}x{}", b.w, b.h)));
    }
    let (x, y) = clamp([b.x, b.y]);
    let limit = 2 * COORD_LIMIT as u32;
    Ok((x, y, b.w.min(limit) as i32, b.h.min(limit) as i32))
}

fn current_or_empty(doc: &Document) -> SelectionMask {
    match doc.selection() {
        Some(m) => (*m).clone(),
        None => SelectionMask::new(doc.width(), doc.height()),
    }
}

fn current(doc: &Document, op: &str) -> Result<SelectionMask, EngineError> {
    doc.selection().map(|m| (*m).clone()).ok_or_else(|| {
        EngineError::new(ErrorCode::NoSelection, format!("{op} needs a selection, but nothing is selected; use select first"))
    })
}

/// The magic wand: pixels of the target cel (in canvas space) matching the color at `at`.
fn color_mask(doc: &Document, target: &Target, at: Point, tolerance: u8, contiguous: bool) -> Result<SelectionMask, EngineError> {
    let layer = resolve_layer(doc, &target.layer)?;
    let frame = resolve_frame(doc, target.frame)?;
    let l = doc.layer(layer).ok_or_else(|| EngineError::internal("resolved layer vanished"))?;
    if l.kind != LayerKind::Image {
        return Err(EngineError::new(
            ErrorCode::IncompatibleLayer,
            format!("Layer '{}' is not an image layer; select by color needs an image layer", l.name),
        ));
    }
    let (w, h) = (doc.width(), doc.height());
    let [x, y] = at;
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return Err(EngineError::invalid(format!("`at` [{x}, {y}] is off the {w}x{h} canvas")));
    }
    let mut out = SelectionMask::new(w, h);
    let Some(buf) = doc.cel_image_buffer(layer, frame)? else {
        // An empty cel is one transparent area.
        out.select_all();
        return Ok(out);
    };
    let offset = super::cel_offset(doc, layer, frame);
    let canvas: Cow<'_, CanvasBuffer> = if offset == (0, 0) && buf.width() == w && buf.height() == h {
        Cow::Borrowed(buf)
    } else {
        let mut c = CanvasBuffer::new(w, h)?;
        for cy in 0..h as i32 {
            for cx in 0..w as i32 {
                c.set_pixel(cx, cy, buf.get_pixel(cx.saturating_sub(offset.0), cy.saturating_sub(offset.1)));
            }
        }
        Cow::Owned(c)
    };
    out.select_magic_wand(&canvas, x, y, tolerance, contiguous, SelectionMode::Replace);
    Ok(out)
}
