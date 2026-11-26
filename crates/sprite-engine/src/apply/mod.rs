//! Applies operations to a document. Each family of operations has its own module.

mod draw;
mod structure;

use crate::{error::EngineError, ops::Op, session::CreatedRef};
use sprite_core::document::Document;

/// Applies one operation to `doc`, recording anything it creates in `created`. On error `doc` may
/// be partly changed; callers apply batches to a copy and discard it on failure.
pub(crate) fn apply_op(doc: &mut Document, op: &Op, created: &mut Vec<CreatedRef>) -> Result<(), EngineError> {
    match op {
        Op::Pixels { .. }
        | Op::PixelsGrid { .. }
        | Op::Line { .. }
        | Op::Rect { .. }
        | Op::Ellipse { .. }
        | Op::Polygon { .. }
        | Op::Curve { .. }
        | Op::Fill { .. }
        | Op::Gradient { .. }
        | Op::Erase { .. } => {
            // The session does not hold a selection yet; selection operations will pass it here.
            draw::apply(doc, op, None)
        }
        _ => structure::apply(doc, op, created),
    }
}
