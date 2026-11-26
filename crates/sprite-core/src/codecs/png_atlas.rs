use crate::{
    canvas::CanvasBuffer,
    document::{Cel, ColorMode, Document, Frame, GridConfig, Layer, LayerKind, PlaybackDirection},
    error::{check_cel_bytes, check_frames, validate_buffer_dimensions, validate_dimensions, SpriteError,
        MAX_BUFFER_DIM,
    },
    palette::Palette,
    userdata::UserData,
    blend::BlendMode,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

fn png_err(msg: impl Into<String>) -> SpriteError {
    SpriteError::CodecError {
        format: "png".into(),
        message: msg.into(),
    }
}

/// Encodes `canvas` as an RGBA PNG, scaled up by `scale` with nearest neighbor. At scale 1 the
/// canvas is encoded in place, with no copy.
pub fn encode_png_canvas(canvas: &CanvasBuffer, scale: u32) -> Result<Vec<u8>, SpriteError> {
    let scaled_copy;
    let scaled = if scale > 1 {
        scaled_copy = canvas.scale_integer(scale)?;
        &scaled_copy
    } else {
        canvas
    };
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, scaled.width(), scaled.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| png_err(format!("PNG header error: {e}")))?;
        writer
            .write_image_data(scaled.raw_rgba())
            .map_err(|e| png_err(format!("PNG encode error: {e}")))?;
    }
    Ok(out)
}

/// Decodes a PNG into a buffer of at most `MAX_BUFFER_DIM` per side (sprite sheets can be wider
/// than a sprite). `import_png_document` applies the tighter sprite cap.
pub fn decode_png_canvas(bytes: &[u8]) -> Result<CanvasBuffer, SpriteError> {
    decode_png_canvas_checked(bytes, validate_buffer_dimensions)
}

/// Decodes a PNG after `check` accepts its header dimensions, so nothing is allocated for an
/// image that is too large.
fn decode_png_canvas_checked(
    bytes: &[u8],
    check: fn(u32, u32) -> Result<(), SpriteError>,
) -> Result<CanvasBuffer, SpriteError> {
    // Bound the png crate's own allocations (image data plus text and ICC chunks) to one
    // largest-buffer image, instead of its 64 MiB default.
    let limit = MAX_BUFFER_DIM as usize * MAX_BUFFER_DIM as usize * 4;
    let mut decoder = png::Decoder::new_with_limits(bytes, png::Limits { bytes: limit });
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| png_err(format!("Invalid PNG header: {e}")))?;
    let info = reader.info();
    let width = info.width;
    let height = info.height;
    check(width, height)?;

    // Reserve room for the RGBA result up front so expanding in place below never reallocates.
    let rgba_len = (width as usize) * (height as usize) * 4;
    let mut raw = Vec::with_capacity(reader.output_buffer_size().max(rgba_len));
    raw.resize(reader.output_buffer_size(), 0u8);
    let out_info = reader
        .next_frame(&mut raw)
        .map_err(|e| png_err(format!("PNG decode error: {e}")))?;
    // Read through IEND so a file truncated after the image data is still reported as corrupt.
    reader
        .finish()
        .map_err(|e| png_err(format!("PNG truncated or corrupt after image data: {e}")))?;

    // Expand to RGBA in place, walking backwards so each source pixel is read before its slot is
    // overwritten. Only one pixel buffer is ever alive.
    let px_count = (width as usize) * (height as usize);
    let channels = match out_info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        png::ColorType::Indexed => return Err(png_err("Unexpanded indexed PNG encountered")),
    };
    if out_info.buffer_size() < px_count * channels {
        return Err(png_err("PNG image data shorter than its dimensions"));
    }
    let mut rgba = raw;
    rgba.truncate(px_count * channels);
    rgba.resize(px_count * 4, 0);
    if channels != 4 {
        for i in (0..px_count).rev() {
            let src = i * channels;
            let px = match channels {
                3 => [rgba[src], rgba[src + 1], rgba[src + 2], 255],
                2 => [rgba[src], rgba[src], rgba[src], rgba[src + 1]],
                _ => [rgba[src], rgba[src], rgba[src], 255],
            };
            rgba[i * 4..i * 4 + 4].copy_from_slice(&px);
        }
    }
    CanvasBuffer::from_rgba_vec(width, height, rgba)
}

