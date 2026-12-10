use crate::{
    blend::{blend_pixel, BlendMode},
    canvas::CanvasBuffer,
    color::Rgba,
    document::{Cel, ColorMode, Document, Frame, GridConfig, Layer, LayerKind},
    error::{check_cel_bytes, check_frames, validate_buffer_dimensions, LIMIT_EXPORT_BYTES, validate_dimensions, SpriteError,
        MAX_CANVAS_DIM,
    },
    palette::Palette,
    userdata::UserData,
};
use gif::{ColorOutput, DecodeOptions, DisposalMethod, Encoder, Frame as GifFrame, Repeat};
use serde::{Deserialize, Serialize};

fn gif_err(msg: impl Into<String>) -> SpriteError {
    SpriteError::CodecError {
        format: "gif".into(),
        message: msg.into(),
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct GifExportOptions {
    pub scale: u32,
    pub repeat_infinite: bool,
    pub tag_id: Option<u32>,
}

pub fn encode_gif(doc: &Document, opts: &GifExportOptions) -> Result<Vec<u8>, SpriteError> {
    let seq = doc.playback_sequence(opts.tag_id)?;
    encode_gif_frames(doc, &seq, opts.scale, opts.repeat_infinite, u64::MAX)
}

/// Output buffer that refuses to grow past `cap` bytes.
struct CappedVec {
    buf: Vec<u8>,
    cap: u64,
    exceeded: bool,
}

impl std::io::Write for CappedVec {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.buf.len() as u64 + data.len() as u64 > self.cap {
            self.exceeded = true;
            return Err(std::io::Error::other("GIF output over the byte limit"));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Encodes `frames` (sprite frame indexes, played in this order) as an animated GIF. Frames are
/// composited one at a time. Encoding stops with `LimitExceeded` (`LIMIT_EXPORT_BYTES`) as soon as
/// the output would pass `max_bytes`.
pub fn encode_gif_frames(
    doc: &Document,
    frames: &[usize],
    scale: u32,
    repeat_infinite: bool,
    max_bytes: u64,
) -> Result<Vec<u8>, SpriteError> {
    if frames.is_empty() {
        return Err(SpriteError::InvalidArgument {
            message: "A GIF needs at least one frame".into(),
        });
    }
    if let Some(&bad) = frames.iter().find(|&&f| f >= doc.frame_count()) {
        return Err(SpriteError::FrameOutOfRange { frame: bad, total: doc.frame_count() });
    }
    let scale = scale.clamp(1, 32);
    let seq = frames;
    let scaled_w = doc
        .width()
        .checked_mul(scale)
        .ok_or(SpriteError::InvalidDimensions {
            width: u32::MAX,
            height: doc.height(),
        })?;
    let scaled_h = doc
        .height()
        .checked_mul(scale)
        .ok_or(SpriteError::InvalidDimensions {
            width: scaled_w,
            height: u32::MAX,
        })?;
    validate_buffer_dimensions(scaled_w, scaled_h)?;
    let out_w = scaled_w as u16;
    let out_h = scaled_h as u16;

    // Frames are rendered one at a time, twice: once to sample colors for the shared palette and
    // once to encode, so memory holds a single unscaled frame instead of every scaled frame.
    // Scaled pixel (x, y) is unscaled pixel (x / scale, y / scale), so neither pass allocates a
    // scaled buffer, and the samples and output match encoding the scaled frames directly.
    let (w, h, s) = (doc.width() as usize, doc.height() as usize, scale as usize);
    let total_frame_pixels = seq.len() * (out_w as usize) * (out_h as usize);
    let sample_stride = (total_frame_pixels / 65_536).max(1);
    let mut sample_colors = Vec::with_capacity(total_frame_pixels.min(65_536));
    let mut px_counter = 0usize;
    for &f_idx in seq {
        let base = doc.composite_frame(f_idx, false);
        let rgba = base.raw_rgba();
        for sy in 0..h * s {
            let row = (sy / s) * w;
            for sx in 0..w * s {
                let off = (row + sx / s) * 4;
                if rgba[off + 3] >= 128 {
                    if px_counter.is_multiple_of(sample_stride) {
                        sample_colors.push(Rgba::new(rgba[off], rgba[off + 1], rgba[off + 2], 255));
                    }
                    px_counter += 1;
                }
            }
        }
    }
    let pal = if sample_colors.is_empty() {
        Palette::from_colors("GIF", vec![Rgba::BLACK])
    } else {
        Palette::quantize_from_rgba_samples("GIF", &sample_colors, 255)
    };
    drop(sample_colors);

    // Global GIF palette: index 0 = transparent placeholder, indices 1..=N = quantized colors
    let mut global_rgb = vec![0u8, 0u8, 0u8];
    for c in pal.colors().iter().take(255) {
        global_rgb.extend_from_slice(&[c.r, c.g, c.b]);
    }

    let mut out = CappedVec {
        buf: Vec::new(),
        cap: max_bytes,
        exceeded: false,
    };
    let result = (|| -> Result<(), SpriteError> {
        let mut encoder = Encoder::new(&mut out, out_w, out_h, &global_rgb)
            .map_err(|e| gif_err(format!("GIF init error: {e}")))?;
        if repeat_infinite {
            encoder
                .set_repeat(Repeat::Infinite)
                .map_err(|e| gif_err(format!("GIF repeat error: {e}")))?;
        }

        // Sprites repeat few colors, so each one is matched to the palette once for the whole file.
        let mut matched: std::collections::HashMap<[u8; 3], u8> = std::collections::HashMap::new();
        for &f_idx in seq {
            let base = doc.composite_frame(f_idx, false);
            let base_indexed: Vec<u8> = base
                .raw_rgba()
                .chunks_exact(4)
                .map(|chunk| {
                    if chunk[3] < 128 {
                        0u8
                    } else {
                        *matched.entry([chunk[0], chunk[1], chunk[2]]).or_insert_with(|| {
                            let idx = pal.nearest_color_index(Rgba::new(chunk[0], chunk[1], chunk[2], 255), None);
                            (idx + 1).min(255) as u8
                        })
                    }
                })
                .collect();
            drop(base);
            let mut indexed = Vec::with_capacity((out_w as usize) * (out_h as usize));
            for sy in 0..h * s {
                let row = &base_indexed[(sy / s) * w..(sy / s + 1) * w];
                for sx in 0..w * s {
                    indexed.push(row[sx / s]);
                }
            }
            let mut frame = GifFrame::from_indexed_pixels(out_w, out_h, indexed, Some(0));
            frame.delay = ((doc.frames()[f_idx].duration_ms as u32).div_ceil(10)).clamp(1, 65535) as u16;
            frame.dispose = DisposalMethod::Background;
            encoder
                .write_frame(&frame)
                .map_err(|e| gif_err(format!("GIF frame encode error: {e}")))?;
        }
        encoder
            .into_inner()
            .map_err(|e| gif_err(format!("GIF finish error: {e}")))?;
        Ok(())
    })();
    if out.exceeded {
        return Err(SpriteError::limit(LIMIT_EXPORT_BYTES, max_bytes, out.buf.len() as u64 + 1));
    }
    result?;
    Ok(out.buf)
}

pub fn decode_gif(name: &str, bytes: &[u8]) -> Result<Document, SpriteError> {
    let mut opts = DecodeOptions::new();
    opts.set_color_output(ColorOutput::RGBA);
    // The gif crate sizes each frame buffer from the frame descriptor, which the file controls.
    // A frame of a valid sprite is at most MAX_CANVAS_DIM squared RGBA pixels.
    let frame_limit = MAX_CANVAS_DIM as u64 * MAX_CANVAS_DIM as u64 * 4;
    opts.set_memory_limit(gif::MemoryLimit::Bytes(
        std::num::NonZeroU64::new(frame_limit).expect("non-zero frame limit"),
    ));
    let mut decoder = opts
        .read_info(bytes)
        .map_err(|e| gif_err(format!("Invalid GIF header: {e}")))?;

    let width = decoder.width() as u32;
    let height = decoder.height() as u32;
    validate_dimensions(width, height)?;

    let mut accumulator = CanvasBuffer::new(width, height)?;
    let mut cels = Vec::new();
    let mut frames = Vec::new();

    while let Some(frame) = decoder
        .read_next_frame()
        .map_err(|e| gif_err(format!("Corrupt GIF frame data: {e}")))?
    {
        // Each GIF frame becomes one full-canvas cel, so check both caps before decoding it.
        check_frames(cels.len() + 1)?;
        check_cel_bytes((cels.len() as u64 + 1) * width as u64 * height as u64 * 4)?;
        let prev_backup = accumulator.clone();
        let fx = frame.left as i32;
        let fy = frame.top as i32;
        let fw = frame.width as i32;
        let fh = frame.height as i32;
        let buf = &frame.buffer;

        for ly in 0..fh {
            for lx in 0..fw {
                let off = ((ly as usize) * (fw as usize) + (lx as usize)) * 4;
                if off + 4 > buf.len() {
                    break;
                }
                let src = Rgba::new(buf[off], buf[off + 1], buf[off + 2], buf[off + 3]);
                if src.a > 0 && accumulator.in_bounds(fx + lx, fy + ly) {
                    let cur = accumulator.get_pixel(fx + lx, fy + ly);
                    accumulator.set_pixel(
                        fx + lx,
                        fy + ly,
                        blend_pixel(cur, src, BlendMode::Normal, 255),
                    );
                }
            }
        }

        cels.push(Cel::with_image(accumulator.clone()));
        let duration_ms = ((frame.delay as u32) * 10).clamp(10, 65535) as u16;
        frames.push(Frame { duration_ms });

        match frame.dispose {
            DisposalMethod::Background => {
                for ly in 0..fh {
                    for lx in 0..fw {
                        accumulator.set_pixel(fx + lx, fy + ly, Rgba::TRANSPARENT);
                    }
                }
            }
            DisposalMethod::Previous => {
                accumulator = prev_backup;
            }
            DisposalMethod::Any | DisposalMethod::Keep => {}
        }
    }

    if cels.is_empty() {
        return Err(gif_err("GIF contains zero frames"));
    }

    let palette = Palette::quantize_from_canvas(
        match &cels[0].data {
            crate::document::CelData::Image(b) => b,
            _ => &accumulator,
        },
        32,
    );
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
        cels,
        reference: None,
        uuid: None,
        lock_movement: false,
        background: false,
        reference_layer: false,
        user_data: UserData::default(),
    };

    Document::from_decoded_parts(
        name.trim_end_matches(".gif"),
        width,
        height,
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
