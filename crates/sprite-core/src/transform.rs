use crate::{
    blend::{blend_pixel, BlendMode},
    canvas::CanvasBuffer,
    color::Rgba,
    document::{Document, LayerId},
    error::{SpriteError, MAX_BUFFER_DIM},
    selection::SelectionMask,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RotationAlgorithm {
    #[default]
    RotSprite,
    NearestNeighbor,
}

#[inline]
fn similar(a: Rgba, b: Rgba) -> bool {
    if a == b {
        return true;
    }
    if a.a == 0 && b.a == 0 {
        return true;
    }
    a.distance_sq(b) <= 64
}

/// Performs one modified EPX / Scale2x pass with perceptual similarity for RotSprite.
fn scale2x_pass(src: &CanvasBuffer) -> CanvasBuffer {
    let w = src.width();
    let h = src.height();
    let mut dst = CanvasBuffer::new((w * 2).min(MAX_BUFFER_DIM), (h * 2).min(MAX_BUFFER_DIM))
        .unwrap_or_else(|_| src.clone());
    if dst.width() != w * 2 || dst.height() != h * 2 {
        return src.clone();
    }

    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let p = src.get_pixel(x, y);
            let a = if y > 0 { src.get_pixel(x, y - 1) } else { p };
            let b = if x + 1 < w as i32 { src.get_pixel(x + 1, y) } else { p };
            let c = if x > 0 { src.get_pixel(x - 1, y) } else { p };
            let d = if y + 1 < h as i32 { src.get_pixel(x, y + 1) } else { p };

            let p1 = if similar(c, a) && !similar(c, d) && !similar(a, b) {
                a
            } else {
                p
            };
            let p2 = if similar(a, b) && !similar(a, c) && !similar(b, d) {
                b
            } else {
                p
            };
            let p3 = if similar(d, c) && !similar(d, b) && !similar(c, a) {
                c
            } else {
                p
            };
            let p4 = if similar(b, d) && !similar(b, a) && !similar(d, c) {
                d
            } else {
                p
            };

            dst.set_pixel(x * 2, y * 2, p1);
            dst.set_pixel(x * 2 + 1, y * 2, p2);
            dst.set_pixel(x * 2, y * 2 + 1, p3);
            dst.set_pixel(x * 2 + 1, y * 2 + 1, p4);
        }
    }
    dst
}

/// Xenowhirl's **RotSprite** pixel-art rotation algorithm:
/// 3-pass Scale2x/EPX (8x upscale) followed by inverse rotated sampling,
/// preserving exact palette colors and connected 1px outlines!
pub fn rotsprite_rotate(src: &CanvasBuffer, angle_deg: f32) -> CanvasBuffer {
    let normalized = angle_deg.rem_euclid(360.0);
    if normalized.abs() < 0.01 || (normalized - 360.0).abs() < 0.01 {
        return src.clone();
    }

    // Choose 8x upscale when dimensions fit comfortably, otherwise 4x/2x
    let max_dim = src.width().max(src.height());
    let passes = if max_dim <= 256 {
        3
    } else if max_dim <= 512 {
        2
    } else if max_dim <= 1024 {
        1
    } else {
        0
    };

    let mut upscaled = src.clone();
    for _ in 0..passes {
        upscaled = scale2x_pass(&upscaled);
    }
    let scale = (1u32 << passes) as f32;

    let rad = -normalized.to_radians();
    let cos_a = rad.cos();
    let sin_a = rad.sin();

    let w = src.width() as i32;
    let h = src.height() as i32;
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let up_cx = upscaled.width() as f32 * 0.5;
    let up_cy = upscaled.height() as f32 * 0.5;

    let mut out = CanvasBuffer::new(src.width(), src.height()).expect("same valid dims");
    for dy in 0..h {
        for dx in 0..w {
            let rx = (dx as f32 + 0.5) - cx;
            let ry = (dy as f32 + 0.5) - cy;
            let sx = (rx * cos_a - ry * sin_a) * scale + up_cx;
            let sy = (rx * sin_a + ry * cos_a) * scale + up_cy;
            let ix = sx.floor() as i32;
            let iy = sy.floor() as i32;
            if upscaled.in_bounds(ix, iy) {
                out.set_pixel(dx, dy, upscaled.get_pixel(ix, iy));
            }
        }
    }
    out
}

