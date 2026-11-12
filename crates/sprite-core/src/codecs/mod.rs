pub mod aseprite;
pub mod gif_codec;
pub mod png_atlas;
pub mod project;
pub mod svg_codec;

use crate::{document::Document, error::SpriteError};

/// Auto-detects file format from magic bytes or extension and loads a `Document`.
pub fn import_any_document(filename: &str, bytes: &[u8]) -> Result<Document, SpriteError> {
    let base_name = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(filename)
        .split('.')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("Imported");

    if bytes.starts_with(b"SPST") || bytes.starts_with(b"{") {
        return project::load_project_bytes(bytes);
    }
    if bytes.len() >= 6 && u16::from_le_bytes([bytes[4], bytes[5]]) == 0xA5E0 {
        return aseprite::decode_aseprite(base_name, bytes);
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png_atlas::import_png_document(base_name, bytes);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return gif_codec::decode_gif(base_name, bytes);
    }

    Err(SpriteError::CodecError {
        format: "auto".into(),
        message: format!("Unrecognized file signature for '{filename}' ({} bytes)", bytes.len()),
    })
}
