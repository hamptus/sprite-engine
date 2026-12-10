use crate::{
    blend::BlendMode,
    canvas::CanvasBuffer,
    color::Rgba,
    document::{
        Cel, CelData, CelExtra, ColorMode, ColorProfile, Document, ExternalFile, Frame, FrameTag,
        tile_grid_bytes, GridConfig, Layer, LayerId, LayerKind, PlaybackDirection, RawChunk, Slice,
        SliceKey,
    },
    error::{check_cel_bytes, check_frames, check_layers, validate_buffer_dimensions, validate_dimensions, SpriteError},
    palette::Palette,
    tilemap::{
        ExternalTilesetRef, TileGrid, TileRef, Tileset, ASE_TILE_FLIP_DIAG, ASE_TILE_FLIP_X,
        ASE_TILE_FLIP_Y, ASE_TILE_INDEX_MASK,
    },
    userdata::{PropertyMap, PropertyValue, UserData},
};
use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::sync::Arc;

const ASE_FILE_MAGIC: u16 = 0xA5E0;
const ASE_FRAME_MAGIC: u16 = 0xF1FA;

const CHUNK_OLD_PALETTE_A: u16 = 0x0004;
const CHUNK_OLD_PALETTE_B: u16 = 0x0011;
const CHUNK_LAYER: u16 = 0x2004;
const CHUNK_CEL: u16 = 0x2005;
const CHUNK_CEL_EXTRA: u16 = 0x2006;
const CHUNK_COLOR_PROFILE: u16 = 0x2007;
const CHUNK_EXTERNAL_FILES: u16 = 0x2008;
const CHUNK_TAGS: u16 = 0x2018;
const CHUNK_PALETTE: u16 = 0x2019;
const CHUNK_USER_DATA: u16 = 0x2020;
const CHUNK_SLICE: u16 = 0x2022;
const CHUNK_TILESET: u16 = 0x2023;

const MAX_DECOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

const HEADER_FLAG_LAYER_OPACITY: u32 = 1;
const HEADER_FLAG_GROUP_BLEND: u32 = 2;
const HEADER_FLAG_LAYER_UUID: u32 = 4;

const LAYER_FLAG_LOCK_MOVEMENT: u16 = 4;
const LAYER_FLAG_BACKGROUND: u16 = 8;
const LAYER_FLAG_REFERENCE: u16 = 64;

const MAX_PALETTE_ENTRIES: usize = 4096;
/// The old palette chunks (0x0004, 0x0011) describe at most 256 entries.
const OLD_PALETTE_MAX_ENTRIES: usize = 256;
const MAX_TILES_PER_TILESET: usize = 4096;

/// Color for a slice whose chunk has no user data chunk after it. Aseprite 1.3.18 reads such a
/// slice with a fully transparent color (Lua `slice.color` and the sheet JSON agree).
const DEFAULT_SLICE_COLOR: Rgba = Rgba::TRANSPARENT;

const TILESET_FLAG_EXTERNAL: u32 = 1;
const TILESET_FLAG_TILES_INSIDE: u32 = 2;

const COLOR_PROFILE_ICC: u16 = 2;
const EXTERNAL_KIND_EXTENSION: u8 = 2;

fn ase_err(msg: impl Into<String>) -> SpriteError {
    SpriteError::CodecError {
        format: "aseprite".into(),
        message: msg.into(),
    }
}

fn zlib_compress(data: &[u8]) -> Result<Vec<u8>, SpriteError> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(data)
        .map_err(|e| ase_err(format!("zlib compress failed: {e}")))?;
    enc.finish()
        .map_err(|e| ase_err(format!("zlib finish failed: {e}")))
}

/// What `zlib_decompress` does when a stream inflates past the expected size.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ExtraBytes {
    /// The format fixes the size, so more data is a corrupt or malicious chunk.
    Reject,
    /// Only the first `expected` bytes are used (a tileset truncated to the tile cap).
    Ignore,
}

