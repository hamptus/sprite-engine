use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MIN_CANVAS_DIM: u32 = 1;
pub const MAX_CANVAS_DIM: u32 = 4096;

#[derive(Debug, Error, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpriteError {
    #[error("Invalid canvas dimensions {width}x{height} (must be {MIN_CANVAS_DIM}..={MAX_CANVAS_DIM})")]
    InvalidDimensions { width: u32, height: u32 },

    #[error("Layer {layer_id} not found")]
    LayerNotFound { layer_id: u32 },

    #[error("Layer '{name}' is locked or hidden")]
    LayerLocked { name: String },

    #[error("Layer {layer_id} has incompatible kind for this operation")]
    IncompatibleLayerKind { layer_id: u32 },

    #[error("Frame index {frame} out of range (total frames: {total})")]
    FrameOutOfRange { frame: usize, total: usize },

    #[error("Cannot delete the last remaining frame in a document")]
    CannotDeleteLastFrame,

    #[error("Tileset {tileset_id} not found")]
    TilesetNotFound { tileset_id: u32 },

    #[error("Palette error: {message}")]
    PaletteError { message: String },

    #[error("Codec error ({format}): {message}")]
    CodecError { format: String, message: String },

    #[error("Invalid argument: {message}")]
    InvalidArgument { message: String },
}

pub fn validate_dimensions(width: u32, height: u32) -> Result<(), SpriteError> {
    if !(MIN_CANVAS_DIM..=MAX_CANVAS_DIM).contains(&width)
        || !(MIN_CANVAS_DIM..=MAX_CANVAS_DIM).contains(&height)
    {
        return Err(SpriteError::InvalidDimensions { width, height });
    }
    Ok(())
}
