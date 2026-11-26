use crate::{
    blend::{blend_pixel, BlendMode},
    canvas::CanvasBuffer,
    color::Rgba,
    document::{Cel, ColorMode, Document, Frame, GridConfig, Layer, LayerKind},
    error::{check_cel_bytes, check_frames, validate_buffer_dimensions, validate_dimensions, SpriteError},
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
    let scale = opts.scale.clamp(1, 32);
    let seq = doc.playback_sequence(opts.tag_id)?;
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

    // Render all requested frames first and build a shared 255-color palette (+ index 0 reserved for transparency)
    let mut rendered_frames: Vec<(CanvasBuffer, u16)> = Vec::with_capacity(seq.len());
    for &f_idx in &seq {
        let base = doc.composite_frame(f_idx, false);
        let scaled = if scale > 1 {
            base.scale_integer(scale)?
        } else {
            base
        };
        let delay_cs = ((doc.frames()[f_idx].duration_ms as u32).div_ceil(10)).clamp(1, 65535) as u16;
        rendered_frames.push((scaled, delay_cs));
    }

    // Collect strided opaque samples across all frames (unconstrained by CanvasBuffer MAX_DIMENSION)
    let total_frame_pixels = rendered_frames
        .iter()
        .map(|(b, _)| (b.width() as usize) * (b.height() as usize))
        .sum::<usize>();
    let sample_stride = (total_frame_pixels / 65_536).max(1);
    let mut sample_colors = Vec::with_capacity(total_frame_pixels.min(65_536));
    let mut px_counter = 0usize;
    for (buf, _) in &rendered_frames {
        for chunk in buf.raw_rgba().chunks_exact(4) {
            if chunk[3] >= 128 {
                if px_counter.is_multiple_of(sample_stride) {
                    sample_colors.push(Rgba::new(chunk[0], chunk[1], chunk[2], 255));
                }
                px_counter += 1;
            }
        }
    }
    let pal = if sample_colors.is_empty() {
        Palette::from_colors("GIF", vec![Rgba::BLACK])
    } else {
        Palette::quantize_from_rgba_samples("GIF", &sample_colors, 255)
    };

    // Global GIF palette: index 0 = transparent placeholder, indices 1..=N = quantized colors
    let mut global_rgb = vec![0u8, 0u8, 0u8];
    for c in pal.colors().iter().take(255) {
        global_rgb.extend_from_slice(&[c.r, c.g, c.b]);
    }

    let mut out = Vec::new();
    {
        let mut encoder = Encoder::new(&mut out, out_w, out_h, &global_rgb)
            .map_err(|e| gif_err(format!("GIF init error: {e}")))?;
        if opts.repeat_infinite {
            encoder
                .set_repeat(Repeat::Infinite)
                .map_err(|e| gif_err(format!("GIF repeat error: {e}")))?;
        }

        for (buf, delay_cs) in &rendered_frames {
            let mut indexed = Vec::with_capacity((out_w as usize) * (out_h as usize));
            for chunk in buf.raw_rgba().chunks_exact(4) {
                if chunk[3] < 128 {
                    indexed.push(0u8);
                } else {
                    let idx = pal.nearest_color_index(
                        Rgba::new(chunk[0], chunk[1], chunk[2], 255),
                        None,
                    );
                    indexed.push((idx + 1).min(255) as u8);
                }
            }
            let mut frame = GifFrame::from_indexed_pixels(out_w, out_h, indexed, Some(0));
            frame.delay = *delay_cs;
            frame.dispose = DisposalMethod::Background;
            encoder
                .write_frame(&frame)
                .map_err(|e| gif_err(format!("GIF frame encode error: {e}")))?;
        }
    }
    Ok(out)
}

pub fn decode_gif(name: &str, bytes: &[u8]) -> Result<Document, SpriteError> {
    let mut opts = DecodeOptions::new();
    opts.set_color_output(ColorOutput::RGBA);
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
