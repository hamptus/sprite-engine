//! Undo records. A record turns the document after an edit back into the document before it.
//!
//! A record holds the before document with its pixel buffers stripped, plus one slot per stripped
//! buffer. A slot either points at a buffer the after document still shares (same `Arc`), or at a
//! blob the record owns: the before-state of a cel, tilemap grid, tile, or reference image that the
//! edit replaced. So a one-pixel edit on a large sprite records one cel, not the sprite.
//!
//! Records also carry a fingerprint of the after document's structure. Reverting a record against
//! a document whose structure differs fails with `invalid_input`. Hosts revert records newest
//! first; reverting an older record past newer pixel-only edits is not detected.

use crate::error::EngineError;
use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
use serde::{Deserialize, Serialize};
use sprite_core::{
    canvas::CanvasBuffer,
    document::{CelData, Document, LayerId, ReferenceImage},
    error::{validate_buffer_dimensions, MAX_CEL_BYTES},
    tilemap::{TileGrid, TileRef},
};
use std::{
    collections::HashMap,
    io::{Read, Write},
    sync::Arc,
};

const RECORD_MAGIC: &[u8; 5] = b"SPUR\x01";
/// Largest serialized structure (the before document without pixels) a record may carry.
const MAX_META_BYTES: u64 = 32 * 1024 * 1024;
/// Bytes per tilemap cell in the blob stream: tile index (u32 LE) and a flip flags byte.
const GRID_CELL_BYTES: u64 = 5;

/// Where a buffer lives in a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Loc {
    Cel { layer: LayerId, frame: usize },
    Reference { layer: LayerId },
    Tile { tileset: u32, index: usize },
}

