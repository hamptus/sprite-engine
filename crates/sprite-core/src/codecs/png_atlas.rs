use crate::{
    canvas::CanvasBuffer,
    document::{Cel, ColorMode, Document, Frame, GridConfig, Layer, LayerKind},
    error::{check_cel_bytes, check_frames, validate_buffer_dimensions, validate_dimensions, SpriteError,
        MAX_BUFFER_DIM,
    },
    palette::Palette,
    userdata::UserData,
    blend::BlendMode,
};
use serde::{Deserialize, Serialize};

fn png_err(msg: impl Into<String>) -> SpriteError {
    SpriteError::CodecError {
        format: "png".into(),
        message: msg.into(),
    }
}

/// IDAT chunk size for streamed PNG exports.
const STREAM_CHUNK_BYTES: usize = 64 * 1024;

/// Encodes `canvas` as an RGBA PNG, scaled up by `scale` with nearest neighbor. Scaled rows are
/// produced one at a time, so no scaled copy of the image is held.
pub fn encode_png_canvas(canvas: &CanvasBuffer, scale: u32) -> Result<Vec<u8>, SpriteError> {
    let scale = scale.max(1);
    let out_w = canvas
        .width()
        .checked_mul(scale)
        .ok_or(SpriteError::InvalidDimensions { width: u32::MAX, height: canvas.height() })?;
    let out_h = canvas
        .height()
        .checked_mul(scale)
        .ok_or(SpriteError::InvalidDimensions { width: out_w, height: u32::MAX })?;
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, out_w, out_h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| png_err(format!("PNG header error: {e}")))?;
        // Rows stream through the compressor into IDAT chunks, so neither a filtered copy of the
        // image nor a second compressed buffer is held beside the output.
        let mut stream = writer
            .stream_writer_with_size(STREAM_CHUNK_BYTES)
            .map_err(|e| png_err(format!("PNG encode error: {e}")))?;
        if scale == 1 {
            std::io::Write::write_all(&mut stream, canvas.raw_rgba())
                .map_err(|e| png_err(format!("PNG encode error: {e}")))?;
        } else {
            let src_row = canvas.width() as usize * 4;
            let mut row = Vec::with_capacity(src_row * scale as usize);
            for src in canvas.raw_rgba().chunks_exact(src_row) {
                row.clear();
                for px in src.chunks_exact(4) {
                    for _ in 0..scale {
                        row.extend_from_slice(px);
                    }
                }
                for _ in 0..scale {
                    std::io::Write::write_all(&mut stream, &row)
                        .map_err(|e| png_err(format!("PNG encode error: {e}")))?;
                }
            }
        }
        stream
            .finish()
            .map_err(|e| png_err(format!("PNG encode error: {e}")))?;
    }
    Ok(out)
}

/// RGBA previews up to this many pixels get adaptive filtering and the default deflate level;
/// larger ones keep the fast settings, so a huge, noisy preview cannot cost seconds of CPU.
const COMPACT_RGBA_MAX_PIXELS: u64 = 512 * 512;