pub fn nearest_rotate(src: &CanvasBuffer, angle_deg: f32) -> CanvasBuffer {
    let rad = -angle_deg.to_radians();
    let cos_a = rad.cos();
    let sin_a = rad.sin();
    let w = src.width() as i32;
    let h = src.height() as i32;
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;

    let mut out = CanvasBuffer::new(src.width(), src.height()).expect("same valid dims");
    for dy in 0..h {
        for dx in 0..w {
            let rx = (dx as f32 + 0.5) - cx;
            let ry = (dy as f32 + 0.5) - cy;
            let sx = (rx * cos_a - ry * sin_a + cx).floor() as i32;
            let sy = (rx * sin_a + ry * cos_a + cy).floor() as i32;
            if src.in_bounds(sx, sy) {
                out.set_pixel(dx, dy, src.get_pixel(sx, sy));
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FloatingSelection {
    pub x: i32,
    pub y: i32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub angle_deg: f32,
    pub algorithm: RotationAlgorithm,
    pub source: CanvasBuffer,
}

impl FloatingSelection {
    pub fn from_buffer(x: i32, y: i32, source: CanvasBuffer) -> Self {
        Self {
            x,
            y,
            scale_x: 1.0,
            scale_y: 1.0,
            angle_deg: 0.0,
            algorithm: RotationAlgorithm::RotSprite,
            source,
        }
    }

    pub fn copy_from_document(
        doc: &Document,
        layer_id: LayerId,
        frame: usize,
        mask: &SelectionMask,
    ) -> Result<Self, SpriteError> {
        let Some((bx, by, bw, bh)) = mask.bounds() else {
            return Err(SpriteError::InvalidArgument {
                message: "Selection is empty".into(),
            });
        };
        let mut buf = CanvasBuffer::new(bw, bh)?;
        if let Some(cel_buf) = doc.cel_image_buffer(layer_id, frame)? {
            for ly in 0..bh as i32 {
                for lx in 0..bw as i32 {
                    let gx = bx as i32 + lx;
                    let gy = by as i32 + ly;
                    if mask.contains(gx, gy) {
                        buf.set_pixel(lx, ly, cel_buf.get_pixel(gx, gy));
                    }
                }
            }
        }
        Ok(Self::from_buffer(bx as i32, by as i32, buf))
    }

    pub fn copy_merged_from_document(
        doc: &Document,
        frame: usize,
        mask: &SelectionMask,
    ) -> Result<Self, SpriteError> {
        let Some((bx, by, bw, bh)) = mask.bounds() else {
            return Err(SpriteError::InvalidArgument {
                message: "Selection is empty".into(),
            });
        };
        let comp = doc.composite_frame(frame, false);
        let mut buf = CanvasBuffer::new(bw, bh)?;
        for ly in 0..bh as i32 {
            for lx in 0..bw as i32 {
                let gx = bx as i32 + lx;
                let gy = by as i32 + ly;
                if mask.contains(gx, gy) {
                    buf.set_pixel(lx, ly, comp.get_pixel(gx, gy));
                }
            }
        }
        Ok(Self::from_buffer(bx as i32, by as i32, buf))
    }

    pub fn cut_from_document(
        doc: &mut Document,
        layer_id: LayerId,
        frame: usize,
        mask: &SelectionMask,
    ) -> Result<Self, SpriteError> {
        let copied = Self::copy_from_document(doc, layer_id, frame, mask)?;
        let cel_buf = doc.ensure_editable_cel_buffer(layer_id, frame)?;
        for y in 0..cel_buf.height() as i32 {
            for x in 0..cel_buf.width() as i32 {
                if mask.contains(x, y) {
                    cel_buf.set_pixel(x, y, Rgba::TRANSPARENT);
                }
            }
        }
        Ok(copied)
    }

    pub fn translate(&mut self, dx: i32, dy: i32) {
        self.x = self.x.saturating_add(dx);
        self.y = self.y.saturating_add(dy);
    }

    pub fn scale(&mut self, sx: f32, sy: f32) {
        if sx.is_finite() {
            self.scale_x = sx.clamp(0.05, 32.0);
        }
        if sy.is_finite() {
            self.scale_y = sy.clamp(0.05, 32.0);
        }
    }

    pub fn rotate(&mut self, angle_deg: f32, algorithm: RotationAlgorithm) {
        if angle_deg.is_finite() {
            self.angle_deg = angle_deg;
        }
        self.algorithm = algorithm;
    }

    pub fn flip_horizontal(&mut self) {
        self.source.flip_horizontal();
    }

    pub fn flip_vertical(&mut self) {
        self.source.flip_vertical();
    }

    pub fn rendered_buffer(&self) -> CanvasBuffer {
        let sw = ((self.source.width() as f32 * self.scale_x).round() as u32).clamp(1, MAX_BUFFER_DIM);
        let sh = ((self.source.height() as f32 * self.scale_y).round() as u32).clamp(1, MAX_BUFFER_DIM);
        let scaled = self
            .source
            .scale_nearest(sw, sh)
            .unwrap_or_else(|_| self.source.clone());

        if self.angle_deg.abs() < 0.01 {
            return scaled;
        }
        // Pad canvas slightly so rotated corners aren't clipped
        let diag = (((sw * sw + sh * sh) as f32).sqrt().ceil() as u32)
            .max(sw.max(sh))
            .min(MAX_BUFFER_DIM);
        let pad_x = ((diag - sw) / 2) as i32;
        let pad_y = ((diag - sh) / 2) as i32;
        let padded = scaled
            .resize_canvas(diag, diag, pad_x, pad_y)
            .unwrap_or(scaled);

        match self.algorithm {
            RotationAlgorithm::RotSprite => rotsprite_rotate(&padded, self.angle_deg),
            RotationAlgorithm::NearestNeighbor => nearest_rotate(&padded, self.angle_deg),
        }
    }

    pub fn commit_onto_document(
        &self,
        doc: &mut Document,
        layer_id: LayerId,
        frame: usize,
    ) -> Result<(), SpriteError> {
        let rendered = self.rendered_buffer();
        let pad_offset_x = ((rendered.width() as i32) - (self.source.width() as f32 * self.scale_x).round() as i32) / 2;
        let pad_offset_y = ((rendered.height() as i32) - (self.source.height() as f32 * self.scale_y).round() as i32) / 2;
        let base_x = self.x - pad_offset_x;
        let base_y = self.y - pad_offset_y;

        {
            let dst = doc.ensure_editable_cel_buffer(layer_id, frame)?;
            for ly in 0..rendered.height() as i32 {
                for lx in 0..rendered.width() as i32 {
                    let spx = rendered.get_pixel(lx, ly);
                    if spx.a == 0 {
                        continue;
                    }
                    let gx = base_x.saturating_add(lx);
                    let gy = base_y.saturating_add(ly);
                    if dst.in_bounds(gx, gy) {
                        let cur = dst.get_pixel(gx, gy);
                        dst.set_pixel(gx, gy, blend_pixel(cur, spx, BlendMode::Normal, 255));
                    }
                }
            }
        }
        doc.coerce_cel(layer_id, frame);
        Ok(())
    }
}