pub fn import_png_document(name: &str, bytes: &[u8]) -> Result<Document, SpriteError> {
    let canvas = decode_png_canvas_checked(bytes, validate_dimensions)?;
    let palette = Palette::quantize_from_canvas(&canvas, 32);
    let w = canvas.width();
    let h = canvas.height();
    let layer = Layer {
        id: 1,
        name: "Layer 1".into(),
        kind: LayerKind::Image,
        parent_id: None,
        visible: true,
        locked: false,
        continuous: false,
        collapsed: false,
        opacity: 255,
        blend_mode: BlendMode::Normal,
        cels: vec![Cel::with_image(canvas)],
        reference: None,
        uuid: None,
        lock_movement: false,
        background: false,
        reference_layer: false,
        user_data: UserData::default(),
    };
    Document::from_decoded_parts(
        name,
        w,
        h,
        (1, 1),
        ColorMode::Rgba,
        palette,
        vec![layer],
        vec![Frame { duration_ms: 100 }],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        GridConfig::default(),
    )
}

// --- Sprite Sheet Exporter & Importer ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AtlasLayout {
    HorizontalStrip,
    VerticalStrip,
    Rows { columns: u32 },
    Columns { rows: u32 },
    Packed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AtlasJsonFormat {
    #[default]
    Hash,
    Array,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpritesheetExportOptions {
    pub layout: AtlasLayout,
    pub json_format: AtlasJsonFormat,
    pub trim: bool,
    pub border_padding: u32,
    pub shape_padding: u32,
    pub extrude: bool,
    pub scale: u32,
    pub tag_id: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct SpritesheetArtifact {
    pub png_bytes: Vec<u8>,
    pub metadata_json: String,
    pub width: u32,
    pub height: u32,
}

struct PreparedFrame {
    frame_idx: usize,
    duration_ms: u16,
    cropped: CanvasBuffer,
    trimmed: bool,
    src_x: u32,
    src_y: u32,
    src_w: u32,
    src_h: u32,
    dst_x: u32,
    dst_y: u32,
}

pub fn export_spritesheet(
    doc: &Document,
    opts: &SpritesheetExportOptions,
) -> Result<SpritesheetArtifact, SpriteError> {
    let frame_indices: Vec<usize> = if let Some(tid) = opts.tag_id {
        let tag = doc.tags().iter().find(|t| t.id == tid).ok_or_else(|| {
            SpriteError::InvalidArgument {
                message: format!("Tag {tid} not found"),
            }
        })?;
        (tag.from..=tag.to.min(doc.frame_count() - 1)).collect()
    } else {
        (0..doc.frame_count()).collect()
    };

    let orig_w = doc.width();
    let orig_h = doc.height();
    let ext = u32::from(opts.extrude);

    let mut items = Vec::with_capacity(frame_indices.len());
    for &f_idx in &frame_indices {
        let comp = doc.composite_frame(f_idx, false);
        let (cropped, trimmed, sx, sy, sw, sh) = if opts.trim {
            if let Some((bx, by, bw, bh)) = comp.trim_bounds() {
                (
                    comp.crop(bx, by, bw, bh)?,
                    bw != orig_w || bh != orig_h,
                    bx,
                    by,
                    bw,
                    bh,
                )
            } else {
                (CanvasBuffer::new(1, 1)?, true, 0, 0, 1, 1)
            }
        } else {
            (comp, false, 0, 0, orig_w, orig_h)
        };
        items.push(PreparedFrame {
            frame_idx: f_idx,
            duration_ms: doc.frames()[f_idx].duration_ms,
            cropped,
            trimmed,
            src_x: sx,
            src_y: sy,
            src_w: sw,
            src_h: sh,
            dst_x: 0,
            dst_y: 0,
        });
    }

    let bp = opts.border_padding;
    let sp = opts.shape_padding + ext * 2;
    let item_count = items.len();
    let count = item_count as u32;

    let (atlas_w, atlas_h) = match opts.layout {
        AtlasLayout::HorizontalStrip => {
            let mut x = bp + ext;
            let mut max_h = 1u32;
            for (i, item) in items.iter_mut().enumerate() {
                item.dst_x = x;
                item.dst_y = bp + ext;
                x += item.src_w;
                if i + 1 < item_count {
                    x += sp;
                }
                max_h = max_h.max(item.src_h);
            }
            (x + ext + bp, bp * 2 + ext * 2 + max_h)
        }
        AtlasLayout::VerticalStrip => {
            let mut y = bp + ext;
            let mut max_w = 1u32;
            for (i, item) in items.iter_mut().enumerate() {
                item.dst_x = bp + ext;
                item.dst_y = y;
                y += item.src_h;
                if i + 1 < item_count {
                    y += sp;
                }
                max_w = max_w.max(item.src_w);
            }
            (bp * 2 + ext * 2 + max_w, y + ext + bp)
        }
        AtlasLayout::Rows { columns } => {
            let cols = columns.max(1);
            let rows = count.div_ceil(cols).max(1);
            let cell_w = items.iter().map(|i| i.src_w).max().unwrap_or(orig_w);
            let cell_h = items.iter().map(|i| i.src_h).max().unwrap_or(orig_h);
            for (idx, item) in items.iter_mut().enumerate() {
                let col = (idx as u32) % cols;
                let row = (idx as u32) / cols;
                item.dst_x = bp + ext + col * (cell_w + sp);
                item.dst_y = bp + ext + row * (cell_h + sp);
            }
            (
                bp * 2 + ext * 2 + cols * cell_w + cols.saturating_sub(1) * sp,
                bp * 2 + ext * 2 + rows * cell_h + rows.saturating_sub(1) * sp,
            )
        }
        AtlasLayout::Columns { rows } => {
            let r_cnt = rows.max(1);
            let cols = count.div_ceil(r_cnt).max(1);
            let cell_w = items.iter().map(|i| i.src_w).max().unwrap_or(orig_w);
            let cell_h = items.iter().map(|i| i.src_h).max().unwrap_or(orig_h);
            for (idx, item) in items.iter_mut().enumerate() {
                let col = (idx as u32) / r_cnt;
                let row = (idx as u32) % r_cnt;
                item.dst_x = bp + ext + col * (cell_w + sp);
                item.dst_y = bp + ext + row * (cell_h + sp);
            }
            (
                bp * 2 + ext * 2 + cols * cell_w + cols.saturating_sub(1) * sp,
                bp * 2 + ext * 2 + r_cnt * cell_h + r_cnt.saturating_sub(1) * sp,
            )
        }
        AtlasLayout::Packed => {
            let total_area: u64 = items
                .iter()
                .map(|i| ((i.src_w + sp) as u64) * ((i.src_h + sp) as u64))
                .sum();
            let target_w = ((total_area as f64).sqrt().ceil() as u32)
                .max(items.iter().map(|i| i.src_w + bp * 2 + ext * 2).max().unwrap_or(16));
            let mut cur_x = bp + ext;
            let mut cur_y = bp + ext;
            let mut shelf_h = 0u32;
            let mut max_w = 1u32;
            for item in &mut items {
                if cur_x > bp + ext && cur_x + item.src_w + ext + bp > target_w {
                    cur_x = bp + ext;
                    cur_y += shelf_h + sp;
                    shelf_h = 0;
                }
                item.dst_x = cur_x;
                item.dst_y = cur_y;
                cur_x += item.src_w + sp;
                shelf_h = shelf_h.max(item.src_h);
                max_w = max_w.max(item.dst_x + item.src_w + ext + bp);
            }
            (max_w, cur_y + shelf_h + ext + bp)
        }
    };

    let mut atlas = CanvasBuffer::new(atlas_w.max(1), atlas_h.max(1))?;
    for item in &items {
        let dx = item.dst_x as i32;
        let dy = item.dst_y as i32;
        let cw = item.src_w as i32;
        let ch = item.src_h as i32;
        for ly in 0..ch {
            for lx in 0..cw {
                atlas.set_pixel(dx + lx, dy + ly, item.cropped.get_pixel(lx, ly));
            }
        }
        if opts.extrude {
            for lx in 0..cw {
                atlas.set_pixel(dx + lx, dy - 1, item.cropped.get_pixel(lx, 0));
                atlas.set_pixel(dx + lx, dy + ch, item.cropped.get_pixel(lx, ch - 1));
            }
            for ly in 0..ch {
                atlas.set_pixel(dx - 1, dy + ly, item.cropped.get_pixel(0, ly));
                atlas.set_pixel(dx + cw, dy + ly, item.cropped.get_pixel(cw - 1, ly));
            }
            atlas.set_pixel(dx - 1, dy - 1, item.cropped.get_pixel(0, 0));
            atlas.set_pixel(dx + cw, dy - 1, item.cropped.get_pixel(cw - 1, 0));
            atlas.set_pixel(dx - 1, dy + ch, item.cropped.get_pixel(0, ch - 1));
            atlas.set_pixel(dx + cw, dy + ch, item.cropped.get_pixel(cw - 1, ch - 1));
        }
    }

    let scale = opts.scale.clamp(1, 32);
    let final_w = atlas
        .width()
        .checked_mul(scale)
        .ok_or(SpriteError::InvalidDimensions {
            width: u32::MAX,
            height: atlas.height(),
        })?;
    let final_h = atlas
        .height()
        .checked_mul(scale)
        .ok_or(SpriteError::InvalidDimensions {
            width: final_w,
            height: u32::MAX,
        })?;
    let png_bytes = encode_png_canvas(&atlas, scale)?;

    let frames_val = match opts.json_format {
        AtlasJsonFormat::Hash => {
            let mut map = serde_json::Map::new();
            for item in &items {
                let key = format!("{} {}.aseprite", doc.name, item.frame_idx);
                map.insert(
                    key,
                    json!({
                        "frame": { "x": item.dst_x * scale, "y": item.dst_y * scale, "w": item.src_w * scale, "h": item.src_h * scale },
                        "rotated": false,
                        "trimmed": item.trimmed,
                        "spriteSourceSize": { "x": item.src_x * scale, "y": item.src_y * scale, "w": item.src_w * scale, "h": item.src_h * scale },
                        "sourceSize": { "w": orig_w * scale, "h": orig_h * scale },
                        "duration": item.duration_ms
                    }),
                );
            }
            serde_json::Value::Object(map)
        }
        AtlasJsonFormat::Array => serde_json::Value::Array(
            items
                .iter()
                .map(|item| {
                    json!({
                        "filename": format!("{} {}.aseprite", doc.name, item.frame_idx),
                        "frame": { "x": item.dst_x * scale, "y": item.dst_y * scale, "w": item.src_w * scale, "h": item.src_h * scale },
                        "rotated": false,
                        "trimmed": item.trimmed,
                        "spriteSourceSize": { "x": item.src_x * scale, "y": item.src_y * scale, "w": item.src_w * scale, "h": item.src_h * scale },
                        "sourceSize": { "w": orig_w * scale, "h": orig_h * scale },
                        "duration": item.duration_ms
                    })
                })
                .collect(),
        ),
    };

    let tags_json: Vec<_> = doc
        .tags()
        .iter()
        .map(|t| {
            let dir_str = match t.direction {
                PlaybackDirection::Forward => "forward",
                PlaybackDirection::Reverse => "reverse",
                PlaybackDirection::PingPong => "pingpong",
                PlaybackDirection::PingPongReverse => "pingpong_reverse",
            };
            json!({
                "name": t.name,
                "from": t.from,
                "to": t.to,
                "direction": dir_str,
                "color": t.color.to_hex(true)
            })
        })
        .collect();

    let layers_json: Vec<_> = doc
        .layers()
        .iter()
        .filter(|l| l.visible && l.kind != LayerKind::Reference)
        .map(|l| {
            json!({
                "name": l.name,
                "opacity": l.opacity,
                "blendMode": format!("{:?}", l.blend_mode).to_ascii_lowercase()
            })
        })
        .collect();

    let slices_json: Vec<_> = doc
        .slices()
        .iter()
        .map(|s| {
            let mut k = json!({
                "frame": 0,
                "bounds": { "x": s.key.x * scale as i32, "y": s.key.y * scale as i32, "w": s.key.width * scale, "h": s.key.height * scale }
            });
            if let Some((cx, cy, cw, ch)) = s.key.center {
                k["center"] = json!({ "x": cx * scale as i32, "y": cy * scale as i32, "w": cw * scale, "h": ch * scale });
            }
            if let Some((px, py)) = s.key.pivot {
                k["pivot"] = json!({ "x": px * scale as i32, "y": py * scale as i32 });
            }
            json!({
                "name": s.name,
                "color": s.color.to_hex(true),
                "keys": [k]
            })
        })
        .collect();

    let metadata = json!({
        "frames": frames_val,
        "meta": {
            "app": "SpriteStudio",
            "version": crate::ENGINE_VERSION,
            "image": format!("{}.png", doc.name),
            "format": "RGBA8888",
            "size": { "w": final_w, "h": final_h },
            "scale": scale.to_string(),
            "frameTags": tags_json,
            "layers": layers_json,
            "slices": slices_json
        }
    });

    let metadata_json = serde_json::to_string_pretty(&metadata)
        .map_err(|e| png_err(format!("Failed to serialize JSON atlas metadata: {e}")))?;

    Ok(SpritesheetArtifact {
        png_bytes,
        metadata_json,
        width: final_w,
        height: final_h,
    })
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SpritesheetImportOptions {
    pub tile_width: u32,
    pub tile_height: u32,
    pub offset_x: u32,
    pub offset_y: u32,
    pub spacing_x: u32,
    pub spacing_y: u32,
    pub frame_duration_ms: u16,
    pub skip_empty_tiles: bool,
}

pub fn import_spritesheet_grid(
    name: &str,
    png_bytes: &[u8],
    opts: &SpritesheetImportOptions,
) -> Result<Document, SpriteError> {
    validate_dimensions(opts.tile_width, opts.tile_height)?;
    let sheet = decode_png_canvas(png_bytes)?;
    let mut cels = Vec::new();
    let mut frames = Vec::new();
    let dur = opts.frame_duration_ms.max(1);

    let step_x = opts
        .tile_width
        .checked_add(opts.spacing_x)
        .filter(|&s| s >= 1)
        .ok_or_else(|| png_err("Invalid horizontal tile step"))?;
    let step_y = opts
        .tile_height
        .checked_add(opts.spacing_y)
        .filter(|&s| s >= 1)
        .ok_or_else(|| png_err("Invalid vertical tile step"))?;

    let mut y = opts.offset_y;
    while y
        .checked_add(opts.tile_height)
        .is_some_and(|ey| ey <= sheet.height())
    {
        let mut x = opts.offset_x;
        while x
            .checked_add(opts.tile_width)
            .is_some_and(|ex| ex <= sheet.width())
        {
            let cell = sheet.crop(x, y, opts.tile_width, opts.tile_height)?;
            if !opts.skip_empty_tiles || !cell.is_empty() {
                check_frames(cels.len() + 1)?;
                check_cel_bytes(
                    (cels.len() as u64 + 1) * opts.tile_width as u64 * opts.tile_height as u64 * 4,
                )?;
                cels.push(Cel::with_image(cell));
                frames.push(Frame { duration_ms: dur });
            }
            let Some(nx) = x.checked_add(step_x) else {
                break;
            };
            x = nx;
        }
        let Some(ny) = y.checked_add(step_y) else {
            break;
        };
        y = ny;
    }

    if cels.is_empty() {
        cels.push(Cel::with_image(CanvasBuffer::new(
            opts.tile_width,
            opts.tile_height,
        )?));
        frames.push(Frame { duration_ms: dur });
    }

    let palette = Palette::quantize_from_canvas(&sheet, 32);
    let layer = Layer {
        id: 1,
        name: "Sheet Frames".into(),
        kind: LayerKind::Image,
        parent_id: None,
        visible: true,
        locked: false,
        continuous: false,
        collapsed: false,
        opacity: 255,
        blend_mode: BlendMode::Normal,
        cels,
        reference: None,
        uuid: None,
        lock_movement: false,
        background: false,
        reference_layer: false,
        user_data: UserData::default(),
    };

    Document::from_decoded_parts(
        name,
        opts.tile_width,
        opts.tile_height,
        (1, 1),
        ColorMode::Rgba,
        palette,
        vec![layer],
        frames,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        GridConfig::default(),
    )
}
