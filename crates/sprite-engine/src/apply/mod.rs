//! Applies operations to a document. Each family of operations has its own module.

mod structure;

use crate::{error::EngineError, ops::Op, session::CreatedRef};
use sprite_core::document::Document;

/// Applies one operation to `doc`, recording anything it creates in `created`. On error `doc` may
/// be partly changed; callers apply batches to a copy and discard it on failure.
pub(crate) fn apply_op(doc: &mut Document, op: &Op, created: &mut Vec<CreatedRef>) -> Result<(), EngineError> {
    structure::apply(doc, op, created)
}
