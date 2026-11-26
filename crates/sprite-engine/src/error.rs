//! Structured engine errors. Every failure reaches the caller as `{ code, message, op_index?,
//! details? }`, never as a panic.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sprite_core::error::SpriteError;
use std::fmt;

/// Machine-readable error category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// A field is missing, malformed, or out of its allowed range.
    InvalidInput,
    /// No layer matches the reference. `details.layers` lists every layer.
    LayerNotFound,
    /// More than one layer has the referenced name. `details.layers` lists every layer.
    LayerAmbiguous,
    /// A frame index is past the last frame.
    FrameOutOfRange,
    /// No tag has the referenced name.
    TagNotFound,
    /// A size cap (canvas, frames, layers, pixel bytes) would be exceeded.
    LimitExceeded,
    /// The operation does not apply to this kind of layer.
    IncompatibleLayer,
    /// The operation needs a selection and there is none.
    NoSelection,
    /// Input bytes could not be decoded.
    DecodeFailed,
    /// There is nothing to undo or redo.
    HistoryEmpty,
    /// An engine bug. The document is unchanged.
    Internal,
}

/// An engine error, serialized as `{ code, message, op_index?, details? }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EngineError {
    /// Machine-readable category, such as `"invalid_input"` or `"layer_not_found"`.
    pub code: ErrorCode,
    /// What went wrong and how to fix it, written for the caller to read.
    pub message: String,
    /// Index of the failing operation within its batch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_index: Option<usize>,
    /// Extra structured data, such as the layer listing on a failed layer reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

impl EngineError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            op_index: None,
            details: None,
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidInput, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    /// Tags the error with the index of the operation that raised it, unless already tagged.
    pub fn at_op(mut self, index: usize) -> Self {
        self.op_index.get_or_insert(index);
        self
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = serde_json::to_value(self.code)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        match self.op_index {
            Some(i) => write!(f, "{code} (op {i}): {}", self.message),
            None => write!(f, "{code}: {}", self.message),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<SpriteError> for EngineError {
    fn from(err: SpriteError) -> Self {
        let message = err.to_string();
        match err {
            SpriteError::LimitExceeded { what, limit, requested } => Self::new(ErrorCode::LimitExceeded, message)
                .with_details(serde_json::json!({ "what": what, "limit": limit, "requested": requested })),
            SpriteError::LayerNotFound { .. } => Self::new(ErrorCode::LayerNotFound, message),
            SpriteError::IncompatibleLayerKind { .. } => Self::new(ErrorCode::IncompatibleLayer, message),
            SpriteError::FrameOutOfRange { frame, total } => Self::new(ErrorCode::FrameOutOfRange, message)
                .with_details(serde_json::json!({ "frame": frame, "frames": total })),
            SpriteError::CodecError { .. } => Self::new(ErrorCode::DecodeFailed, message),
            SpriteError::InvalidDimensions { .. }
            | SpriteError::LayerLocked { .. }
            | SpriteError::CannotDeleteLastFrame
            | SpriteError::TilesetNotFound { .. }
            | SpriteError::PaletteError { .. }
            | SpriteError::InvalidArgument { .. } => Self::new(ErrorCode::InvalidInput, message),
        }
    }
}
