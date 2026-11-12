use crate::{
    blend::BlendMode,
    canvas::CanvasBuffer,
    color::Rgba,
    document::{
        Cel, CelData, ColorMode, Document, Frame, FrameTag, GridConfig, Layer, LayerId, LayerKind,
        PlaybackDirection, Slice, SliceKey,
    },
    error::{validate_dimensions, SpriteError},
    palette::Palette,
    tilemap::{
        TileGrid, TileRef, Tileset, ASE_TILE_FLIP_DIAG, ASE_TILE_FLIP_X, ASE_TILE_FLIP_Y,
        ASE_TILE_INDEX_MASK,
    },
};
use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
use std::io::{Read, Write};

const ASE_FILE_MAGIC: u16 = 0xA5E0;
const ASE_FRAME_MAGIC: u16 = 0xF1FA;

const CHUNK_OLD_PALETTE_A: u16 = 0x0004;
const CHUNK_OLD_PALETTE_B: u16 = 0x0011;
const CHUNK_LAYER: u16 = 0x2004;
const CHUNK_CEL: u16 = 0x2005;
const CHUNK_TAGS: u16 = 0x2018;
const CHUNK_PALETTE: u16 = 0x2019;
const CHUNK_SLICE: u16 = 0x2022;
const CHUNK_TILESET: u16 = 0x2023;

const MAX_DECOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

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

