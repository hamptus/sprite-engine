use crate::{document::Document, error::SpriteError};
use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
use std::io::{BufReader, BufWriter, Read};

const PROJECT_MAGIC: &[u8; 5] = b"SPST\x01";
const MAX_PROJECT_DECOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

/// Size of each piece `save_project_chunks` returns (the last may be shorter).
pub const PROJECT_CHUNK_BYTES: usize = 1024 * 1024;

/// Saves a project: `PROJECT_MAGIC` then zlib-compressed JSON. See `save_project_chunks`.
pub fn save_project_bytes(doc: &Document) -> Result<Vec<u8>, SpriteError> {
    Ok(save_project_chunks(doc)?.concat())
}

/// Saves a project as consecutive pieces of `PROJECT_CHUNK_BYTES`; joined, they are the bytes
/// `save_project_bytes` returns. The JSON is written straight into the compressor and the
/// compressed bytes into fixed-size pieces, so neither the uncompressed text (about 43 MB at the
/// 32 MB pixel cap) nor a growing output buffer is ever held. That matters in WebAssembly, whose
/// memory never shrinks once grown.
pub fn save_project_chunks(doc: &Document) -> Result<Vec<Vec<u8>>, SpriteError> {
    let mut out = ChunkWriter::default();
    std::io::Write::write_all(&mut out, PROJECT_MAGIC).map_err(compress_error)?;
    let enc = ZlibEncoder::new(out, Compression::fast());
    // Serializers make many small writes; batch them before they reach the compressor.
    let mut writer = BufWriter::with_capacity(64 * 1024, enc);
    serde_json::to_writer(&mut writer, doc).map_err(|e| SpriteError::CodecError {
        format: "spritestudio".into(),
        message: format!("Failed to serialize project: {e}"),
    })?;
    let enc = writer.into_inner().map_err(|e| compress_error(e.into_error()))?;
    let out = enc.finish().map_err(compress_error)?;
    Ok(out.into_chunks())
}

fn compress_error(e: std::io::Error) -> SpriteError {
    SpriteError::CodecError {
        format: "spritestudio".into(),
        message: format!("Compression failed: {e}"),
    }
}

/// Collects written bytes in pieces of `PROJECT_CHUNK_BYTES`.
#[derive(Default)]
struct ChunkWriter {
    full: Vec<Vec<u8>>,
    current: Vec<u8>,
}

impl ChunkWriter {
    fn into_chunks(mut self) -> Vec<Vec<u8>> {
        if !self.current.is_empty() {
            self.current.shrink_to_fit();
            self.full.push(self.current);
        }
        self.full
    }
}

impl std::io::Write for ChunkWriter {
    fn write(&mut self, mut buf: &[u8]) -> std::io::Result<usize> {
        let n = buf.len();
        while !buf.is_empty() {
            if self.current.capacity() == 0 {
                self.current.reserve_exact(PROJECT_CHUNK_BYTES);
            }
            let take = (PROJECT_CHUNK_BYTES - self.current.len()).min(buf.len());
            self.current.extend_from_slice(&buf[..take]);
            buf = &buf[take..];
            if self.current.len() == PROJECT_CHUNK_BYTES {
                self.full.push(std::mem::take(&mut self.current));
            }
        }
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The error for a project whose JSON passes `MAX_PROJECT_DECOMPRESSED_BYTES`.
fn too_large(what: &str) -> SpriteError {
    SpriteError::CodecError {
        format: "spritestudio".into(),
        message: format!(
            "{what} exceeds maximum decompressed size ({} MiB)",
            MAX_PROJECT_DECOMPRESSED_BYTES / (1024 * 1024)
        ),
    }
}

/// Loads a project saved by `save_project_bytes` (or uncompressed project JSON). The JSON is parsed
/// as it is decompressed, never held whole, and reading stops after
/// `MAX_PROJECT_DECOMPRESSED_BYTES`.
pub fn load_project_bytes(bytes: &[u8]) -> Result<Document, SpriteError> {
    let doc: Document = if bytes.starts_with(PROJECT_MAGIC) {
        let dec = ZlibDecoder::new(&bytes[PROJECT_MAGIC.len()..]);
        let mut limited = LimitedReader {
            inner: dec,
            left: MAX_PROJECT_DECOMPRESSED_BYTES,
            exceeded: false,
        };
        let parsed = serde_json::from_reader(BufReader::with_capacity(64 * 1024, &mut limited));
        if limited.exceeded {
            return Err(too_large("Project"));
        }
        parsed.map_err(|e| SpriteError::CodecError {
            format: "spritestudio".into(),
            message: if e.is_io() { format!("Decompression failed: {e}") } else { format!("Invalid project JSON: {e}") },
        })?
    } else {
        if bytes.len() as u64 > MAX_PROJECT_DECOMPRESSED_BYTES {
            return Err(too_large("Uncompressed project"));
        }
        serde_json::from_slice(bytes).map_err(|e| SpriteError::CodecError {
            format: "spritestudio".into(),
            message: format!("Invalid uncompressed project JSON: {e}"),
        })?
    };

    doc.validate()?;
    Ok(doc)
}

/// A reader that fails once more than `left` bytes have been read, and remembers that it did, so
/// the caller can report the size limit rather than the parse error it causes.
struct LimitedReader<R> {
    inner: R,
    left: u64,
    exceeded: bool,
}

impl<R: Read> Read for LimitedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // Read one byte past the limit, so a project of exactly the limit still loads.
        let want = buf.len().min(usize::try_from(self.left.saturating_add(1)).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..want])?;
        if n as u64 > self.left {
            self.exceeded = true;
            return Err(std::io::Error::other("project exceeds the decompressed size limit"));
        }
        self.left -= n as u64;
        Ok(n)
    }
}