/// Inflates a chunk whose inflated size the format fixes. The output buffer is allocated once at
/// `expected + 1` bytes and never grows, so a zlib bomb costs at most that much memory. The caller
/// validates `expected` against the sprite caps first. A shorter result is returned as is; the
/// caller's own length checks report it.
fn zlib_decompress(compressed: &[u8], expected: usize, extra: ExtraBytes) -> Result<Vec<u8>, SpriteError> {
    if expected as u64 > MAX_DECOMPRESSED_BYTES {
        return Err(ase_err(format!("Chunk expects {expected} inflated bytes, over the 64 MiB safety cap")));
    }
    let mut dec = ZlibDecoder::new(compressed);
    let mut out = vec![0u8; expected + 1];
    let mut filled = 0usize;
    while filled < out.len() {
        let n = dec
            .read(&mut out[filled..])
            .map_err(|e| ase_err(format!("zlib decompress failed: {e}")))?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    if filled > expected {
        if extra == ExtraBytes::Reject {
            return Err(ase_err(format!("zlib stream inflates past its declared {expected} bytes")));
        }
        filled = expected;
    }
    out.truncate(filled);
    Ok(out)
}

struct BinReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], SpriteError> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| ase_err("Binary offset overflow"))?;
        if end > self.buf.len() {
            return Err(ase_err(format!(
                "Unexpected EOF at byte {} reading {} bytes (len {})",
                self.pos,
                n,
                self.buf.len()
            )));
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, SpriteError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, SpriteError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn i16(&mut self) -> Result<i16, SpriteError> {
        let b = self.take(2)?;
        Ok(i16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, SpriteError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i32(&mut self) -> Result<i32, SpriteError> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, SpriteError> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(u64::from_le_bytes(a))
    }

    fn array16(&mut self) -> Result<[u8; 16], SpriteError> {
        let b = self.take(16)?;
        let mut a = [0u8; 16];
        a.copy_from_slice(b);
        Ok(a)
    }

    fn string(&mut self) -> Result<String, SpriteError> {
        let len = self.u16()? as usize;
        let bytes = self.take(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }
}

struct BinWriter {
    buf: Vec<u8>,
}

impl BinWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn zeros(&mut self, count: usize) {
        self.buf.resize(self.buf.len() + count, 0);
    }

    fn bytes(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    fn string(&mut self, s: &str) {
        let b = s.as_bytes();
        let len = b.len().min(u16::MAX as usize);
        self.u16(len as u16);
        self.bytes(&b[..len]);
    }
}

fn write_chunk(frame_chunks: &mut Vec<u8>, chunk_type: u16, payload: &[u8]) {
    let total = (6 + payload.len()) as u32;
    frame_chunks.extend_from_slice(&total.to_le_bytes());
    frame_chunks.extend_from_slice(&chunk_type.to_le_bytes());
    frame_chunks.extend_from_slice(payload);
}

/// Chunks of one frame being encoded.
struct FrameChunks {
    payload: Vec<u8>,
    count: u32,
}

impl FrameChunks {
    fn new() -> Self {
        Self {
            payload: Vec::new(),
            count: 0,
        }
    }

    fn push(&mut self, chunk_type: u16, data: &[u8]) {
        write_chunk(&mut self.payload, chunk_type, data);
        self.count += 1;
    }

    fn push_user_data(&mut self, ud: &UserData, ext_ids: &BTreeMap<String, u32>) {
        self.push(CHUNK_USER_DATA, &write_user_data(ud, ext_ids));
    }
}

// ---------------------------------------------------------------------------------------------
// User data (0x2020)
// ---------------------------------------------------------------------------------------------

const UD_HAS_TEXT: u32 = 1;
const UD_HAS_COLOR: u32 = 2;
const UD_HAS_PROPERTIES: u32 = 4;
const MAX_PROPERTY_DEPTH: usize = 128;

/// Upper bounds on user data work for one file, so hostile property counts cannot exhaust memory
/// or time. Counts are also checked against the bytes left before any element is read.
const MAX_PROPERTY_ELEMENTS: usize = 1 << 20;
const MAX_USER_DATA_BYTES: usize = 16 * 1024 * 1024;

struct PropertyBudget {
    elements_left: usize,
    bytes_left: usize,
    /// Float and double properties that were NaN or infinite and were replaced with 0.
    non_finite: usize,
}

impl PropertyBudget {
    fn new() -> Self {
        Self {
            elements_left: MAX_PROPERTY_ELEMENTS,
            bytes_left: MAX_USER_DATA_BYTES,
            non_finite: 0,
        }
    }

    fn charge_bytes(&mut self, n: usize) -> Result<(), SpriteError> {
        self.bytes_left = self.bytes_left.checked_sub(n).ok_or_else(|| {
            ase_err(format!(
                "User data exceeds the {} MiB per-file budget",
                MAX_USER_DATA_BYTES / (1024 * 1024)
            ))
        })?;
        Ok(())
    }

    /// `value`, or 0 (counted in `non_finite`) when it is NaN or infinite.
    fn finite(&mut self, value: f64) -> f64 {
        if value.is_finite() {
            value
        } else {
            self.non_finite += 1;
            0.0
        }
    }

    fn charge_element(&mut self) -> Result<(), SpriteError> {
        self.elements_left = self.elements_left.checked_sub(1).ok_or_else(|| {
            ase_err(format!(
                "User data exceeds the {MAX_PROPERTY_ELEMENTS} property element per-file budget"
            ))
        })?;
        Ok(())
    }
}

/// Rejects a count that cannot fit in the bytes left, given the smallest encoding of one item.
fn check_count(count: usize, remaining: usize, min_size: usize, what: &str) -> Result<(), SpriteError> {
    if count > remaining / min_size.max(1) {
        return Err(ase_err(format!(
            "{what} count {count} cannot fit in the {remaining} bytes left"
        )));
    }
    Ok(())
}

/// Smallest number of bytes a value of property type `ty` takes, or `None` for unknown types.
fn property_min_size(ty: u16) -> Option<usize> {
    Some(match ty {
        0x0001..=0x0003 => 1,
        0x0004 | 0x0005 | 0x000D => 2,
        0x0006 | 0x0007 | 0x000A | 0x000B | 0x0012 => 4,
        0x0011 => 6,
        0x0008 | 0x0009 | 0x000C | 0x000E | 0x000F => 8,
        0x0010 | 0x0013 => 16,
        _ => return None,
    })
}

fn read_user_data(
    r: &mut BinReader,
    ext_names: &BTreeMap<u32, String>,
    budget: &mut PropertyBudget,
    warnings: &mut Warnings,
) -> Result<UserData, SpriteError> {
    budget.charge_bytes(r.remaining())?;
    let non_finite_before = budget.non_finite;
    let flags = r.u32()?;
    let mut ud = UserData::default();
    if flags & UD_HAS_TEXT != 0 {
        ud.text = Some(r.string()?);
    }
    if flags & UD_HAS_COLOR != 0 {
        let c = r.take(4)?;
        ud.color = Some(Rgba::new(c[0], c[1], c[2], c[3]));
    }
    if flags & UD_HAS_PROPERTIES != 0 {
        let size = r.u32()? as usize;
        if size < 8 {
            return Err(ase_err(format!("User data properties size {size} is below 8")));
        }
        let block = r.take(size - 4)?;
        let mut pr = BinReader::new(block);
        let map_count = pr.u32()? as usize;
        // Each map has at least a key and a property count.
        check_count(map_count, pr.remaining(), 8, "Properties map")?;
        for _ in 0..map_count {
            let key = pr.u32()?;
            let count = pr.u32()? as usize;
            let map = read_property_map(&mut pr, count, 0, budget)?;
            if key == 0 {
                ud.properties.push((String::new(), map));
            } else if let Some(name) = ext_names.get(&key) {
                ud.properties.push((name.clone(), map));
            } else {
                warnings.push(format!(
                    "Properties for unknown extension entry {key} dropped (no external files entry)"
                ));
            }
        }
    }
    let replaced = budget.non_finite - non_finite_before;
    if replaced > 0 {
        warnings.push(format!(
            "{replaced} float user data propert{} NaN or infinite and set to 0",
            if replaced == 1 { "y was" } else { "ies were" }
        ));
    }
    Ok(ud)
}

fn read_property_map(
    r: &mut BinReader,
    count: usize,
    depth: usize,
    budget: &mut PropertyBudget,
) -> Result<PropertyMap, SpriteError> {
    // Each property has a name length, a type, and at least one value byte.
    check_count(count, r.remaining(), 5, "Property")?;
    let mut map = PropertyMap::new();
    for _ in 0..count {
        let name = r.string()?;
        let ty = r.u16()?;
        let value = read_property_value(r, ty, depth, budget)?;
        map.insert(name, value);
    }
    Ok(map)
}

fn read_property_value(
    r: &mut BinReader,
    ty: u16,
    depth: usize,
    budget: &mut PropertyBudget,
) -> Result<PropertyValue, SpriteError> {
    if depth > MAX_PROPERTY_DEPTH {
        return Err(ase_err("User data properties nested deeper than 128 levels"));
    }
    budget.charge_element()?;
    Ok(match ty {
        0x0001 => PropertyValue::Bool(r.u8()? != 0),
        0x0002 => PropertyValue::Int8(r.u8()? as i8),
        0x0003 => PropertyValue::Uint8(r.u8()?),
        0x0004 => PropertyValue::Int16(r.i16()?),
        0x0005 => PropertyValue::Uint16(r.u16()?),
        0x0006 => PropertyValue::Int32(r.i32()?),
        0x0007 => PropertyValue::Uint32(r.u32()?),
        0x0008 => PropertyValue::Int64(r.u64()? as i64),
        0x0009 => PropertyValue::Uint64(r.u64()?),
        0x000A => PropertyValue::Fixed(r.i32()?),
        // NaN and infinity have no JSON form, so a project holding them could not be loaded again.
        0x000B => PropertyValue::Float(budget.finite(f32::from_bits(r.u32()?) as f64) as f32),
        0x000C => PropertyValue::Double(budget.finite(f64::from_bits(r.u64()?))),
        0x000D => PropertyValue::String(r.string()?),
        0x000E => PropertyValue::Point {
            x: r.i32()?,
            y: r.i32()?,
        },
        0x000F => PropertyValue::Size {
            width: r.i32()?,
            height: r.i32()?,
        },
        0x0010 => PropertyValue::Rect {
            x: r.i32()?,
            y: r.i32()?,
            width: r.i32()?,
            height: r.i32()?,
        },
        0x0011 => {
            let count = r.u32()? as usize;
            let elem_type = r.u16()?;
            let min_size = if elem_type == 0 {
                // Each element carries its own type before its value.
                3
            } else {
                property_min_size(elem_type).ok_or_else(|| {
                    ase_err(format!("Unknown vector element type 0x{elem_type:04X}"))
                })?
            };
            check_count(count, r.remaining(), min_size, "Vector element")?;
            let mut items = Vec::new();
            for _ in 0..count {
                let t = if elem_type == 0 { r.u16()? } else { elem_type };
                items.push(read_property_value(r, t, depth + 1, budget)?);
            }
            PropertyValue::Vector(items)
        }
        0x0012 => {
            let count = r.u32()? as usize;
            PropertyValue::Map(read_property_map(r, count, depth + 1, budget)?)
        }
        0x0013 => PropertyValue::Uuid(r.array16()?),
        other => return Err(ase_err(format!("Unknown user data property type 0x{other:04X}"))),
    })
}

fn write_user_data(ud: &UserData, ext_ids: &BTreeMap<String, u32>) -> Vec<u8> {
    let mut w = BinWriter::with_capacity(16);
    let mut flags = 0;
    if ud.text.is_some() {
        flags |= UD_HAS_TEXT;
    }
    if ud.color.is_some() {
        flags |= UD_HAS_COLOR;
    }
    if !ud.properties.is_empty() {
        flags |= UD_HAS_PROPERTIES;
    }
    w.u32(flags);
    if let Some(text) = &ud.text {
        w.string(text);
    }
    if let Some(c) = ud.color {
        w.bytes(&[c.r, c.g, c.b, c.a]);
    }
    if !ud.properties.is_empty() {
        let mut pw = BinWriter::with_capacity(64);
        pw.u32(ud.properties.len() as u32);
        for (ext, map) in &ud.properties {
            let key = if ext.is_empty() {
                0
            } else {
                ext_ids.get(ext).copied().unwrap_or(0)
            };
            pw.u32(key);
            write_property_map(&mut pw, map);
        }
        w.u32((pw.buf.len() + 4) as u32);
        w.bytes(&pw.buf);
    }
    w.buf
}

fn write_property_map(w: &mut BinWriter, map: &PropertyMap) {
    w.u32(map.len() as u32);
    for (name, value) in map {
        w.string(name);
        w.u16(value.type_id());
        write_property_value(w, value);
    }
}

fn write_property_value(w: &mut BinWriter, v: &PropertyValue) {
    match v {
        PropertyValue::Bool(b) => w.u8(u8::from(*b)),
        PropertyValue::Int8(x) => w.u8(*x as u8),
        PropertyValue::Uint8(x) => w.u8(*x),
        PropertyValue::Int16(x) => w.i16(*x),
        PropertyValue::Uint16(x) => w.u16(*x),
        PropertyValue::Int32(x) | PropertyValue::Fixed(x) => w.i32(*x),
        PropertyValue::Uint32(x) => w.u32(*x),
        PropertyValue::Int64(x) => w.bytes(&x.to_le_bytes()),
        PropertyValue::Uint64(x) => w.bytes(&x.to_le_bytes()),
        PropertyValue::Float(x) => w.u32(x.to_bits()),
        PropertyValue::Double(x) => w.bytes(&x.to_bits().to_le_bytes()),
        PropertyValue::String(s) => w.string(s),
        PropertyValue::Point { x, y } => {
            w.i32(*x);
            w.i32(*y);
        }
        PropertyValue::Size { width, height } => {
            w.i32(*width);
            w.i32(*height);
        }
        PropertyValue::Rect {
            x,
            y,
            width,
            height,
        } => {
            w.i32(*x);
            w.i32(*y);
            w.i32(*width);
            w.i32(*height);
        }
        PropertyValue::Vector(items) => {
            w.u32(items.len() as u32);
            let first = items.first().map(PropertyValue::type_id);
            let uniform = first.filter(|t| items.iter().all(|i| i.type_id() == *t));
            match uniform {
                Some(t) => {
                    w.u16(t);
                    for item in items {
                        write_property_value(w, item);
                    }
                }
                None => {
                    w.u16(0);
                    for item in items {
                        w.u16(item.type_id());
                        write_property_value(w, item);
                    }
                }
            }
        }
        PropertyValue::Map(map) => write_property_map(w, map),
        PropertyValue::Uuid(u) => w.bytes(u),
    }
}

/// Every extension key used by any user data in the document.
fn collect_extension_keys(doc: &Document) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let mut add = |ud: &UserData| {
        for (k, _) in &ud.properties {
            if !k.is_empty() {
                keys.insert(k.clone());
            }
        }
    };
    add(&doc.user_data);
    for l in doc.layers() {
        add(&l.user_data);
        for c in &l.cels {
            add(&c.user_data);
        }
    }
    for t in doc.tags() {
        add(&t.user_data);
    }
    for s in doc.slices() {
        add(&s.user_data);
    }
    for ts in doc.tilesets() {
        add(&ts.user_data);
        for u in &ts.tile_user_data {
            add(u);
        }
    }
    keys
}

/// External files to write, plus the entry id for every extension key. Extension keys without an
/// entry get a new kind 2 entry.
fn plan_external_files(doc: &Document) -> (Vec<ExternalFile>, BTreeMap<String, u32>) {
    let mut files = doc.external_files.clone();
    let mut ids = BTreeMap::new();
    for f in &files {
        if f.kind == EXTERNAL_KIND_EXTENSION {
            ids.entry(f.name.clone()).or_insert(f.id);
        }
    }
    let mut next_id = files.iter().map(|f| f.id).max().unwrap_or(0).saturating_add(1);
    for key in collect_extension_keys(doc) {
        if let std::collections::btree_map::Entry::Vacant(slot) = ids.entry(key) {
            files.push(ExternalFile {
                id: next_id,
                kind: EXTERNAL_KIND_EXTENSION,
                name: slot.key().clone(),
            });
            slot.insert(next_id);
            next_id = next_id.saturating_add(1);
        }
    }
    (files, ids)
}

/// User data carrying the object's own color. Aseprite reads tag and slice colors from the user
/// data chunk that follows them.
fn user_data_with_color(ud: &UserData, color: Rgba) -> UserData {
    let mut out = ud.clone();
    out.color = Some(color);
    out
}

fn collect_layers_dfs<'a>(
    all_layers: &'a [Layer],
    parent_id: Option<LayerId>,
    depth: u16,
    visited: &mut std::collections::HashSet<LayerId>,
    out: &mut Vec<(&'a Layer, u16)>,
) {
    if depth as usize > all_layers.len() {
        return;
    }
    for l in all_layers {
        if l.parent_id == parent_id && l.kind != LayerKind::Reference && visited.insert(l.id) {
            out.push((l, depth));
            if l.kind == LayerKind::Group {
                collect_layers_dfs(all_layers, Some(l.id), depth.saturating_add(1), visited, out);
            }
        }
    }
}

/// The pixels of an image or tile in the file's color depth: RGBA as it is, grayscale as value
/// and alpha, indexed as palette indexes (the nearest entry for a color the palette lacks).
fn pack_pixels<'a>(doc: &Document, rgba: &'a [u8], index_of: &std::collections::HashMap<[u8; 4], u8>) -> std::borrow::Cow<'a, [u8]> {
    match doc.color_mode {
        ColorMode::Rgba => std::borrow::Cow::Borrowed(rgba),
        ColorMode::Grayscale => std::borrow::Cow::Owned(
            rgba.chunks_exact(4)
                .flat_map(|px| [((299 * px[0] as u32 + 587 * px[1] as u32 + 114 * px[2] as u32 + 500) / 1000) as u8, px[3]])
                .collect(),
        ),
        ColorMode::Indexed { transparent_index } => std::borrow::Cow::Owned(
            rgba.chunks_exact(4)
                .map(|px| {
                    if px[3] == 0 {
                        return transparent_index;
                    }
                    index_of.get(px).copied().unwrap_or_else(|| {
                        doc.palette.nearest_color_index(Rgba::new(px[0], px[1], px[2], 255), Some(transparent_index as usize)).min(255) as u8
                    })
                })
                .collect(),
        ),
    }
}