/// Encodes `canvas` as small as practical, for previews sent to a model on every call: an
/// indexed (palette) PNG at the best deflate level when it has at most 256 distinct RGBA colors
/// (cheap to compress, and typical for pixel art), otherwise RGBA. Decoded pixels are exactly the
/// canvas's pixels either way. Exports keep using `encode_png_canvas`, so their bytes do not change.
pub fn encode_png_compact(canvas: &CanvasBuffer) -> Result<Vec<u8>, SpriteError> {
    let (w, h) = (canvas.width(), canvas.height());
    let rgba = canvas.raw_rgba();
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_depth(png::BitDepth::Eight);
        let data = match palette_indices(rgba) {
            Some((colors, indices)) => {
                encoder.set_compression(png::Compression::Best);
                encoder.set_color(png::ColorType::Indexed);
                encoder.set_palette(colors.iter().flat_map(|c| [c[0], c[1], c[2]]).collect::<Vec<u8>>());
                // tRNS may stop after the last translucent entry; entries past it are opaque.
                let last_alpha = colors.iter().rposition(|c| c[3] != 255).map_or(0, |i| i + 1);
                if last_alpha > 0 {
                    encoder.set_trns(colors[..last_alpha].iter().map(|c| c[3]).collect::<Vec<u8>>());
                }
                // Palette images compress best unfiltered.
                encoder.set_filter(png::FilterType::NoFilter);
                encoder.set_adaptive_filter(png::AdaptiveFilterType::NonAdaptive);
                std::borrow::Cow::Owned(indices)
            }
            None => {
                encoder.set_color(png::ColorType::Rgba);
                if u64::from(w) * u64::from(h) <= COMPACT_RGBA_MAX_PIXELS {
                    encoder.set_compression(png::Compression::Default);
                    encoder.set_adaptive_filter(png::AdaptiveFilterType::Adaptive);
                } else {
                    encoder.set_compression(png::Compression::Fast);
                }
                std::borrow::Cow::Borrowed(rgba)
            }
        };
        let mut writer = encoder
            .write_header()
            .map_err(|e| png_err(format!("PNG header error: {e}")))?;
        writer
            .write_image_data(&data)
            .map_err(|e| png_err(format!("PNG encode error: {e}")))?;
    }
    Ok(out)
}

/// The distinct colors of `rgba` (in first-seen order) and each pixel's index into them, or `None`
/// when there are more than 256 colors.
fn palette_indices(rgba: &[u8]) -> Option<(Vec<[u8; 4]>, Vec<u8>)> {
    let mut lookup: std::collections::HashMap<u32, u8> = std::collections::HashMap::new();
    let mut colors: Vec<[u8; 4]> = Vec::new();
    let mut indices = Vec::with_capacity(rgba.len() / 4);
    let mut last: Option<(u32, u8)> = None;
    for px in rgba.chunks_exact(4) {
        let key = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
        let index = match last {
            Some((k, i)) if k == key => i,
            _ => {
                let i = match lookup.get(&key) {
                    Some(&i) => i,
                    None => {
                        if colors.len() == 256 {
                            return None;
                        }
                        let i = colors.len() as u8;
                        colors.push([px[0], px[1], px[2], px[3]]);
                        lookup.insert(key, i);
                        i
                    }
                };
                last = Some((key, i));
                i
            }
        };
        indices.push(index);
    }
    if colors.is_empty() {
        colors.push([0, 0, 0, 0]);
    }
    Some((colors, indices))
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

// --- Sprite sheets ---

pub use super::sheet::{
    export_spritesheet, AtlasJsonFormat, AtlasLayout, SpritesheetArtifact, SpritesheetExportOptions,
};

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
    /// Most tiles read per row; `None` reads every tile that fits.
    #[serde(default)]
    pub columns: Option<u32>,
    /// Most rows read; `None` reads every row that fits.
    #[serde(default)]
    pub rows: Option<u32>,
    /// Most frames created, counted in reading order; `None` has no limit beyond `MAX_FRAMES`.
    #[serde(default)]
    pub max_frames: Option<usize>,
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

    let max_frames = opts.max_frames.unwrap_or(usize::MAX);
    let mut y = opts.offset_y;
    let mut row = 0u32;
    'rows: while y
        .checked_add(opts.tile_height)
        .is_some_and(|ey| ey <= sheet.height())
        && opts.rows.is_none_or(|r| row < r)
    {
        let mut x = opts.offset_x;
        let mut col = 0u32;
        while x
            .checked_add(opts.tile_width)
            .is_some_and(|ex| ex <= sheet.width())
            && opts.columns.is_none_or(|c| col < c)
        {
            if cels.len() >= max_frames {
                break 'rows;
            }
            col += 1;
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
        row += 1;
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
