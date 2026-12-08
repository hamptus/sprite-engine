//! Headless sprite engine: JSON operations applied to a `sprite-core` document in atomic batches.
//!
//! A [`session::Session`] owns one document. [`session::Session::apply`] runs a batch of
//! [`ops::Op`] values and returns an [`record::UndoRecord`] that the host stores; the session
//! keeps no history of its own.

pub mod apply;
pub mod error;
pub mod export;
mod font;
pub mod lint;
pub mod ops;
pub mod read;
pub mod record;
pub mod refs;
pub mod render;
pub mod schema;
pub mod session;
#[cfg(target_arch = "wasm32")]
pub mod wasm;

pub use error::{EngineError, ErrorCode};
pub use ops::Op;
pub use record::UndoRecord;
pub use session::Session;