/// Where a stripped buffer's before-state comes from on revert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    /// A blob owned by the record.
    Blob(usize),
    /// A buffer the after document still holds at this location.
    Live(Loc),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Slot {
    loc: Loc,
    source: Source,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Blob {
    Image(Arc<CanvasBuffer>),
    Grid(Arc<TileGrid>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum BlobInfo {
    Image { width: u32, height: u32 },
    Grid { cols: u32, rows: u32 },
}

/// Serialized header of a record; blob bytes follow it.
#[derive(Serialize, Deserialize)]
struct Meta<D> {
    label: String,
    after_fingerprint: u64,
    structure: D,
    slots: Vec<Slot>,
    blobs: Vec<BlobInfo>,
}

/// One undoable step: reverting it restores the document as it was before the edit. Produced by
/// `Session::apply` and `Session::revert`; stored by the host, not by the session.
#[derive(Debug, Clone, PartialEq)]
pub struct UndoRecord {
    /// Human-readable description of the edit, such as `"add_layer + 2 more"`.
    pub label: String,
    after_fingerprint: u64,
    structure: Document,
    slots: Vec<Slot>,
    blobs: Vec<Blob>,
}

/// A buffer borrowed from a document during traversal.
enum BufRef<'a> {
    Image(&'a Arc<CanvasBuffer>),
    Grid(&'a Arc<TileGrid>),
}

impl BufRef<'_> {
    fn ptr(&self) -> *const () {
        match self {
            BufRef::Image(a) => Arc::as_ptr(a).cast(),
            BufRef::Grid(a) => Arc::as_ptr(a).cast(),
        }
    }
}

/// Every copy-on-write buffer of `doc` with its location, in a fixed order: layers in list order
/// (each cel, then the reference image), then tilesets in order (each tile).
fn buffers(doc: &Document) -> Vec<(Loc, BufRef<'_>)> {
    let mut out = Vec::new();
    for layer in doc.layers() {
        for (frame, cel) in layer.cels.iter().enumerate() {
            let loc = Loc::Cel { layer: layer.id, frame };
            match &cel.data {
                CelData::Image(a) => out.push((loc, BufRef::Image(a))),
                CelData::Tilemap(a) => out.push((loc, BufRef::Grid(a))),
                CelData::Empty | CelData::Linked { .. } => {}
            }
        }
        if let Some(r) = &layer.reference {
            out.push((Loc::Reference { layer: layer.id }, BufRef::Image(&r.buffer)));
        }
    }
    for ts in doc.tilesets() {
        for (index, tile) in ts.tiles.iter().enumerate() {
            out.push((Loc::Tile { tileset: ts.id, index }, BufRef::Image(tile)));
        }
    }
    out
}

fn placeholder_image() -> Arc<CanvasBuffer> {
    Arc::new(CanvasBuffer::new(1, 1).expect("a 1x1 buffer is always valid"))
}

fn placeholder_grid() -> Arc<TileGrid> {
    Arc::new(TileGrid {
        cols: 0,
        rows: 0,
        cells: Vec::new(),
    })
}

/// A copy of `doc` with every pixel buffer and tile grid replaced by a shared placeholder. Cloning
/// copies no pixels.
fn strip(doc: &Document) -> Document {
    let mut out = doc.clone();
    let image = placeholder_image();
    let grid = placeholder_grid();
    let layer_ids: Vec<LayerId> = out.layers().iter().map(|l| l.id).collect();
    for id in layer_ids {
        if let Some(layer) = out.layer_mut(id) {
            for cel in &mut layer.cels {
                match &mut cel.data {
                    CelData::Image(a) => *a = image.clone(),
                    CelData::Tilemap(a) => *a = grid.clone(),
                    CelData::Empty | CelData::Linked { .. } => {}
                }
            }
            if let Some(r) = &mut layer.reference {
                *r = ReferenceImage { buffer: image.clone() };
            }
        }
    }
    let tileset_ids: Vec<u32> = out.tilesets().iter().map(|t| t.id).collect();
    for id in tileset_ids {
        if let Some(ts) = out.tileset_mut(id) {
            for tile in &mut ts.tiles {
                *tile = image.clone();
            }
        }
    }
    out
}

/// FNV-1a hasher fed by the JSON serializer, so fingerprinting allocates no JSON text.
struct Fnv(u64);

impl Write for Fnv {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        for b in buf {
            self.0 = (self.0 ^ *b as u64).wrapping_mul(0x0100_0000_01b3);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// FNV-1a over the serialized structure of `doc` (pixels excluded).
pub(crate) fn fingerprint(doc: &Document) -> u64 {
    let mut hasher = Fnv(0xcbf2_9ce4_8422_2325);
    // Serializing a document cannot fail (all map keys are strings).
    let _ = serde_json::to_writer(&mut hasher, &strip(doc));
    hasher.0
}

fn mismatch() -> EngineError {
    EngineError::invalid(
        "This undo record does not match the sprite's current state; revert records newest first, on the sprite that produced them",
    )
}

impl UndoRecord {
    /// Builds the record that turns `after` back into `before`.
    pub(crate) fn capture(label: &str, before: &Document, after: &Document) -> Self {
        let mut live: HashMap<*const (), Loc> = HashMap::new();
        for (loc, buf) in buffers(after) {
            live.entry(buf.ptr()).or_insert(loc);
        }
        let mut owned: HashMap<*const (), usize> = HashMap::new();
        let mut blobs = Vec::new();
        let mut slots = Vec::new();
        for (loc, buf) in buffers(before) {
            let ptr = buf.ptr();
            let source = if let Some(&at) = live.get(&ptr) {
                Source::Live(at)
            } else {
                let idx = *owned.entry(ptr).or_insert_with(|| {
                    blobs.push(match buf {
                        BufRef::Image(a) => Blob::Image(a.clone()),
                        BufRef::Grid(a) => Blob::Grid(a.clone()),
                    });
                    blobs.len() - 1
                });
                Source::Blob(idx)
            };
            slots.push(Slot { loc, source });
        }
        Self {
            label: label.to_owned(),
            after_fingerprint: fingerprint(after),
            structure: strip(before),
            slots,
            blobs,
        }
    }

    /// Rebuilds the before document from this record and `current`, which must be the after
    /// document the record was captured against.
    pub(crate) fn restore(&self, current: &Document) -> Result<Document, EngineError> {
        if fingerprint(current) != self.after_fingerprint {
            return Err(mismatch());
        }
        let mut doc = self.structure.clone();
        let mut slots = self.slots.iter();
        let mut next = |loc: Loc| -> Result<Source, EngineError> {
            match slots.next() {
                Some(slot) if slot.loc == loc => Ok(slot.source),
                _ => Err(mismatch()),
            }
        };

        let layer_ids: Vec<LayerId> = doc.layers().iter().map(|l| l.id).collect();
        for id in layer_ids {
            let layer = doc.layer_mut(id).ok_or_else(mismatch)?;
            for (frame, cel) in layer.cels.iter_mut().enumerate() {
                let loc = Loc::Cel { layer: id, frame };
                match &mut cel.data {
                    CelData::Image(a) => *a = self.image(next(loc)?, current)?,
                    CelData::Tilemap(a) => *a = self.grid(next(loc)?, current)?,
                    CelData::Empty | CelData::Linked { .. } => {}
                }
            }
            if let Some(r) = &mut layer.reference {
                r.buffer = self.image(next(Loc::Reference { layer: id })?, current)?;
            }
        }
        let tileset_ids: Vec<u32> = doc.tilesets().iter().map(|t| t.id).collect();
        for id in tileset_ids {
            let ts = doc.tileset_mut(id).ok_or_else(mismatch)?;
            for (index, tile) in ts.tiles.iter_mut().enumerate() {
                *tile = self.image(next(Loc::Tile { tileset: id, index })?, current)?;
            }
        }
        if slots.next().is_some() {
            return Err(mismatch());
        }
        doc.validate().map_err(|_| mismatch())?;
        Ok(doc)
    }

    fn image(&self, source: Source, current: &Document) -> Result<Arc<CanvasBuffer>, EngineError> {
        match source {
            Source::Blob(i) => match self.blobs.get(i) {
                Some(Blob::Image(a)) => Ok(a.clone()),
                _ => Err(mismatch()),
            },
            Source::Live(loc) => match find_live(current, loc) {
                Some(BufRef::Image(a)) => Ok(a.clone()),
                _ => Err(mismatch()),
            },
        }
    }

    fn grid(&self, source: Source, current: &Document) -> Result<Arc<TileGrid>, EngineError> {
        match source {
            Source::Blob(i) => match self.blobs.get(i) {
                Some(Blob::Grid(a)) => Ok(a.clone()),
                _ => Err(mismatch()),
            },
            Source::Live(loc) => match find_live(current, loc) {
                Some(BufRef::Grid(a)) => Ok(a.clone()),
                _ => Err(mismatch()),
            },
        }
    }

    /// Serializes the record, zlib-compressed. Blob pixels are written raw after a JSON header.
    pub fn to_bytes(&self) -> Vec<u8> {
        let meta = Meta {
            label: self.label.clone(),
            after_fingerprint: self.after_fingerprint,
            structure: &self.structure,
            slots: self.slots.clone(),
            blobs: self
                .blobs
                .iter()
                .map(|b| match b {
                    Blob::Image(a) => BlobInfo::Image {
                        width: a.width(),
                        height: a.height(),
                    },
                    Blob::Grid(a) => BlobInfo::Grid { cols: a.cols, rows: a.rows },
                })
                .collect(),
        };
        // Serializing these types cannot fail (all map keys are strings). An empty header would
        // make `from_bytes` reject the record rather than panic here.
        let meta_json = serde_json::to_vec(&meta).unwrap_or_default();
        let mut out = RECORD_MAGIC.to_vec();
        let mut enc = ZlibEncoder::new(&mut out, Compression::default());
        // Writing into a Vec cannot fail.
        let _ = enc.write_all(&(meta_json.len() as u32).to_le_bytes());
        let _ = enc.write_all(&meta_json);
        for blob in &self.blobs {
            match blob {
                Blob::Image(a) => {
                    let _ = enc.write_all(a.raw_rgba());
                }
                Blob::Grid(a) => {
                    let mut buf = Vec::with_capacity(a.cells.len() * GRID_CELL_BYTES as usize);
                    for cell in &a.cells {
                        buf.extend_from_slice(&cell.index.to_le_bytes());
                        buf.push(cell.flip_x as u8 | (cell.flip_y as u8) << 1 | (cell.flip_diag as u8) << 2);
                    }
                    let _ = enc.write_all(&buf);
                }
            }
        }
        let _ = enc.finish();
        out
    }

    /// Parses bytes from `to_bytes`. Malformed or oversized input fails with `invalid_input`.
    pub fn from_bytes(bytes: &[u8]) -> Result<UndoRecord, EngineError> {
        let bad = |why: &str| EngineError::invalid(format!("Invalid undo record: {why}"));
        let body = bytes.strip_prefix(RECORD_MAGIC.as_slice()).ok_or_else(|| bad("wrong header"))?;
        let mut dec = ZlibDecoder::new(body);
        let mut len_bytes = [0u8; 4];
        dec.read_exact(&mut len_bytes).map_err(|_| bad("truncated"))?;
        let meta_len = u32::from_le_bytes(len_bytes) as u64;
        if meta_len > MAX_META_BYTES {
            return Err(bad("header too large"));
        }
        let meta_json = read_exact_len(&mut dec, meta_len).ok_or_else(|| bad("truncated header"))?;
        let meta: Meta<Document> = serde_json::from_slice(&meta_json).map_err(|e| bad(&e.to_string()))?;

        let mut budget = MAX_CEL_BYTES;
        let mut blobs = Vec::with_capacity(meta.blobs.len().min(1 << 16));
        for info in &meta.blobs {
            match *info {
                BlobInfo::Image { width, height } => {
                    validate_buffer_dimensions(width, height).map_err(|_| bad("blob size"))?;
                    let len = width as u64 * height as u64 * 4;
                    budget = budget.checked_sub(len).ok_or_else(|| bad("blobs too large"))?;
                    let pixels = read_exact_len(&mut dec, len).ok_or_else(|| bad("truncated blob"))?;
                    let buf = CanvasBuffer::from_rgba_vec(width, height, pixels).map_err(|_| bad("blob size"))?;
                    blobs.push(Blob::Image(Arc::new(buf)));
                }
                BlobInfo::Grid { cols, rows } => {
                    validate_buffer_dimensions(cols, rows).map_err(|_| bad("grid size"))?;
                    let cells_len = cols as u64 * rows as u64;
                    let len = cells_len * GRID_CELL_BYTES;
                    budget = budget.checked_sub(len).ok_or_else(|| bad("blobs too large"))?;
                    let raw = read_exact_len(&mut dec, len).ok_or_else(|| bad("truncated blob"))?;
                    let cells = raw
                        .chunks_exact(GRID_CELL_BYTES as usize)
                        .map(|c| TileRef {
                            index: u32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                            flip_x: c[4] & 1 != 0,
                            flip_y: c[4] & 2 != 0,
                            flip_diag: c[4] & 4 != 0,
                        })
                        .collect();
                    blobs.push(Blob::Grid(Arc::new(TileGrid { cols, rows, cells })));
                }
            }
        }
        let mut trailing = [0u8; 1];
        if dec.read(&mut trailing).map_err(|_| bad("corrupt data"))? != 0 {
            return Err(bad("trailing data"));
        }
        Ok(UndoRecord {
            label: meta.label,
            after_fingerprint: meta.after_fingerprint,
            structure: meta.structure,
            slots: meta.slots,
            blobs,
        })
    }
}

/// Reads exactly `len` bytes, growing the buffer as data arrives so a hostile length cannot force
/// a large allocation up front.
fn read_exact_len(reader: &mut impl Read, len: u64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    reader.take(len).read_to_end(&mut out).ok()?;
    (out.len() as u64 == len).then_some(out)
}

fn find_live(doc: &Document, loc: Loc) -> Option<BufRef<'_>> {
    match loc {
        Loc::Cel { layer, frame } => match &doc.layer(layer)?.cels.get(frame)?.data {
            CelData::Image(a) => Some(BufRef::Image(a)),
            CelData::Tilemap(a) => Some(BufRef::Grid(a)),
            CelData::Empty | CelData::Linked { .. } => None,
        },
        Loc::Reference { layer } => doc.layer(layer)?.reference.as_ref().map(|r| BufRef::Image(&r.buffer)),
        Loc::Tile { tileset, index } => doc.tileset(tileset)?.tiles.get(index).map(BufRef::Image),
    }
}