/// Encodes `Document` into a genuine Aseprite v1.3 `.ase` / `.aseprite` binary file, in the
/// sprite's own color depth: 32-bit RGBA, 16-bit grayscale, or 8-bit indexed.
///
/// Chunk order follows what Aseprite writes: in the first frame the color profile, external files,
/// palette, sprite user data, tilesets (each followed by its user data and its tiles' user data),
/// layers, tags (followed by one user data chunk per tag), and slices; then the cels of every frame,
/// each followed by its cel extra and user data. Preserved unknown chunks come last in their frame.
pub fn encode_aseprite(doc: &Document) -> Result<Vec<u8>, SpriteError> {
    let width = doc.width().min(u16::MAX as u32) as u16;
    let height = doc.height().min(u16::MAX as u32) as u16;
    let frame_count = doc.frame_count().min(u16::MAX as usize) as u16;
    // Palette index by color, for indexed files. The first entry with a color wins, and the
    // transparent index is never used for a visible pixel.
    let mut index_of: std::collections::HashMap<[u8; 4], u8> = std::collections::HashMap::new();
    if let ColorMode::Indexed { transparent_index } = doc.color_mode {
        for (i, c) in doc.palette.colors().iter().enumerate().take(256) {
            if i != transparent_index as usize {
                index_of.entry([c.r, c.g, c.b, c.a]).or_insert(i as u8);
            }
        }
    }

    let mut ordered_layers: Vec<(&Layer, u16)> = Vec::new();
    let mut visited = std::collections::HashSet::with_capacity(doc.layers().len());
    collect_layers_dfs(doc.layers(), None, 0, &mut visited, &mut ordered_layers);
    let write_uuids = ordered_layers.iter().any(|(l, _)| l.uuid.is_some());

    // Map tileset IDs to sequential 0-based indices for Layer chunks
    let tilesets = doc.tilesets();
    let (external_files, ext_ids) = plan_external_files(doc);

    let mut frames_bytes = Vec::new();

    for frame_idx in 0..(frame_count as usize) {
        let mut fc = FrameChunks::new();

        if frame_idx == 0 {
            // Color profile chunk (0x2007)
            if let Some(cp) = &doc.color_profile {
                let mut w = BinWriter::with_capacity(20 + cp.icc.len());
                w.u16(cp.profile_type);
                w.u16(cp.flags);
                w.i32(cp.fixed_gamma);
                w.zeros(8);
                if cp.profile_type == COLOR_PROFILE_ICC {
                    w.u32(cp.icc.len() as u32);
                    w.bytes(&cp.icc);
                }
                fc.push(CHUNK_COLOR_PROFILE, &w.buf);
            }

            // External files chunk (0x2008)
            if !external_files.is_empty() {
                let mut w = BinWriter::with_capacity(16 + external_files.len() * 32);
                w.u32(external_files.len() as u32);
                w.zeros(8);
                for f in &external_files {
                    w.u32(f.id);
                    w.u8(f.kind);
                    w.zeros(7);
                    w.string(&f.name);
                }
                fc.push(CHUNK_EXTERNAL_FILES, &w.buf);
            }

            // Palette chunk (0x2019), followed by the sprite user data. Without a palette chunk the
            // sprite user data still works: the decoder attaches leading user data to the sprite,
            // so in that case it is written first in the frame.
            let colors = doc.palette.colors();
            if colors.is_empty() {
                if !doc.user_data.is_empty() {
                    let mut lead = FrameChunks::new();
                    lead.push_user_data(&doc.user_data, &ext_ids);
                    lead.payload.extend_from_slice(&fc.payload);
                    lead.count += fc.count;
                    fc = lead;
                }
            } else {
                let mut pw = BinWriter::with_capacity(20 + colors.len() * 6);
                pw.u32(colors.len() as u32);
                pw.u32(0);
                pw.u32((colors.len() - 1) as u32);
                pw.zeros(8);
                for (idx, c) in colors.iter().enumerate() {
                    let entry_name = doc.palette.entry_name(idx);
                    pw.u16(u16::from(entry_name.is_some()));
                    pw.u8(c.r);
                    pw.u8(c.g);
                    pw.u8(c.b);
                    pw.u8(c.a);
                    if let Some(n) = entry_name {
                        pw.string(n);
                    }
                }
                fc.push(CHUNK_PALETTE, &pw.buf);
                if !doc.user_data.is_empty() {
                    fc.push_user_data(&doc.user_data, &ext_ids);
                }
            }

            // Tileset chunks (0x2023)
            for (ts_seq_idx, ts) in tilesets.iter().enumerate() {
                let cap = (ts.tile_width as usize)
                    .checked_mul(ts.tile_height as usize)
                    .and_then(|px| px.checked_mul(4))
                    .and_then(|b| b.checked_mul(ts.tiles.len()))
                    .ok_or_else(|| ase_err("Tileset byte size overflow"))?;
                let mut raw_tiles = Vec::with_capacity(cap);
                for tile_buf in &ts.tiles {
                    raw_tiles.extend_from_slice(&pack_pixels(doc, tile_buf.raw_rgba(), &index_of));
                }
                let compressed = zlib_compress(&raw_tiles)?;
                let mut flags = (ts.flags & !(TILESET_FLAG_EXTERNAL | TILESET_FLAG_TILES_INSIDE))
                    | TILESET_FLAG_TILES_INSIDE;
                if ts.external.is_some() {
                    flags |= TILESET_FLAG_EXTERNAL;
                }
                let mut tw = BinWriter::with_capacity(56 + compressed.len());
                tw.u32(ts_seq_idx as u32);
                tw.u32(flags);
                tw.u32(ts.tiles.len() as u32);
                tw.u16(ts.tile_width as u16);
                tw.u16(ts.tile_height as u16);
                tw.i16(ts.base_index);
                tw.zeros(14);
                tw.string(&ts.name);
                if let Some(ext) = ts.external {
                    tw.u32(ext.file_id);
                    tw.u32(ext.tileset_id);
                }
                tw.u32(compressed.len() as u32);
                tw.bytes(&compressed);
                fc.push(CHUNK_TILESET, &tw.buf);

                // Aseprite reads one user data chunk per tile right after the tileset's own user
                // data, so once the tileset chunk has user data every tile gets one too.
                let any_tile_ud = ts.tile_user_data.iter().any(|u| !u.is_empty());
                if !ts.user_data.is_empty() || any_tile_ud {
                    fc.push_user_data(&ts.user_data, &ext_ids);
                    let empty = UserData::default();
                    for i in 0..ts.tiles.len() {
                        let ud = ts.tile_user_data.get(i).unwrap_or(&empty);
                        fc.push_user_data(ud, &ext_ids);
                    }
                }
            }

            // Layer chunks (0x2004)
            for &(layer, depth) in &ordered_layers {
                let mut flags = 0u16;
                if layer.visible {
                    flags |= 1;
                }
                if !layer.locked {
                    flags |= 2;
                }
                if layer.continuous {
                    flags |= 16;
                }
                if layer.collapsed {
                    flags |= 32;
                }
                if layer.lock_movement {
                    flags |= LAYER_FLAG_LOCK_MOVEMENT;
                }
                if layer.background {
                    flags |= LAYER_FLAG_BACKGROUND;
                }
                if layer.reference_layer {
                    flags |= LAYER_FLAG_REFERENCE;
                }
                let layer_type: u16 = match layer.kind {
                    LayerKind::Image | LayerKind::Reference => 0,
                    LayerKind::Group => 1,
                    LayerKind::Tilemap { .. } => 2,
                };
                let mut lw = BinWriter::with_capacity(48 + layer.name.len());
                lw.u16(flags);
                lw.u16(layer_type);
                lw.u16(depth);
                lw.u16(0);
                lw.u16(0);
                // Aseprite writes groups with blend mode Normal and opacity 0. With header flag 2
                // the opacity is declared valid, so write 255 there to keep groups visible for
                // readers that honor the flag.
                if layer.kind == LayerKind::Group {
                    lw.u16(BlendMode::Normal.to_aseprite_id());
                    lw.u8(if doc.group_blend_valid { 255 } else { 0 });
                } else {
                    lw.u16(layer.blend_mode.to_aseprite_id());
                    lw.u8(layer.opacity);
                }
                lw.zeros(3);
                lw.string(&layer.name);
                if let LayerKind::Tilemap { tileset_id } = layer.kind {
                    let ts_idx = tilesets
                        .iter()
                        .position(|t| t.id == tileset_id)
                        .unwrap_or(0) as u32;
                    lw.u32(ts_idx);
                }
                if write_uuids {
                    lw.bytes(&layer.uuid.unwrap_or([0; 16]));
                }
                fc.push(CHUNK_LAYER, &lw.buf);
                if !layer.user_data.is_empty() {
                    fc.push_user_data(&layer.user_data, &ext_ids);
                }
            }

            // Tags chunk (0x2018), then one user data chunk per tag when any tag has user data
            // Tags are written in the order Aseprite keeps them (it sorts tags as it reads them and
            // then pairs the user data chunks with the sorted list), so colors stay with their tag.
            if !doc.tags().is_empty() {
                let tags = super::sheet::aseprite_tag_order(doc);
                let mut tw = BinWriter::with_capacity(16 + tags.len() * 24);
                tw.u16(tags.len() as u16);
                tw.zeros(8);
                for tag in &tags {
                    tw.u16(tag.from as u16);
                    tw.u16(tag.to as u16);
                    tw.u8(tag.direction.to_aseprite_id());
                    tw.u16(tag.repeat);
                    tw.zeros(6);
                    tw.u8(tag.color.r);
                    tw.u8(tag.color.g);
                    tw.u8(tag.color.b);
                    tw.u8(0);
                    tw.string(&tag.name);
                }
                fc.push(CHUNK_TAGS, &tw.buf);
                // Like Aseprite, every tag gets a user data chunk carrying its color: Aseprite
                // reads the tag color from there, and a missing color would read as transparent.
                for tag in &tags {
                    fc.push_user_data(&user_data_with_color(&tag.user_data, tag.color), &ext_ids);
                }
            }

            // Slice chunks (0x2022)
            for slice in doc.slices() {
                let keys: Vec<(usize, &SliceKey)> = std::iter::once((slice.key_frame, &slice.key))
                    .chain(slice.later_keys.iter().map(|(f, k)| (*f, k)))
                    .collect();
                // The 9-patch and pivot flags apply to every key of the chunk; keys without one
                // are written with zeros.
                let has_center = keys.iter().any(|(_, k)| k.center.is_some());
                let has_pivot = keys.iter().any(|(_, k)| k.pivot.is_some());
                let mut flags = 0u32;
                if has_center {
                    flags |= 1;
                }
                if has_pivot {
                    flags |= 2;
                }
                let mut sw = BinWriter::with_capacity(16 + slice.name.len() + keys.len() * 44);
                sw.u32(keys.len() as u32);
                sw.u32(flags);
                sw.u32(0);
                sw.string(&slice.name);
                for (frame, key) in keys {
                    sw.u32(frame as u32);
                    sw.i32(key.x);
                    sw.i32(key.y);
                    sw.u32(key.width);
                    sw.u32(key.height);
                    if has_center {
                        let (cx, cy, cw, ch) = key.center.unwrap_or((0, 0, 0, 0));
                        sw.i32(cx);
                        sw.i32(cy);
                        sw.u32(cw);
                        sw.u32(ch);
                    }
                    if has_pivot {
                        let (px, py) = key.pivot.unwrap_or((0, 0));
                        sw.i32(px);
                        sw.i32(py);
                    }
                }
                fc.push(CHUNK_SLICE, &sw.buf);
                // Like Aseprite, every slice gets a user data chunk carrying its color.
                fc.push_user_data(&user_data_with_color(&slice.user_data, slice.color), &ext_ids);
            }
        }

        // Cel chunks (0x2005) for this frame, each followed by cel extra and user data
        for (layer_seq_idx, &(layer, _)) in ordered_layers.iter().enumerate() {
            let Some(cel) = layer.cels.get(frame_idx) else {
                continue;
            };
            let has_meta = cel.extra.is_some() || !cel.user_data.is_empty();
            let linked_to = layer.cels.iter().any(|c| {
                matches!(c.data, CelData::Linked { source_frame } if source_frame == frame_idx)
            });
            // An empty image cel that carries metadata or is a link target is written as a blank
            // canvas-sized image, the same bytes a materialized blank cel produced before.
            let blank;
            let data = match &cel.data {
                CelData::Empty if layer.kind == LayerKind::Image && (has_meta || linked_to) => {
                    blank = CelData::Image(Arc::new(CanvasBuffer::new(doc.width(), doc.height())?));
                    &blank
                }
                other => other,
            };
            match data {
                CelData::Empty => continue,
                CelData::Linked { source_frame } => {
                    let mut cw = BinWriter::with_capacity(20);
                    cw.u16(layer_seq_idx as u16);
                    cw.i16(cel.x as i16);
                    cw.i16(cel.y as i16);
                    cw.u8(cel.opacity);
                    cw.u16(1); // Linked cel
                    cw.i16(cel.z_index);
                    cw.zeros(5);
                    cw.u16(*source_frame as u16);
                    fc.push(CHUNK_CEL, &cw.buf);
                }
                CelData::Image(buf) => {
                    if buf.is_empty() && !has_meta && !linked_to {
                        continue;
                    }
                    let compressed = zlib_compress(&pack_pixels(doc, buf.raw_rgba(), &index_of))?;
                    let mut cw = BinWriter::with_capacity(24 + compressed.len());
                    cw.u16(layer_seq_idx as u16);
                    cw.i16(cel.x as i16);
                    cw.i16(cel.y as i16);
                    cw.u8(cel.opacity);
                    cw.u16(2); // Compressed Image
                    cw.i16(cel.z_index);
                    cw.zeros(5);
                    cw.u16(buf.width() as u16);
                    cw.u16(buf.height() as u16);
                    cw.bytes(&compressed);
                    fc.push(CHUNK_CEL, &cw.buf);
                }
                CelData::Tilemap(grid) => {
                    let mut raw = Vec::with_capacity(grid.cells.len() * 4);
                    for cell in &grid.cells {
                        raw.extend_from_slice(&cell.to_packed_u32().to_le_bytes());
                    }
                    let compressed = zlib_compress(&raw)?;
                    let mut cw = BinWriter::with_capacity(56 + compressed.len());
                    cw.u16(layer_seq_idx as u16);
                    cw.i16(cel.x as i16);
                    cw.i16(cel.y as i16);
                    cw.u8(cel.opacity);
                    cw.u16(3); // Compressed Tilemap
                    cw.i16(cel.z_index);
                    cw.zeros(5);
                    cw.u16(grid.cols as u16);
                    cw.u16(grid.rows as u16);
                    cw.u16(32); // 32 bits per tile
                    cw.u32(ASE_TILE_INDEX_MASK);
                    cw.u32(ASE_TILE_FLIP_X);
                    cw.u32(ASE_TILE_FLIP_Y);
                    cw.u32(ASE_TILE_FLIP_DIAG);
                    cw.zeros(10);
                    cw.bytes(&compressed);
                    fc.push(CHUNK_CEL, &cw.buf);
                }
            }
            if let Some(extra) = cel.extra {
                let mut ew = BinWriter::with_capacity(36);
                ew.u32(extra.flags);
                ew.i32(extra.precise_x);
                ew.i32(extra.precise_y);
                ew.i32(extra.width);
                ew.i32(extra.height);
                ew.zeros(16);
                fc.push(CHUNK_CEL_EXTRA, &ew.buf);
            }
            if !cel.user_data.is_empty() {
                fc.push_user_data(&cel.user_data, &ext_ids);
            }
        }

        // Preserved unknown chunks, in their original order
        for raw in doc.unknown_chunks.iter().filter(|c| c.frame == frame_idx) {
            fc.push(raw.chunk_type, &raw.data);
        }

        let frame_total_bytes = (16 + fc.payload.len()) as u32;
        let duration_ms = doc.frames()[frame_idx].duration_ms;
        let old_chunks = fc.count.min(0xFFFF) as u16;
        let mut fh = BinWriter::with_capacity(16);
        fh.u32(frame_total_bytes);
        fh.u16(ASE_FRAME_MAGIC);
        fh.u16(old_chunks);
        fh.u16(duration_ms);
        fh.zeros(2);
        fh.u32(fc.count);

        frames_bytes.extend_from_slice(&fh.buf);
        frames_bytes.extend_from_slice(&fc.payload);
    }

    let mut header_flags = HEADER_FLAG_LAYER_OPACITY;
    if doc.group_blend_valid {
        header_flags |= HEADER_FLAG_GROUP_BLEND;
    }
    if write_uuids {
        header_flags |= HEADER_FLAG_LAYER_UUID;
    }
    let file_size = (128 + frames_bytes.len()) as u32;
    let mut header = BinWriter::with_capacity(128 + frames_bytes.len());
    header.u32(file_size);
    header.u16(ASE_FILE_MAGIC);
    header.u16(frame_count);
    header.u16(width);
    header.u16(height);
    header.u16(match doc.color_mode {
        ColorMode::Rgba => 32,
        ColorMode::Grayscale => 16,
        ColorMode::Indexed { .. } => 8,
    });
    header.u32(header_flags);
    header.u16(doc.frames().first().map(|f| f.duration_ms).unwrap_or(100));
    header.u32(0);
    header.u32(0);
    let transparent_idx = match doc.color_mode {
        ColorMode::Indexed { transparent_index } => transparent_index,
        _ => 0,
    };
    header.u8(transparent_idx);
    header.zeros(3);
    header.u16(doc.palette.len().min(u16::MAX as usize) as u16);
    header.u8(doc.pixel_aspect.0);
    header.u8(doc.pixel_aspect.1);
    header.i16(doc.grid.offset_x as i16);
    header.i16(doc.grid.offset_y as i16);
    header.u16(doc.grid.grid_width as u16);
    header.u16(doc.grid.grid_height as u16);
    header.zeros(84);
    debug_assert_eq!(header.buf.len(), 128);
    header.bytes(&frames_bytes);

    Ok(header.buf)
}

