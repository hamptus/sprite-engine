use crate::{document::Document, error::SpriteError};
use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
use std::io::{Read, Write};

const PROJECT_MAGIC: &[u8; 5] = b"SPST\x01";
const MAX_PROJECT_DECOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

pub fn save_project_bytes(doc: &Document) -> Result<Vec<u8>, SpriteError> {
    let json = serde_json::to_vec(doc).map_err(|e| SpriteError::CodecError {
        format: "spritestudio".into(),
        message: format!("Failed to serialize project: {e}"),
    })?;
    let mut out = Vec::with_capacity(PROJECT_MAGIC.len() + json.len() / 2);
    out.extend_from_slice(PROJECT_MAGIC);
    let mut enc = ZlibEncoder::new(out, Compression::fast());
    enc.write_all(&json).map_err(|e| SpriteError::CodecError {
        format: "spritestudio".into(),
        message: format!("Compression failed: {e}"),
    })?;
    enc.finish().map_err(|e| SpriteError::CodecError {
        format: "spritestudio".into(),
        message: format!("Compression finalize failed: {e}"),
    })
}

pub fn load_project_bytes(bytes: &[u8]) -> Result<Document, SpriteError> {
    let doc: Document = if bytes.starts_with(PROJECT_MAGIC) {
        let dec = ZlibDecoder::new(&bytes[PROJECT_MAGIC.len()..]);
        let mut limited = dec.take(MAX_PROJECT_DECOMPRESSED_BYTES + 1);
        let mut json = Vec::new();
        limited
            .read_to_end(&mut json)
            .map_err(|e| SpriteError::CodecError {
                format: "spritestudio".into(),
                message: format!("Decompression failed: {e}"),
            })?;
        if json.len() as u64 > MAX_PROJECT_DECOMPRESSED_BYTES {
            return Err(SpriteError::CodecError {
                format: "spritestudio".into(),
                message: format!(
                    "Project exceeds maximum decompressed size ({} MiB)",
                    MAX_PROJECT_DECOMPRESSED_BYTES / (1024 * 1024)
                ),
            });
        }
        serde_json::from_slice(&json).map_err(|e| SpriteError::CodecError {
            format: "spritestudio".into(),
            message: format!("Invalid project JSON: {e}"),
        })?
    } else {
        if bytes.len() as u64 > MAX_PROJECT_DECOMPRESSED_BYTES {
            return Err(SpriteError::CodecError {
                format: "spritestudio".into(),
                message: format!(
                    "Uncompressed project exceeds maximum size ({} MiB)",
                    MAX_PROJECT_DECOMPRESSED_BYTES / (1024 * 1024)
                ),
            });
        }
        serde_json::from_slice(bytes).map_err(|e| SpriteError::CodecError {
            format: "spritestudio".into(),
            message: format!("Invalid uncompressed project JSON: {e}"),
        })?
    };

    doc.validate()?;
    Ok(doc)
}
