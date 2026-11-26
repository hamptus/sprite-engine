use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

pub const MIN_CANVAS_DIM: u32 = 1;
/// Largest sprite width or height.
pub const MAX_CANVAS_DIM: u32 = 1024;
/// Most frames a sprite may have.
pub const MAX_FRAMES: usize = 512;
/// Most layers (of any kind, groups included) a sprite may have.
pub const MAX_LAYERS: usize = 256;
/// Most RGBA bytes of pixel data a sprite may hold across its image cels, tileset tiles, and
/// reference images. See `Document::cel_pixel_bytes`.
pub const MAX_CEL_BYTES: u64 = 32 * 1024 * 1024;
/// Largest width or height of a scratch or export buffer (sprite sheets, scaled exports, rotation
/// padding). Sprite dimensions are capped separately by `MAX_CANVAS_DIM`.
pub const MAX_BUFFER_DIM: u32 = 2048;
/// Default byte budget of undo history: cel data kept alive by older states beyond what the
/// current document holds. See `HistoryStack::retained_bytes`.
pub const MAX_HISTORY_BYTES: u64 = 16 * 1024 * 1024;

/// Names used in `SpriteError::LimitExceeded::what`.
pub const LIMIT_FRAMES: &str = "frames";
pub const LIMIT_LAYERS: &str = "layers";
pub const LIMIT_CEL_BYTES: &str = "cel pixel bytes";
pub const LIMIT_BUFFER_DIM: &str = "buffer dimension";
pub const LIMIT_SPRITE_DIM: &str = "sprite dimension";
pub const LIMIT_SHEET_FRAMES: &str = "sheet frames";
pub const LIMIT_EXPORT_PIXELS: &str = "export pixels";
pub const LIMIT_EXPORT_BYTES: &str = "export bytes";
/// Most bytes one export may return across all its files.
pub const MAX_EXPORT_BYTES: u64 = 64 * 1024 * 1024;

/// Name of a capped quantity. The alias keeps serde from treating the field as borrowed from the
/// input, so `SpriteError` still deserializes from any input lifetime.
pub type LimitName = &'static str;

#[derive(Debug, Error, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpriteError {
    #[error("Invalid canvas dimensions {width}x{height} (must be {MIN_CANVAS_DIM}..={MAX_CANVAS_DIM})")]
    InvalidDimensions { width: u32, height: u32 },

    #[error("Limit exceeded for {what}: requested {requested}, maximum is {limit}")]
    LimitExceeded {
        #[serde(deserialize_with = "deserialize_limit_name")]
        what: LimitName,
        limit: u64,
        requested: u64,
    },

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

impl SpriteError {
    pub fn limit(what: &'static str, limit: u64, requested: u64) -> Self {
        Self::LimitExceeded { what, limit, requested }
    }
}

/// Maps a serialized limit name back to its static name, so `LimitExceeded` round-trips.
fn deserialize_limit_name<'de, D: Deserializer<'de>>(deserializer: D) -> Result<LimitName, D::Error> {
    let name = String::deserialize(deserializer)?;
    Ok([LIMIT_FRAMES, LIMIT_LAYERS, LIMIT_CEL_BYTES, LIMIT_BUFFER_DIM, LIMIT_SPRITE_DIM, LIMIT_SHEET_FRAMES, LIMIT_EXPORT_PIXELS, LIMIT_EXPORT_BYTES]
        .into_iter()
        .find(|known| *known == name)
        .unwrap_or("unknown"))
}

/// Checks sprite dimensions against `MIN_CANVAS_DIM..=MAX_CANVAS_DIM`.
pub fn validate_dimensions(width: u32, height: u32) -> Result<(), SpriteError> {
    if !(MIN_CANVAS_DIM..=MAX_CANVAS_DIM).contains(&width)
        || !(MIN_CANVAS_DIM..=MAX_CANVAS_DIM).contains(&height)
    {
        return Err(SpriteError::InvalidDimensions { width, height });
    }
    Ok(())
}

/// Checks scratch or export buffer dimensions: zero is `InvalidDimensions`, anything over
/// `MAX_BUFFER_DIM` is `LimitExceeded`.
pub fn validate_buffer_dimensions(width: u32, height: u32) -> Result<(), SpriteError> {
    if width < MIN_CANVAS_DIM || height < MIN_CANVAS_DIM {
        return Err(SpriteError::InvalidDimensions { width, height });
    }
    let largest = width.max(height);
    if largest > MAX_BUFFER_DIM {
        return Err(SpriteError::limit(LIMIT_BUFFER_DIM, MAX_BUFFER_DIM as u64, largest as u64));
    }
    Ok(())
}

/// Checks that `requested` RGBA bytes of sprite pixel data fit within `MAX_CEL_BYTES`.
pub fn check_cel_bytes(requested: u64) -> Result<(), SpriteError> {
    if requested > MAX_CEL_BYTES {
        return Err(SpriteError::limit(LIMIT_CEL_BYTES, MAX_CEL_BYTES, requested));
    }
    Ok(())
}

/// Checks that a sprite may hold `requested` frames.
pub fn check_frames(requested: usize) -> Result<(), SpriteError> {
    if requested > MAX_FRAMES {
        return Err(SpriteError::limit(LIMIT_FRAMES, MAX_FRAMES as u64, requested as u64));
    }
    Ok(())
}

/// Checks that a sprite may hold `requested` layers.
pub fn check_layers(requested: usize) -> Result<(), SpriteError> {
    if requested > MAX_LAYERS {
        return Err(SpriteError::limit(LIMIT_LAYERS, MAX_LAYERS as u64, requested as u64));
    }
    Ok(())
}