/// Bytes the decoder has counted for a cel's data, so a replaced cel can be subtracted.
fn decoded_cel_bytes(data: &CelData) -> u64 {
    match data {
        CelData::Image(buf) => buf.raw_rgba().len() as u64,
        CelData::Tilemap(grid) => tile_grid_bytes(grid.cols, grid.rows),
        CelData::Empty | CelData::Linked { .. } => 0,
    }
}

fn expand_pixels_to_rgba(
    raw: &[u8],
    pixel_count: usize,
    color_depth: u16,
    palette: &[Rgba],
    transparent_idx: u8,
) -> Result<Vec<u8>, SpriteError> {
    let out_bytes = pixel_count
        .checked_mul(4)
        .ok_or_else(|| ase_err("Cel pixel count overflows RGBA buffer size"))?;
    if (out_bytes as u64) > MAX_DECOMPRESSED_BYTES {
        return Err(ase_err("Expanded RGBA buffer exceeds maximum allowed size"));
    }
    let mut rgba = Vec::with_capacity(out_bytes);
    match color_depth {
        32 => {
            if raw.len() < out_bytes {
                return Err(ase_err("RGBA cel pixel buffer shorter than width*height*4"));
            }
            rgba.extend_from_slice(&raw[..out_bytes]);
        }
        16 => {
            let gray_bytes = pixel_count
                .checked_mul(2)
                .ok_or_else(|| ase_err("Grayscale cel pixel count overflow"))?;
            if raw.len() < gray_bytes {
                return Err(ase_err("Grayscale cel pixel buffer shorter than width*height*2"));
            }
            for chunk in raw[..gray_bytes].chunks_exact(2) {
                rgba.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
        }
        8 => {
            if raw.len() < pixel_count {
                return Err(ase_err("Indexed cel pixel buffer shorter than width*height"));
            }
            for &idx in &raw[..pixel_count] {
                if idx == transparent_idx {
                    rgba.extend_from_slice(&[0, 0, 0, 0]);
                } else {
                    let c = palette
                        .get(idx as usize)
                        .copied()
                        .unwrap_or(Rgba::new(idx, idx, idx, 255));
                    rgba.extend_from_slice(&[c.r, c.g, c.b, c.a]);
                }
            }
        }
        other => {
            return Err(ase_err(format!("Unsupported Aseprite color depth: {other}")));
        }
    }
    Ok(rgba)
}

/// Decodes a binary `.ase` / `.aseprite` file (RGBA, Grayscale, or Indexed) into a `Document`,
/// discarding warnings.
pub fn decode_aseprite(name: &str, bytes: &[u8]) -> Result<Document, SpriteError> {
    decode_aseprite_with_warnings(name, bytes).map(|(doc, _)| doc)
}

/// Decodes a binary `.ase` / `.aseprite` file and also returns a warning for every piece of data
/// that could not be represented and was dropped.
pub fn decode_aseprite_with_warnings(
    name: &str,
    bytes: &[u8],
) -> Result<(Document, Vec<String>), SpriteError> {
    let mut warnings = Warnings::default();
    let doc = decode_impl(name, bytes, &mut warnings)?;
    Ok((doc, warnings.finish()))
}

/// Maximum number of distinct warnings kept for one file; the rest are counted.
const MAX_WARNINGS: usize = 64;

/// Collects decode warnings, keeping at most `MAX_WARNINGS` of them.
#[derive(Default)]
struct Warnings {
    kept: Vec<String>,
    overflow: usize,
}

impl Warnings {
    fn push(&mut self, msg: String) {
        if self.kept.len() < MAX_WARNINGS {
            self.kept.push(msg);
        } else {
            self.overflow += 1;
        }
    }

    fn finish(mut self) -> Vec<String> {
        if self.overflow > 0 {
            self.kept.push(format!("... and {} more warnings", self.overflow));
        }
        self.kept
    }
}

/// The object a following user data chunk (0x2020) attaches to, per the Aseprite spec.
#[derive(Clone, Copy)]
enum LastObject {
    None,
    Sprite,
    Layer(usize),
    Cel(usize, usize),
    /// Tags `next..end` still expect one user data chunk each.
    Tags { next: usize, end: usize },
    /// The first user data belongs to the tileset, the following ones to its tiles in order.
    Tileset { index: usize, next_tile: Option<usize> },
    Slice(usize),
    /// An unknown chunk: its user data is preserved raw alongside it.
    Raw,
}

#[derive(Clone, Copy)]
enum UserDataTarget {
    Sprite,
    Layer(usize),
    Cel(usize, usize),
    Tag(usize),
    Tileset(usize),
    Tile(usize, usize),
    Slice(usize),
}

fn decode_impl(
    name: &str,
    bytes: &[u8],
    warnings: &mut Warnings,
) -> Result<Document, SpriteError> {
    if bytes.len() < 128 {
        return Err(ase_err(format!(
            "File too small for 128-byte Aseprite header ({} bytes)",
            bytes.len()
        )));
    }
    let mut r = BinReader::new(bytes);
    let _file_size = r.u32()?;
    let magic = r.u16()?;
    if magic != ASE_FILE_MAGIC {
        return Err(ase_err(format!(
            "Invalid Aseprite header magic 0x{magic:04X} (expected 0xA5E0)"
        )));
    }
    let num_frames = (r.u16()? as usize).max(1);
    let width = r.u16()? as u32;
    let height = r.u16()? as u32;
    validate_dimensions(width, height)?;
    check_frames(num_frames)?;
    // Sprite pixel bytes decoded so far, checked against `MAX_CEL_BYTES` before each allocation.
    let image_cel_bytes = width as u64 * height as u64 * 4;
    let mut pixel_bytes: u64 = 0;
    let color_depth = r.u16()?;
    let header_flags = r.u32()?;
    let default_speed = r.u16()?.max(1);
    let _ = r.u32()?;
    let _ = r.u32()?;
    let transparent_idx = r.u8()?;
    let _ = r.take(3)?;
    let _num_colors = r.u16()?;
    let px_w = r.u8()?.max(1);
    let px_h = r.u8()?.max(1);
    let grid_x = r.i16()? as i32;
    let grid_y = r.i16()? as i32;
    let grid_w = (r.u16()? as u32).max(1);
    let grid_h = (r.u16()? as u32).max(1);
    let _ = r.take(84)?;

    let bytes_per_pixel: usize = match color_depth {
        32 => 4,
        16 => 2,
        _ => 1,
    };
    let color_mode = match color_depth {
        16 => ColorMode::Grayscale,
        8 => ColorMode::Indexed {
            transparent_index: transparent_idx,
        },
        32 => ColorMode::Rgba,
        other => return Err(ase_err(format!("Unsupported color depth {other}"))),
    };

    let mut palette_colors: Vec<Rgba> = Vec::new();
    let mut frames: Vec<Frame> = Vec::with_capacity(num_frames);
    let mut layers: Vec<Layer> = Vec::new();
    let mut parent_stack: Vec<(u16, LayerId)> = Vec::new();
    let mut tags: Vec<FrameTag> = Vec::new();
    let mut slices: Vec<Slice> = Vec::new();
    let mut tilesets: Vec<(u32, Tileset)> = Vec::new();
    let mut color_profile: Option<ColorProfile> = None;
    let mut external_files: Vec<ExternalFile> = Vec::new();
    let mut unknown_chunks: Vec<RawChunk> = Vec::new();
    let mut pending_user_data: Vec<(UserDataTarget, &[u8])> = Vec::new();
    let mut palette_names: BTreeMap<usize, String> = BTreeMap::new();
    let mut budget = PropertyBudget::new();
    let mut next_id = 1u32;
    let mut alloc_id = || {
        let id = next_id;
        next_id += 1;
        id
    };

    for frame_idx in 0..num_frames {
        if r.remaining() < 16 {
            return Err(ase_err(format!("Truncated frame header at frame {frame_idx}")));
        }
        let frame_start = r.pos;
        let frame_bytes = r.u32()? as usize;
        if frame_bytes < 16 {
            return Err(ase_err(format!(
                "Frame {frame_idx} declares {frame_bytes} bytes, less than its 16-byte header"
            )));
        }
        let frame_magic = r.u16()?;
        if frame_magic != ASE_FRAME_MAGIC {
            return Err(ase_err(format!(
                "Invalid frame magic 0x{frame_magic:04X} at frame {frame_idx}"
            )));
        }
        let old_chunks = r.u16()?;
        let duration = {
            let d = r.u16()?;
            if d == 0 { default_speed } else { d }
        };
        let _ = r.take(2)?;
        let new_chunks = r.u32()?;
        let chunk_count = if new_chunks == 0 {
            old_chunks as u32
        } else {
            new_chunks
        };

        frames.push(Frame {
            duration_ms: duration,
        });

        let frame_end = frame_start
            .checked_add(frame_bytes)
            .ok_or_else(|| ase_err("Frame size overflow"))?;
        if frame_end > bytes.len() {
            return Err(ase_err(format!(
                "Frame {frame_idx} extends past EOF ({frame_end} > {})",
                bytes.len()
            )));
        }

        // Leading user data in the first frame belongs to the sprite.
        let mut last = if frame_idx == 0 {
            LastObject::Sprite
        } else {
            LastObject::None
        };
        let after_palette = if frame_idx == 0 {
            LastObject::Sprite
        } else {
            LastObject::None
        };

        for _ in 0..chunk_count {
            if r.pos + 6 > frame_end {
                break;
            }
            let chunk_start = r.pos;
            let chunk_size = r.u32()? as usize;
            let chunk_type = r.u16()?;
            let chunk_end = chunk_start.checked_add(chunk_size);
            if chunk_size < 6 || chunk_end.is_none_or(|end| end > frame_end) {
                return Err(ase_err(format!(
                    "Malformed chunk 0x{chunk_type:04X} of size {chunk_size} in frame {frame_idx}"
                )));
            }
            let payload = r.take(chunk_size - 6)?;
            let mut cr = BinReader::new(payload);

            match chunk_type {
                CHUNK_PALETTE => {
                    let declared_size = cr.u32()? as usize;
                    if declared_size > MAX_PALETTE_ENTRIES {
                        warnings.push(format!(
                            "Palette declares {declared_size} entries; only the first {MAX_PALETTE_ENTRIES} are kept"
                        ));
                    }
                    let new_size = declared_size.min(MAX_PALETTE_ENTRIES);
                    let first = cr.u32()? as usize;
                    let last_idx = cr.u32()? as usize;
                    let _ = cr.take(8)?;
                    if palette_colors.len() < new_size {
                        palette_colors.resize(new_size, Rgba::BLACK);
                    }
                    if first <= last_idx {
                        let end_idx = last_idx.min(new_size.saturating_sub(1));
                        for (idx, slot) in palette_colors
                            .iter_mut()
                            .enumerate()
                            .take(end_idx + 1)
                            .skip(first)
                        {
                            let entry_flags = cr.u16()?;
                            let red = cr.u8()?;
                            let green = cr.u8()?;
                            let blue = cr.u8()?;
                            let alpha = cr.u8()?;
                            if (entry_flags & 1) != 0 {
                                palette_names.insert(idx, cr.string()?);
                            } else {
                                palette_names.remove(&idx);
                            }
                            *slot = Rgba::new(red, green, blue, alpha);
                        }
                    }
                    last = after_palette;
                }
                CHUNK_OLD_PALETTE_A | CHUNK_OLD_PALETTE_B => {
                    last = after_palette;
                    if !palette_colors.is_empty() {
                        continue;
                    }
                    let packets = cr.u16()?;
                    let mut idx = 0usize;
                    let scale = if chunk_type == CHUNK_OLD_PALETTE_B { 4 } else { 1 };
                    for _ in 0..packets {
                        idx += cr.u8()? as usize;
                        let mut cnt = cr.u8()? as usize;
                        if cnt == 0 {
                            cnt = 256;
                        }
                        for _ in 0..cnt {
                            if idx >= OLD_PALETTE_MAX_ENTRIES {
                                return Err(ase_err(format!(
                                    "Old palette chunk writes past entry {OLD_PALETTE_MAX_ENTRIES}"
                                )));
                            }
                            let red = (cr.u8()? as u16 * scale).min(255) as u8;
                            let green = (cr.u8()? as u16 * scale).min(255) as u8;
                            let blue = (cr.u8()? as u16 * scale).min(255) as u8;
                            if palette_colors.len() <= idx {
                                palette_colors.resize(idx + 1, Rgba::BLACK);
                            }
                            palette_colors[idx] = Rgba::new(red, green, blue, 255);
                            idx += 1;
                        }
                    }
                }
                CHUNK_TILESET => {
                    let external_ts_id = cr.u32()?;
                    let ts_flags = cr.u32()?;
                    let declared_tiles = cr.u32()? as usize;
                    if declared_tiles > MAX_TILES_PER_TILESET {
                        warnings.push(format!(
                            "Tileset declares {declared_tiles} tiles; only the first {MAX_TILES_PER_TILESET} are kept"
                        ));
                    }
                    let num_tiles = declared_tiles.min(MAX_TILES_PER_TILESET);
                    let tw = (cr.u16()? as u32).max(1);
                    let th = (cr.u16()? as u32).max(1);
                    let base_index = cr.i16()?;
                    let _ = cr.take(14)?;
                    let ts_name = cr.string()?;
                    let external = if (ts_flags & TILESET_FLAG_EXTERNAL) != 0 {
                        Some(ExternalTilesetRef {
                            file_id: cr.u32()?,
                            tileset_id: cr.u32()?,
                        })
                    } else {
                        None
                    };
                    validate_dimensions(tw, th)?;
                    let tile_bytes = tw as u64 * th as u64 * 4;
                    pixel_bytes = pixel_bytes.saturating_add(tile_bytes * num_tiles.max(1) as u64);
                    check_cel_bytes(pixel_bytes)?;
                    let internal_id = alloc_id();
                    let mut ts = Tileset::new(internal_id, ts_name, tw, th)?;
                    ts.tiles.clear();
                    ts.flags = ts_flags;
                    ts.base_index = base_index;
                    ts.external = external;

                    if (ts_flags & 2) != 0 && cr.remaining() >= 4 {
                        let comp_len = cr.u32()? as usize;
                        let comp_bytes = cr.take(comp_len)?;
                        let px_per_tile = (tw as usize)
                            .checked_mul(th as usize)
                            .ok_or_else(|| ase_err("Tileset dimensions overflow"))?;
                        let total_px = px_per_tile
                            .checked_mul(num_tiles)
                            .ok_or_else(|| ase_err("Tileset total pixel count overflow"))?;
                        // Tiles past the tile cap are dropped, so their bytes may follow.
                        let extra = if declared_tiles > num_tiles { ExtraBytes::Ignore } else { ExtraBytes::Reject };
                        let raw = zlib_decompress(comp_bytes, total_px * bytes_per_pixel, extra)?;
                        let rgba_all = expand_pixels_to_rgba(
                            &raw,
                            total_px,
                            color_depth,
                            &palette_colors,
                            transparent_idx,
                        )?;
                        let bytes_per_tile = px_per_tile
                            .checked_mul(4)
                            .ok_or_else(|| ase_err("Tileset tile byte size overflow"))?;
                        for ti in 0..num_tiles {
                            let start = ti
                                .checked_mul(bytes_per_tile)
                                .ok_or_else(|| ase_err("Tileset tile offset overflow"))?;
                            let end = start
                                .checked_add(bytes_per_tile)
                                .ok_or_else(|| ase_err("Tileset tile end overflow"))?;
                            if end > rgba_all.len() {
                                return Err(ase_err("Tileset buffer truncated"));
                            }
                            let slice = rgba_all[start..end].to_vec();
                            ts.tiles.push(Arc::new(CanvasBuffer::from_rgba_vec(tw, th, slice)?));
                        }
                    }
                    if ts.tiles.is_empty() {
                        ts.tiles.push(Arc::new(CanvasBuffer::new(tw, th)?));
                    }
                    tilesets.push((external_ts_id, ts));
                    last = LastObject::Tileset {
                        index: tilesets.len() - 1,
                        next_tile: None,
                    };
                }
                CHUNK_LAYER => {
                    check_layers(layers.len() + 1)?;
                    let flags = cr.u16()?;
                    let layer_type = cr.u16()?;
                    let child_level = cr.u16()?;
                    let _def_w = cr.u16()?;
                    let _def_h = cr.u16()?;
                    let blend_id = cr.u16()?;
                    let raw_opacity = cr.u8()?;
                    let _ = cr.take(3)?;
                    let layer_name = cr.string()?;
                    let ts_file_idx = if layer_type == 2 && cr.remaining() >= 4 {
                        Some(cr.u32()?)
                    } else {
                        None
                    };
                    let uuid = if (header_flags & HEADER_FLAG_LAYER_UUID) != 0 {
                        Some(cr.array16()?)
                    } else {
                        None
                    };

                    while parent_stack.last().is_some_and(|&(lvl, _)| lvl >= child_level) {
                        parent_stack.pop();
                    }
                    let parent_id = parent_stack.last().map(|&(_, id)| id);
                    let id = alloc_id();

                    if layer_type == 1
                        && (header_flags & HEADER_FLAG_GROUP_BLEND) != 0
                        && (blend_id != 0 || (raw_opacity != 0 && raw_opacity != 255))
                    {
                        warnings.push(format!(
                            "Group layer '{layer_name}' has blend mode {blend_id} and opacity {raw_opacity}; group opacity and blend mode are ignored, as in Aseprite 1.3.18"
                        ));
                    }
                    let kind = match layer_type {
                        1 => {
                            parent_stack.push((child_level, id));
                            LayerKind::Group
                        }
                        2 => {
                            if ts_file_idx.is_none() {
                                warnings.push(format!(
                                    "Tilemap layer '{layer_name}' has no tileset index; using the first tileset"
                                ));
                            }
                            let resolved_ts_id = ts_file_idx
                                .and_then(|ext| {
                                    tilesets
                                        .iter()
                                        .find(|(e, _)| *e == ext)
                                        .or_else(|| tilesets.get(ext as usize))
                                        .map(|(_, ts)| ts.id)
                                })
                                .unwrap_or(0);
                            LayerKind::Tilemap {
                                tileset_id: resolved_ts_id,
                            }
                        }
                        0 => LayerKind::Image,
                        other => {
                            warnings.push(format!(
                                "Layer '{layer_name}' has unknown layer type {other}; read as an image layer"
                            ));
                            LayerKind::Image
                        }
                    };

                    let cels = match kind {
                        LayerKind::Image => (0..num_frames)
                            .map(|_| Cel::empty())
                            .collect(),
                        LayerKind::Tilemap { tileset_id } => {
                            let (tw, th) = tilesets
                                .iter()
                                .find(|(_, ts)| ts.id == tileset_id)
                                .map(|(_, ts)| (ts.tile_width, ts.tile_height))
                                .unwrap_or((16, 16));
                            let (cols, rows) = (width.div_ceil(tw.max(1)), height.div_ceil(th.max(1)));
                            pixel_bytes = pixel_bytes
                                .saturating_add(tile_grid_bytes(cols, rows) * num_frames as u64);
                            check_cel_bytes(pixel_bytes)?;
                            (0..num_frames)
                                .map(|_| Cel::with_tilemap(TileGrid::new(cols, rows)))
                                .collect()
                        }
                        _ => Vec::new(),
                    };

                    layers.push(Layer {
                        id,
                        name: layer_name,
                        kind,
                        parent_id,
                        visible: (flags & 1) != 0,
                        locked: (flags & 2) == 0,
                        continuous: (flags & 16) != 0,
                        collapsed: (flags & 32) != 0,
                        // Aseprite stores 0 and Normal for groups and ignores both when
                        // rendering, so groups are always fully opaque Normal layers here.
                        opacity: if kind == LayerKind::Group || (header_flags & 1) == 0 {
                            255
                        } else {
                            raw_opacity
                        },
                        blend_mode: if kind == LayerKind::Group {
                            BlendMode::Normal
                        } else {
                            BlendMode::from_aseprite_id(blend_id)
                        },
                        cels,
                        reference: None,
                        uuid,
                        lock_movement: (flags & LAYER_FLAG_LOCK_MOVEMENT) != 0,
                        background: (flags & LAYER_FLAG_BACKGROUND) != 0,
                        reference_layer: (flags & LAYER_FLAG_REFERENCE) != 0,
                        user_data: UserData::default(),
                    });
                    last = LastObject::Layer(layers.len() - 1);
                }
                CHUNK_CEL => {
                    let layer_idx = cr.u16()? as usize;
                    let cel_x = cr.i16()? as i32;
                    let cel_y = cr.i16()? as i32;
                    let cel_opacity = cr.u8()?;
                    let cel_type = cr.u16()?;
                    let z_index = cr.i16()?;
                    let _ = cr.take(5)?;

                    last = LastObject::None;
                    let Some(layer) = layers.get_mut(layer_idx) else {
                        warnings.push(format!(
                            "Cel in frame {frame_idx} references missing layer {layer_idx}; dropped"
                        ));
                        continue;
                    };
                    if frame_idx >= layer.cels.len() {
                        warnings.push(format!(
                            "Cel in frame {frame_idx} on layer '{}' which holds no cels; dropped",
                            layer.name
                        ));
                        continue;
                    }
                    last = LastObject::Cel(layer_idx, frame_idx);

                    match cel_type {
                        1 => {
                            let linked_frame = cr.u16()? as usize;
                            let safe_src = linked_frame.min(num_frames - 1);
                            if safe_src != linked_frame {
                                warnings.push(format!(
                                    "Cel in frame {frame_idx} on layer '{}' links to missing frame {linked_frame}; linked to frame {safe_src}",
                                    layer.name
                                ));
                            }
                            if safe_src == frame_idx {
                                warnings.push(format!(
                                    "Cel in frame {frame_idx} on layer '{}' links to itself; dropped",
                                    layer.name
                                ));
                            } else {
                                pixel_bytes = pixel_bytes
                                    .saturating_sub(decoded_cel_bytes(&layer.cels[frame_idx].data));
                                layer.cels[frame_idx] = Cel {
                                    opacity: cel_opacity,
                                    z_index,
                                    x: 0,
                                    y: 0,
                                    data: CelData::Linked {
                                        source_frame: safe_src,
                                    },
                                    extra: None,
                                    user_data: UserData::default(),
                                };
                            }
                        }
                        0 | 2 => {
                            let cw = cr.u16()? as u32;
                            let ch = cr.u16()? as u32;
                            let rem = cr.take(cr.remaining())?;
                            if cw == 0 || ch == 0 {
                                continue;
                            }
                            // A cel may extend past the canvas; it is cropped onto a canvas-sized buffer.
                            validate_buffer_dimensions(cw, ch)?;
                            pixel_bytes = pixel_bytes
                                .saturating_sub(decoded_cel_bytes(&layer.cels[frame_idx].data))
                                .saturating_add(image_cel_bytes);
                            check_cel_bytes(pixel_bytes)?;
                            let px_count = (cw as usize)
                                .checked_mul(ch as usize)
                                .ok_or_else(|| ase_err("Cel dimensions overflow"))?;
                            let raw_pixels = if cel_type == 2 {
                                zlib_decompress(rem, px_count * bytes_per_pixel, ExtraBytes::Reject)?
                            } else {
                                rem.to_vec()
                            };
                            let rgba = expand_pixels_to_rgba(
                                &raw_pixels,
                                px_count,
                                color_depth,
                                &palette_colors,
                                transparent_idx,
                            )?;
                            // Normalize cel pixels onto a full document-sized CanvasBuffer at `(cel_x, cel_y)`
                            // so subsequent brush strokes edit seamlessly across the entire sprite!
                            let cel_img = CanvasBuffer::from_rgba_vec(cw, ch, rgba)?;
                            let mut full = CanvasBuffer::new(width, height)?;
                            for ly in 0..ch as i32 {
                                for lx in 0..cw as i32 {
                                    let px = cel_img.get_pixel(lx, ly);
                                    if px.a > 0 {
                                        full.set_pixel(cel_x + lx, cel_y + ly, px);
                                    }
                                }
                            }
                            layer.cels[frame_idx] = Cel {
                                opacity: cel_opacity,
                                z_index,
                                x: 0,
                                y: 0,
                                data: CelData::Image(Arc::new(full)),
                                extra: None,
                                user_data: UserData::default(),
                            };
                        }
                        3 => {
                            let cols = (cr.u16()? as u32).max(1);
                            let rows = (cr.u16()? as u32).max(1);
                            validate_dimensions(cols, rows)?;
                            pixel_bytes = pixel_bytes
                                .saturating_sub(decoded_cel_bytes(&layer.cels[frame_idx].data))
                                .saturating_add(tile_grid_bytes(cols, rows));
                            check_cel_bytes(pixel_bytes)?;
                            let bits_per_tile = cr.u16()?;
                            let mask_id = cr.u32()?;
                            let mask_x = cr.u32()?;
                            let mask_y = cr.u32()?;
                            let mask_diag = cr.u32()?;
                            let _ = cr.take(10)?;
                            let comp = cr.take(cr.remaining())?;
                            let total_cells = (cols as usize)
                                .checked_mul(rows as usize)
                                .ok_or_else(|| ase_err("Tilemap grid overflow"))?;
                            let bytes_per_tile = match bits_per_tile {
                                8 => 1,
                                16 => 2,
                                _ => 4,
                            };
                            let raw = zlib_decompress(comp, total_cells * bytes_per_tile, ExtraBytes::Reject)?;
                            let mut grid = TileGrid::new(cols, rows);
                            let mut tr = BinReader::new(&raw);
                            for idx in 0..total_cells {
                                let val = match bits_per_tile {
                                    8 => tr.u8()? as u32,
                                    16 => tr.u16()? as u32,
                                    _ => tr.u32()?,
                                };
                                grid.cells[idx] = TileRef {
                                    index: val & mask_id,
                                    flip_x: (val & mask_x) != 0,
                                    flip_y: (val & mask_y) != 0,
                                    flip_diag: (val & mask_diag) != 0,
                                };
                            }
                            layer.cels[frame_idx] = Cel {
                                opacity: cel_opacity,
                                z_index,
                                x: cel_x,
                                y: cel_y,
                                data: CelData::Tilemap(Arc::new(grid)),
                                extra: None,
                                user_data: UserData::default(),
                            };
                        }
                        other => {
                            warnings.push(format!(
                                "Unknown cel type {other} in frame {frame_idx} on layer '{}'; dropped",
                                layer.name
                            ));
                        }
                    }
                }
                CHUNK_TAGS => {
                    let first_tag = tags.len();
                    let count = cr.u16()? as usize;
                    let _ = cr.take(8)?;
                    for _ in 0..count {
                        let from = cr.u16()? as usize;
                        let to = cr.u16()? as usize;
                        let dir = cr.u8()?;
                        let repeat = cr.u16()?;
                        let _ = cr.take(6)?;
                        let cr_r = cr.u8()?;
                        let cr_g = cr.u8()?;
                        let cr_b = cr.u8()?;
                        let _ = cr.u8()?;
                        let tag_name = cr.string()?;
                        tags.push(FrameTag {
                            id: alloc_id(),
                            name: tag_name,
                            from: from.min(num_frames - 1),
                            to: to.min(num_frames - 1),
                            direction: PlaybackDirection::from_aseprite_id(dir),
                            color: Rgba::new(cr_r, cr_g, cr_b, 255),
                            repeat,
                            user_data: UserData::default(),
                        });
                    }
                    last = LastObject::Tags {
                        next: first_tag,
                        end: tags.len(),
                    };
                }
                CHUNK_SLICE => {
                    let key_count = cr.u32()? as usize;
                    let flags = cr.u32()?;
                    let _ = cr.u32()?;
                    let slice_name = cr.string()?;
                    last = LastObject::None;
                    // Each key takes at least 20 bytes.
                    check_count(key_count, cr.remaining(), 20, "slice keys")?;
                    let mut keys = Vec::new();
                    for _ in 0..key_count {
                        let frame = cr.u32()? as usize;
                        let x = cr.i32()?;
                        let y = cr.i32()?;
                        let width = cr.u32()?;
                        let height = cr.u32()?;
                        let center = if (flags & 1) != 0 {
                            Some((cr.i32()?, cr.i32()?, cr.u32()?, cr.u32()?))
                        } else {
                            None
                        };
                        let pivot = if (flags & 2) != 0 {
                            Some((cr.i32()?, cr.i32()?))
                        } else {
                            None
                        };
                        keys.push((
                            frame,
                            SliceKey {
                                x,
                                y,
                                width,
                                height,
                                center,
                                pivot,
                            },
                        ));
                    }
                    let before = keys.len();
                    keys.retain(|(f, _)| *f < num_frames);
                    if keys.len() != before {
                        warnings.push(format!(
                            "Slice '{slice_name}' has {} keys at frames past the last frame ({}); dropped",
                            before - keys.len(),
                            num_frames - 1
                        ));
                    }
                    // Keys are applied in frame order; on a repeated frame the later key wins.
                    keys.sort_by_key(|(f, _)| *f);
                    let before = keys.len();
                    let mut deduped: Vec<(usize, SliceKey)> = Vec::new();
                    for (f, k) in keys {
                        match deduped.last_mut() {
                            Some(last) if last.0 == f => *last = (f, k),
                            _ => deduped.push((f, k)),
                        }
                    }
                    if deduped.len() != before {
                        warnings.push(format!(
                            "Slice '{slice_name}' has {} keys on repeated frames; the last one per frame is kept",
                            before - deduped.len()
                        ));
                    }
                    let mut keys = deduped.into_iter();
                    match keys.next() {
                        Some((key_frame, key)) => {
                            slices.push(Slice {
                                id: alloc_id(),
                                name: slice_name,
                                color: DEFAULT_SLICE_COLOR,
                                key,
                                key_frame,
                                later_keys: keys.collect(),
                                user_data: UserData::default(),
                            });
                            last = LastObject::Slice(slices.len() - 1);
                        }
                        None => warnings.push(format!(
                            "Slice '{slice_name}' has no keys; dropped"
                        )),
                    }
                }
                CHUNK_CEL_EXTRA => {
                    let extra = CelExtra {
                        flags: cr.u32()?,
                        precise_x: cr.i32()?,
                        precise_y: cr.i32()?,
                        width: cr.i32()?,
                        height: cr.i32()?,
                    };
                    match last {
                        LastObject::Cel(l, f) => {
                            if let Some(cel) = layers.get_mut(l).and_then(|l| l.cels.get_mut(f)) {
                                cel.extra = Some(extra);
                            }
                        }
                        _ => warnings.push(format!(
                            "Cel extra chunk in frame {frame_idx} does not follow a cel; dropped"
                        )),
                    }
                }
                CHUNK_COLOR_PROFILE => {
                    let profile_type = cr.u16()?;
                    let flags = cr.u16()?;
                    let fixed_gamma = cr.i32()?;
                    let _ = cr.take(8)?;
                    let icc = if profile_type == COLOR_PROFILE_ICC {
                        let len = cr.u32()? as usize;
                        cr.take(len)?.to_vec()
                    } else {
                        Vec::new()
                    };
                    color_profile = Some(ColorProfile {
                        profile_type,
                        flags,
                        fixed_gamma,
                        icc,
                    });
                    last = LastObject::None;
                }
                CHUNK_EXTERNAL_FILES => {
                    let count = cr.u32()?;
                    let _ = cr.take(8)?;
                    // Each entry takes at least 14 bytes.
                    check_count(count as usize, cr.remaining(), 14, "external files")?;
                    for _ in 0..count {
                        let id = cr.u32()?;
                        let kind = cr.u8()?;
                        let _ = cr.take(7)?;
                        let name = cr.string()?;
                        external_files.push(ExternalFile { id, kind, name });
                    }
                    last = LastObject::None;
                }
                CHUNK_USER_DATA => match last {
                    LastObject::None => warnings.push(format!(
                        "User data chunk in frame {frame_idx} follows no object; dropped"
                    )),
                    LastObject::Sprite => {
                        pending_user_data.push((UserDataTarget::Sprite, payload));
                        last = LastObject::None;
                    }
                    LastObject::Layer(i) => {
                        pending_user_data.push((UserDataTarget::Layer(i), payload));
                        last = LastObject::None;
                    }
                    LastObject::Cel(l, f) => {
                        pending_user_data.push((UserDataTarget::Cel(l, f), payload));
                        last = LastObject::None;
                    }
                    LastObject::Slice(i) => {
                        pending_user_data.push((UserDataTarget::Slice(i), payload));
                        last = LastObject::None;
                    }
                    LastObject::Tags { next, end } => {
                        if next < end {
                            pending_user_data.push((UserDataTarget::Tag(next), payload));
                            last = LastObject::Tags { next: next + 1, end };
                        } else {
                            warnings.push(format!(
                                "Extra user data chunk after the tags chunk in frame {frame_idx}; dropped"
                            ));
                        }
                    }
                    LastObject::Tileset { index, next_tile } => match next_tile {
                        None => {
                            pending_user_data.push((UserDataTarget::Tileset(index), payload));
                            last = LastObject::Tileset {
                                index,
                                next_tile: Some(0),
                            };
                        }
                        Some(t) => {
                            pending_user_data.push((UserDataTarget::Tile(index, t), payload));
                            last = LastObject::Tileset {
                                index,
                                next_tile: Some(t + 1),
                            };
                        }
                    },
                    LastObject::Raw => unknown_chunks.push(RawChunk {
                        frame: frame_idx,
                        chunk_type,
                        data: payload.to_vec(),
                    }),
                },
                _ => {
                    unknown_chunks.push(RawChunk {
                        frame: frame_idx,
                        chunk_type,
                        data: payload.to_vec(),
                    });
                    last = LastObject::Raw;
                }
            }
        }
        r.pos = frame_end;
    }

    // Attach user data now that every external files entry is known.
    let ext_names: BTreeMap<u32, String> = external_files
        .iter()
        .map(|f| (f.id, f.name.clone()))
        .collect();
    let mut sprite_user_data = UserData::default();
    for (target, data) in pending_user_data {
        let ud = match read_user_data(&mut BinReader::new(data), &ext_names, &mut budget, warnings) {
            Ok(ud) => ud,
            Err(e) => {
                warnings.push(format!("Malformed user data chunk dropped: {e}"));
                continue;
            }
        };
        match target {
            UserDataTarget::Sprite => sprite_user_data = ud,
            UserDataTarget::Layer(i) => {
                if let Some(l) = layers.get_mut(i) {
                    l.user_data = ud;
                }
            }
            UserDataTarget::Cel(l, f) => {
                if let Some(cel) = layers.get_mut(l).and_then(|l| l.cels.get_mut(f)) {
                    cel.user_data = ud;
                }
            }
            // Aseprite takes tag and slice colors from their user data, and a user data chunk
            // without a color means a fully transparent color. The color moves into the object so
            // the stored user data stays canonical.
            UserDataTarget::Tag(i) => {
                if let Some(t) = tags.get_mut(i) {
                    let mut ud = ud;
                    t.color = ud.color.take().unwrap_or(Rgba::TRANSPARENT);
                    t.user_data = ud;
                }
            }
            UserDataTarget::Slice(i) => {
                if let Some(s) = slices.get_mut(i) {
                    let mut ud = ud;
                    s.color = ud.color.take().unwrap_or(Rgba::TRANSPARENT);
                    s.user_data = ud;
                }
            }
            UserDataTarget::Tileset(i) => {
                if let Some((_, ts)) = tilesets.get_mut(i) {
                    ts.user_data = ud;
                }
            }
            UserDataTarget::Tile(i, t) => {
                if let Some((_, ts)) = tilesets.get_mut(i) {
                    if t < ts.tiles.len() {
                        if ts.tile_user_data.len() <= t {
                            ts.tile_user_data.resize(t + 1, UserData::default());
                        }
                        ts.tile_user_data[t] = ud;
                    } else if !ud.is_empty() {
                        warnings.push(format!(
                            "User data for tile {t} of tileset '{}' which has {} tiles; dropped",
                            ts.name,
                            ts.tiles.len()
                        ));
                    }
                }
            }
        }
    }
    for (_, ts) in &mut tilesets {
        while ts.tile_user_data.last().is_some_and(UserData::is_empty) {
            ts.tile_user_data.pop();
        }
    }

    // Frames without a cel chunk stay `CelData::Empty` and hold no pixels.

    let palette = if palette_colors.is_empty() {
        Palette::default()
    } else {
        let mut p = Palette::from_colors(format!("{name} Palette"), palette_colors);
        for (idx, entry_name) in palette_names {
            // Indices come from the palette chunk loop, so they are in range.
            p.set_entry_name(idx, Some(entry_name))?;
        }
        p
    };
    let grid = GridConfig {
        pixel_grid_visible: true,
        tile_grid_visible: false,
        snap_to_grid: false,
        grid_width: grid_w,
        grid_height: grid_h,
        offset_x: grid_x,
        offset_y: grid_y,
    };

    let mut doc = Document::from_decoded_parts(
        name.trim_end_matches(".aseprite").trim_end_matches(".ase"),
        width,
        height,
        (px_w, px_h),
        color_mode,
        palette,
        layers,
        frames,
        tags,
        slices,
        tilesets.into_iter().map(|(_, ts)| ts).collect(),
        grid,
    )?;
    doc.user_data = sprite_user_data;
    doc.color_profile = color_profile;
    doc.external_files = external_files;
    doc.unknown_chunks = unknown_chunks;
    doc.group_blend_valid = (header_flags & HEADER_FLAG_GROUP_BLEND) != 0;
    Ok(doc)
}