fn zlib_decompress(compressed: &[u8], max_bytes: u64) -> Result<Vec<u8>, SpriteError> {
    let dec = ZlibDecoder::new(compressed);
    let mut limited = dec.take(max_bytes + 1);
    let mut out = Vec::new();
    limited
        .read_to_end(&mut out)
        .map_err(|e| ase_err(format!("zlib decompress failed: {e}")))?;
    if out.len() as u64 > max_bytes {
        return Err(ase_err("Decompressed chunk exceeded 64 MiB safety cap"));
    }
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

/// Encodes `Document` into a genuine Aseprite v1.3 `.ase` / `.aseprite` binary file (32-bit RGBA depth).
pub fn encode_aseprite(doc: &Document) -> Result<Vec<u8>, SpriteError> {
    let width = doc.width().min(u16::MAX as u32) as u16;
    let height = doc.height().min(u16::MAX as u32) as u16;
    let frame_count = doc.frame_count().min(u16::MAX as usize) as u16;

    let mut ordered_layers: Vec<(&Layer, u16)> = Vec::new();
    let mut visited = std::collections::HashSet::with_capacity(doc.layers().len());
    collect_layers_dfs(doc.layers(), None, 0, &mut visited, &mut ordered_layers);

    // Map tileset IDs to sequential 0-based indices for Layer chunks
    let tilesets = doc.tilesets();

    let mut frames_bytes = Vec::new();

    for frame_idx in 0..(frame_count as usize) {
        let mut chunk_count = 0u32;
        let mut frame_payload = Vec::new();

        if frame_idx == 0 {
            // 1. Palette chunk (0x2019)
            let colors = doc.palette.colors();
            if !colors.is_empty() {
                let mut pw = BinWriter::with_capacity(20 + colors.len() * 6);
                pw.u32(colors.len() as u32);
                pw.u32(0);
                pw.u32((colors.len() - 1) as u32);
                pw.zeros(8);
                for c in colors {
                    pw.u16(0);
                    pw.u8(c.r);
                    pw.u8(c.g);
                    pw.u8(c.b);
                    pw.u8(c.a);
                }
                write_chunk(&mut frame_payload, CHUNK_PALETTE, &pw.buf);
                chunk_count += 1;
            }

            // 2. Tileset chunks (0x2023)
            for (ts_seq_idx, ts) in tilesets.iter().enumerate() {
                let cap = (ts.tile_width as usize)
                    .checked_mul(ts.tile_height as usize)
                    .and_then(|px| px.checked_mul(4))
                    .and_then(|b| b.checked_mul(ts.tiles.len()))
                    .ok_or_else(|| ase_err("Tileset byte size overflow"))?;
                let mut raw_tiles = Vec::with_capacity(cap);
                for tile_buf in &ts.tiles {
                    raw_tiles.extend_from_slice(tile_buf.raw_rgba());
                }
                let compressed = zlib_compress(&raw_tiles)?;
                let mut tw = BinWriter::with_capacity(48 + compressed.len());
                tw.u32(ts_seq_idx as u32);
                tw.u32(2); // Flag 2 = include tiles inside this file
                tw.u32(ts.tiles.len() as u32);
                tw.u16(ts.tile_width as u16);
                tw.u16(ts.tile_height as u16);
                tw.i16(1);
                tw.zeros(14);
                tw.string(&ts.name);
                tw.u32(compressed.len() as u32);
                tw.bytes(&compressed);
                write_chunk(&mut frame_payload, CHUNK_TILESET, &tw.buf);
                chunk_count += 1;
            }

            // 3. Layer chunks (0x2004)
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
                let layer_type: u16 = match layer.kind {
                    LayerKind::Image | LayerKind::Reference => 0,
                    LayerKind::Group => 1,
                    LayerKind::Tilemap { .. } => 2,
                };
                let mut lw = BinWriter::with_capacity(32 + layer.name.len());
                lw.u16(flags);
                lw.u16(layer_type);
                lw.u16(depth);
                lw.u16(0);
                lw.u16(0);
                lw.u16(layer.blend_mode.to_aseprite_id());
                lw.u8(layer.opacity);
                lw.zeros(3);
                lw.string(&layer.name);
                if let LayerKind::Tilemap { tileset_id } = layer.kind {
                    let ts_idx = tilesets
                        .iter()
                        .position(|t| t.id == tileset_id)
                        .unwrap_or(0) as u32;
                    lw.u32(ts_idx);
                }
                write_chunk(&mut frame_payload, CHUNK_LAYER, &lw.buf);
                chunk_count += 1;
            }

            // 4. Tags chunk (0x2018)
            if !doc.tags().is_empty() {
                let mut tw = BinWriter::with_capacity(16 + doc.tags().len() * 24);
                tw.u16(doc.tags().len() as u16);
                tw.zeros(8);
                for tag in doc.tags() {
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
                write_chunk(&mut frame_payload, CHUNK_TAGS, &tw.buf);
                chunk_count += 1;
            }

            // 5. Slice chunks (0x2022)
            for slice in doc.slices() {
                let mut flags = 0u32;
                if slice.key.center.is_some() {
                    flags |= 1;
                }
                if slice.key.pivot.is_some() {
                    flags |= 2;
                }
                let mut sw = BinWriter::with_capacity(48 + slice.name.len());
                sw.u32(1); // 1 slice key
                sw.u32(flags);
                sw.u32(0);
                sw.string(&slice.name);
                sw.u32(0); // frame 0
                sw.i32(slice.key.x);
                sw.i32(slice.key.y);
                sw.u32(slice.key.width);
                sw.u32(slice.key.height);
                if let Some((cx, cy, cw, ch)) = slice.key.center {
                    sw.i32(cx);
                    sw.i32(cy);
                    sw.u32(cw);
                    sw.u32(ch);
                }
                if let Some((px, py)) = slice.key.pivot {
                    sw.i32(px);
                    sw.i32(py);
                }
                write_chunk(&mut frame_payload, CHUNK_SLICE, &sw.buf);
                chunk_count += 1;
            }
        }

        // 6. Cel chunks (0x2005) for this frame
        for (layer_seq_idx, &(layer, _)) in ordered_layers.iter().enumerate() {
            let Some(cel) = layer.cels.get(frame_idx) else {
                continue;
            };
            match &cel.data {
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
                    write_chunk(&mut frame_payload, CHUNK_CEL, &cw.buf);
                    chunk_count += 1;
                }
                CelData::Image(buf) => {
                    if buf.is_empty() && !layer
                        .cels
                        .iter()
                        .any(|c| matches!(c.data, CelData::Linked { source_frame } if source_frame == frame_idx))
                    {
                        continue;
                    }
                    let compressed = zlib_compress(buf.raw_rgba())?;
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
                    write_chunk(&mut frame_payload, CHUNK_CEL, &cw.buf);
                    chunk_count += 1;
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
                    write_chunk(&mut frame_payload, CHUNK_CEL, &cw.buf);
                    chunk_count += 1;
                }
            }
        }

        let frame_total_bytes = (16 + frame_payload.len()) as u32;
        let duration_ms = doc.frames()[frame_idx].duration_ms;
        let old_chunks = chunk_count.min(0xFFFF) as u16;
        let mut fh = BinWriter::with_capacity(16);
        fh.u32(frame_total_bytes);
        fh.u16(ASE_FRAME_MAGIC);
        fh.u16(old_chunks);
        fh.u16(duration_ms);
        fh.zeros(2);
        fh.u32(chunk_count);

        frames_bytes.extend_from_slice(&fh.buf);
        frames_bytes.extend_from_slice(&frame_payload);
    }

    let file_size = (128 + frames_bytes.len()) as u32;
    let mut header = BinWriter::with_capacity(128 + frames_bytes.len());
    header.u32(file_size);
    header.u16(ASE_FILE_MAGIC);
    header.u16(frame_count);
    header.u16(width);
    header.u16(height);
    header.u16(32); // RGBA color depth
    header.u32(1); // Layer opacity valid flag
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

/// Decodes a binary `.ase` / `.aseprite` file (RGBA, Grayscale, or Indexed) into a `Document`.
pub fn decode_aseprite(name: &str, bytes: &[u8]) -> Result<Document, SpriteError> {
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

        for _ in 0..chunk_count {
            if r.pos + 6 > frame_end {
                break;
            }
            let chunk_start = r.pos;
            let chunk_size = r.u32()? as usize;
            let chunk_type = r.u16()?;
            if chunk_size < 6 || chunk_start + chunk_size > frame_end {
                return Err(ase_err(format!(
                    "Malformed chunk 0x{chunk_type:04X} of size {chunk_size} in frame {frame_idx}"
                )));
            }
            let payload = r.take(chunk_size - 6)?;
            let mut cr = BinReader::new(payload);

            match chunk_type {
                CHUNK_PALETTE => {
                    let new_size = (cr.u32()? as usize).min(4096);
                    let first = cr.u32()? as usize;
                    let last = cr.u32()? as usize;
                    let _ = cr.take(8)?;
                    if palette_colors.len() < new_size {
                        palette_colors.resize(new_size, Rgba::BLACK);
                    }
                    if first <= last {
                        let end_idx = last.min(new_size.saturating_sub(1));
                        for slot in palette_colors.iter_mut().take(end_idx + 1).skip(first) {
                            let entry_flags = cr.u16()?;
                            let red = cr.u8()?;
                            let green = cr.u8()?;
                            let blue = cr.u8()?;
                            let alpha = cr.u8()?;
                            if (entry_flags & 1) != 0 {
                                let _entry_name = cr.string()?;
                            }
                            *slot = Rgba::new(red, green, blue, alpha);
                        }
                    }
                }
                CHUNK_OLD_PALETTE_A | CHUNK_OLD_PALETTE_B if palette_colors.is_empty() => {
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
                    let num_tiles = (cr.u32()? as usize).min(4096);
                    let tw = (cr.u16()? as u32).max(1);
                    let th = (cr.u16()? as u32).max(1);
                    let _base_idx = cr.i16()?;
                    let _ = cr.take(14)?;
                    let ts_name = cr.string()?;
                    if (ts_flags & 1) != 0 {
                        let _ext_file = cr.u32()?;
                        let _ext_id = cr.u32()?;
                    }
                    let internal_id = alloc_id();
                    let mut ts = Tileset::new(internal_id, ts_name, tw, th)?;
                    ts.tiles.clear();

                    if (ts_flags & 2) != 0 && cr.remaining() >= 4 {
                        let comp_len = cr.u32()? as usize;
                        let comp_bytes = cr.take(comp_len)?;
                        let raw = zlib_decompress(comp_bytes, MAX_DECOMPRESSED_BYTES)?;
                        let px_per_tile = (tw as usize)
                            .checked_mul(th as usize)
                            .ok_or_else(|| ase_err("Tileset dimensions overflow"))?;
                        let total_px = px_per_tile
                            .checked_mul(num_tiles)
                            .ok_or_else(|| ase_err("Tileset total pixel count overflow"))?;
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
                            ts.tiles.push(CanvasBuffer::from_rgba_vec(tw, th, slice)?);
                        }
                    }
                    if ts.tiles.is_empty() {
                        ts.tiles.push(CanvasBuffer::new(tw, th)?);
                    }
                    tilesets.push((external_ts_id, ts));
                }
                CHUNK_LAYER => {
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

                    while parent_stack.last().is_some_and(|&(lvl, _)| lvl >= child_level) {
                        parent_stack.pop();
                    }
                    let parent_id = parent_stack.last().map(|&(_, id)| id);
                    let id = alloc_id();

                    let kind = match layer_type {
                        1 => {
                            parent_stack.push((child_level, id));
                            LayerKind::Group
                        }
                        2 => {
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
                        _ => LayerKind::Image,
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
                            (0..num_frames)
                                .map(|_| {
                                    Cel::with_tilemap(TileGrid::new(
                                        width.div_ceil(tw),
                                        height.div_ceil(th),
                                    ))
                                })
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
                        opacity: if (header_flags & 1) != 0 {
                            raw_opacity
                        } else {
                            255
                        },
                        blend_mode: BlendMode::from_aseprite_id(blend_id),
                        cels,
                        reference: None,
                    });
                }
                CHUNK_CEL => {
                    let layer_idx = cr.u16()? as usize;
                    let cel_x = cr.i16()? as i32;
                    let cel_y = cr.i16()? as i32;
                    let cel_opacity = cr.u8()?;
                    let cel_type = cr.u16()?;
                    let z_index = cr.i16()?;
                    let _ = cr.take(5)?;

                    let Some(layer) = layers.get_mut(layer_idx) else {
                        continue;
                    };
                    if frame_idx >= layer.cels.len() {
                        continue;
                    }

                    match cel_type {
                        1 => {
                            let linked_frame = cr.u16()? as usize;
                            let safe_src = linked_frame.min(num_frames - 1);
                            if safe_src != frame_idx {
                                layer.cels[frame_idx] = Cel {
                                    opacity: cel_opacity,
                                    z_index,
                                    x: 0,
                                    y: 0,
                                    data: CelData::Linked {
                                        source_frame: safe_src,
                                    },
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
                            validate_dimensions(cw, ch)?;
                            let raw_pixels = if cel_type == 2 {
                                zlib_decompress(rem, MAX_DECOMPRESSED_BYTES)?
                            } else {
                                rem.to_vec()
                            };
                            let px_count = (cw as usize)
                                .checked_mul(ch as usize)
                                .ok_or_else(|| ase_err("Cel dimensions overflow"))?;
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
                                data: CelData::Image(full),
                            };
                        }
                        3 => {
                            let cols = (cr.u16()? as u32).max(1);
                            let rows = (cr.u16()? as u32).max(1);
                            validate_dimensions(cols, rows)?;
                            let bits_per_tile = cr.u16()?;
                            let mask_id = cr.u32()?;
                            let mask_x = cr.u32()?;
                            let mask_y = cr.u32()?;
                            let mask_diag = cr.u32()?;
                            let _ = cr.take(10)?;
                            let comp = cr.take(cr.remaining())?;
                            let raw = zlib_decompress(comp, MAX_DECOMPRESSED_BYTES)?;
                            let mut grid = TileGrid::new(cols, rows);
                            let total_cells = (cols as usize)
                                .checked_mul(rows as usize)
                                .ok_or_else(|| ase_err("Tilemap grid overflow"))?;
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
                                data: CelData::Tilemap(grid),
                            };
                        }
                        _ => {}
                    }
                }
                CHUNK_TAGS => {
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
                        });
                    }
                }
                CHUNK_SLICE => {
                    let key_count = cr.u32()? as usize;
                    let flags = cr.u32()?;
                    let _ = cr.u32()?;
                    let slice_name = cr.string()?;
                    if key_count >= 1 {
                        let _frame_num = cr.u32()?;
                        let sx = cr.i32()?;
                        let sy = cr.i32()?;
                        let sw = cr.u32()?.max(1);
                        let sh = cr.u32()?.max(1);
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
                        slices.push(Slice {
                            id: alloc_id(),
                            name: slice_name,
                            color: Rgba::new(0, 190, 255, 255),
                            key: SliceKey {
                                x: sx,
                                y: sy,
                                width: sw,
                                height: sh,
                                center,
                                pivot,
                            },
                        });
                    }
                }
                _ => {}
            }
        }
        r.pos = frame_end;
    }

    // Materialize empty image cels into blank CanvasBuffers for consistent layer structure
    for layer in &mut layers {
        if layer.kind == LayerKind::Image {
            for cel in &mut layer.cels {
                if matches!(cel.data, CelData::Empty) {
                    cel.data = CelData::Image(CanvasBuffer::new(width, height)?);
                }
            }
        }
    }

    let palette = if palette_colors.is_empty() {
        Palette::default()
    } else {
        Palette::from_colors(format!("{name} Palette"), palette_colors)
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

    Document::from_decoded_parts(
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
    )
}
