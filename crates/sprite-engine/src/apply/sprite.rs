//! Whole-sprite operations: canvas size, scaling, and slices.

use crate::{
    error::EngineError,
    ops::{AnchorSpec, Bounds, Op},
    refs::{resolve_color, resolve_frame},
    session::CreatedRef,
};
use sprite_core::{
    color::Rgba,
    document::{Document, Slice, SliceKey},
    userdata::UserData,
};
use std::collections::BTreeMap;

/// Slice corners and pivots must lie within this distance of the origin.
const COORD_LIMIT: i32 = 4096;
/// Largest slice side.
const MAX_SLICE_SIDE: u32 = 8192;
/// Default color of a new slice (Aseprite's default slice blue).
const SLICE_BLUE: Rgba = Rgba::new(0, 0, 255, 255);

pub(super) fn apply(doc: &mut Document, op: &Op, created: &mut Vec<CreatedRef>) -> Result<(), EngineError> {
    match op {
        Op::ResizeCanvas { width, height, anchor } => {
            let (fx, fy) = match anchor {
                AnchorSpec::TopLeft => (0, 0),
                AnchorSpec::Top => (1, 0),
                AnchorSpec::TopRight => (2, 0),
                AnchorSpec::Left => (0, 1),
                AnchorSpec::Center => (1, 1),
                AnchorSpec::Right => (2, 1),
                AnchorSpec::BottomLeft => (0, 2),
                AnchorSpec::Bottom => (1, 2),
                AnchorSpec::BottomRight => (2, 2),
            };
            // fraction 0, 1/2, or 1 of the size change, rounded down.
            let offset = |new: u32, old: u32, f: i64| ((i64::from(new) - i64::from(old)) * f).div_euclid(2) as i32;
            let ox = offset(*width, doc.width(), fx);
            let oy = offset(*height, doc.height(), fy);
            Ok(doc.resize_canvas(*width, *height, ox, oy)?)
        }
        Op::ScaleSprite { width, height, method } => Ok(doc.resize_sprite(*width, *height, *method == crate::ops::ScaleMethod::Dominant)?),
        Op::AddSlice {
            name,
            bounds,
            center,
            pivot,
            frame,
            color,
        } => {
            if name.is_empty() {
                return Err(EngineError::invalid("A slice needs a name"));
            }
            let frame = resolve_frame(doc, *frame)?;
            let key = slice_key(bounds, center.as_ref(), *pivot)?;
            let color = color.as_ref().map(|c| resolve_color(doc, c)).transpose()?;
            let matches: Vec<&Slice> = doc.slices().iter().filter(|s| &s.name == name).collect();
            match matches.as_slice() {
                [] => {
                    let id = doc.add_slice(Slice {
                        id: 0,
                        name: name.clone(),
                        color: color.unwrap_or(SLICE_BLUE),
                        key,
                        key_frame: frame,
                        later_keys: Vec::new(),
                        user_data: UserData::default(),
                    })?;
                    created.push(CreatedRef::Slice { id, name: name.clone() });
                }
                [existing] => {
                    let mut slice = (*existing).clone();
                    let mut keys: BTreeMap<usize, SliceKey> = std::iter::once((slice.key_frame, slice.key.clone()))
                        .chain(slice.later_keys.iter().cloned())
                        .collect();
                    keys.insert(frame, key);
                    let mut keys = keys.into_iter();
                    if let Some((first_frame, first)) = keys.next() {
                        slice.key_frame = first_frame;
                        slice.key = first;
                    }
                    slice.later_keys = keys.collect();
                    if let Some(c) = color {
                        slice.color = c;
                    }
                    doc.update_slice(slice)?;
                }
                many => {
                    return Err(EngineError::invalid(format!(
                        "{} slices are named '{name}'; remove_slice them and add one again",
                        many.len()
                    )))
                }
            }
            Ok(())
        }
        Op::RemoveSlice { name } => {
            let ids: Vec<u32> = doc.slices().iter().filter(|s| &s.name == name).map(|s| s.id).collect();
            if ids.is_empty() {
                let names: Vec<&str> = doc.slices().iter().map(|s| s.name.as_str()).collect();
                return Err(EngineError::invalid(format!("No slice is named '{name}'"))
                    .with_details(serde_json::json!({ "slices": names })));
            }
            for id in ids {
                doc.remove_slice(id);
            }
            Ok(())
        }
        other => Err(EngineError::internal(format!("'{}' is not a sprite operation", other.name()))),
    }
}

fn check_bounds(what: &str, b: &Bounds) -> Result<(), EngineError> {
    if b.w == 0 || b.h == 0 || b.w > MAX_SLICE_SIDE || b.h > MAX_SLICE_SIDE {
        return Err(EngineError::invalid(format!(
            "{what} w and h must be 1..={MAX_SLICE_SIDE}, got {}x{}",
            b.w, b.h
        )));
    }
    if b.x.unsigned_abs() > COORD_LIMIT as u32 || b.y.unsigned_abs() > COORD_LIMIT as u32 {
        return Err(EngineError::invalid(format!(
            "{what} x and y must be -{COORD_LIMIT}..={COORD_LIMIT}, got {}, {}",
            b.x, b.y
        )));
    }
    Ok(())
}

fn slice_key(bounds: &Bounds, center: Option<&Bounds>, pivot: Option<[i32; 2]>) -> Result<SliceKey, EngineError> {
    check_bounds("Slice bounds", bounds)?;
    let center = match center {
        Some(c) => {
            check_bounds("Slice center", c)?;
            let fits = c.x >= 0
                && c.y >= 0
                && i64::from(c.x) + i64::from(c.w) <= i64::from(bounds.w)
                && i64::from(c.y) + i64::from(c.h) <= i64::from(bounds.h);
            if !fits {
                return Err(EngineError::invalid(format!(
                    "Slice center {{x: {}, y: {}, w: {}, h: {}}} must fit inside the {}x{} slice (it is relative to the slice's top-left corner)",
                    c.x, c.y, c.w, c.h, bounds.w, bounds.h
                )));
            }
            Some((c.x, c.y, c.w, c.h))
        }
        None => None,
    };
    let pivot = match pivot {
        Some([x, y]) if x.unsigned_abs() <= 2 * COORD_LIMIT as u32 && y.unsigned_abs() <= 2 * COORD_LIMIT as u32 => Some((x, y)),
        Some([x, y]) => {
            return Err(EngineError::invalid(format!(
                "Slice pivot must be within -{0}..={0}, got [{x}, {y}]",
                2 * COORD_LIMIT
            )))
        }
        None => None,
    };
    Ok(SliceKey {
        x: bounds.x,
        y: bounds.y,
        width: bounds.w,
        height: bounds.h,
        center,
        pivot,
    })
}
