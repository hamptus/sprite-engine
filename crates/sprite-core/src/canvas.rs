use crate::{
    color::Rgba,
    error::{validate_buffer_dimensions, SpriteError},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasBuffer {
    width: u32,
    height: u32,
    #[serde(with = "pixel_bytes")]
    pixels: Vec<u8>,
}

/// Serializes pixel bytes as one base64 string. A JSON array of numbers takes about 3.6 bytes per
/// pixel byte, so a sprite at the 32 MB pixel cap would save to a project the 64 MiB load limit
/// refuses; base64 takes 4 bytes per 3. Arrays of numbers from older projects still load.
mod pixel_bytes {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use serde::{de, Deserializer, Serializer};
    use std::fmt;

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        deserializer.deserialize_any(PixelBytesVisitor)
    }

    struct PixelBytesVisitor;

    impl<'de> de::Visitor<'de> for PixelBytesVisitor {
        type Value = Vec<u8>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a base64 string or an array of bytes")
        }

        fn visit_str<E: de::Error>(self, text: &str) -> Result<Vec<u8>, E> {
            STANDARD.decode(text).map_err(|e| E::custom(format!("invalid base64 pixel data: {e}")))
        }

        fn visit_bytes<E: de::Error>(self, bytes: &[u8]) -> Result<Vec<u8>, E> {
            Ok(bytes.to_vec())
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<u8>, A::Error> {
            let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
            while let Some(byte) = seq.next_element::<u8>()? {
                out.push(byte);
            }
            Ok(out)
        }
    }
}

impl CanvasBuffer {
    pub fn new(width: u32, height: u32) -> Result<Self, SpriteError> {
        validate_buffer_dimensions(width, height)?;
        let byte_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or(SpriteError::InvalidDimensions { width, height })?;
        Ok(Self {
            width,
            height,
            pixels: vec![0u8; byte_len],
        })
    }

    pub fn from_rgba_vec(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, SpriteError> {
        validate_buffer_dimensions(width, height)?;
        let expected = (width as usize) * (height as usize) * 4;
        if pixels.len() != expected {
            return Err(SpriteError::InvalidArgument {
                message: format!("Expected {expected} RGBA bytes for {width}x{height}, got {}", pixels.len()),
            });
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    #[inline]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[inline]
    pub fn height(&self) -> u32 {
        self.height
    }

    #[inline]
    pub fn raw_rgba(&self) -> &[u8] {
        &self.pixels
    }

    #[inline]
    pub fn raw_rgba_mut(&mut self) -> &mut [u8] {
        &mut self.pixels
    }

    #[inline]
    pub fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height
    }

    #[inline]
    fn offset(&self, x: u32, y: u32) -> usize {
        ((y as usize) * (self.width as usize) + (x as usize)) * 4
    }

    #[inline]
    pub fn get_pixel(&self, x: i32, y: i32) -> Rgba {
        if !self.in_bounds(x, y) {
            return Rgba::TRANSPARENT;
        }
        let off = self.offset(x as u32, y as u32);
        Rgba::new(
            self.pixels[off],
            self.pixels[off + 1],
            self.pixels[off + 2],
            self.pixels[off + 3],
        )
    }

    #[inline]
    pub fn set_pixel(&mut self, x: i32, y: i32, color: Rgba) {
        if !self.in_bounds(x, y) {
            return;
        }
        let off = self.offset(x as u32, y as u32);
        self.pixels[off] = color.r;
        self.pixels[off + 1] = color.g;
        self.pixels[off + 2] = color.b;
        self.pixels[off + 3] = color.a;
    }

    #[inline]
    pub fn resolve_coords(&self, x: i32, y: i32, wrap_x: bool, wrap_y: bool) -> Option<(i32, i32)> {
        let rx = if wrap_x {
            x.rem_euclid(self.width as i32)
        } else if x >= 0 && (x as u32) < self.width {
            x
        } else {
            return None;
        };
        let ry = if wrap_y {
            y.rem_euclid(self.height as i32)
        } else if y >= 0 && (y as u32) < self.height {
            y
        } else {
            return None;
        };
        Some((rx, ry))
    }

    #[inline]
    pub fn get_pixel_wrapped(&self, x: i32, y: i32, wrap_x: bool, wrap_y: bool) -> Rgba {
        let Some((rx, ry)) = self.resolve_coords(x, y, wrap_x, wrap_y) else {
            return Rgba::TRANSPARENT;
        };
        self.get_pixel(rx, ry)
    }

    #[inline]
    pub fn set_pixel_wrapped(&mut self, x: i32, y: i32, wrap_x: bool, wrap_y: bool, color: Rgba) {
        if let Some((rx, ry)) = self.resolve_coords(x, y, wrap_x, wrap_y) {
            self.set_pixel(rx, ry, color);
        }
    }

    pub fn clear(&mut self) {
        self.pixels.fill(0);
    }

    pub fn fill(&mut self, color: Rgba) {
        for chunk in self.pixels.chunks_exact_mut(4) {
            chunk[0] = color.r;
            chunk[1] = color.g;
            chunk[2] = color.b;
            chunk[3] = color.a;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pixels.chunks_exact(4).all(|px| px[3] == 0)
    }

    pub fn flip_horizontal(&mut self) {
        let w = self.width as usize;
        let h = self.height as usize;
        for y in 0..h {
            for x in 0..(w / 2) {
                let left = (y * w + x) * 4;
                let right = (y * w + (w - 1 - x)) * 4;
                for c in 0..4 {
                    self.pixels.swap(left + c, right + c);
                }
            }
        }
    }

    pub fn flip_vertical(&mut self) {
        let row_bytes = (self.width as usize) * 4;
        let h = self.height as usize;
        for y in 0..(h / 2) {
            let top = y * row_bytes;
            let bottom = (h - 1 - y) * row_bytes;
            for b in 0..row_bytes {
                self.pixels.swap(top + b, bottom + b);
            }
        }
    }

    pub fn rotate_90_cw(&mut self) {
        let old_w = self.width;
        let old_h = self.height;
        let mut next = vec![0u8; self.pixels.len()];
        for y in 0..old_h {
            for x in 0..old_w {
                let nx = old_h - 1 - y;
                let ny = x;
                let src = ((y as usize) * (old_w as usize) + (x as usize)) * 4;
                let dst = ((ny as usize) * (old_h as usize) + (nx as usize)) * 4;
                next[dst..dst + 4].copy_from_slice(&self.pixels[src..src + 4]);
            }
        }
        self.width = old_h;
        self.height = old_w;
        self.pixels = next;
    }

    pub fn rotate_90_ccw(&mut self) {
        let old_w = self.width;
        let old_h = self.height;
        let mut next = vec![0u8; self.pixels.len()];
        for y in 0..old_h {
            for x in 0..old_w {
                let nx = y;
                let ny = old_w - 1 - x;
                let src = ((y as usize) * (old_w as usize) + (x as usize)) * 4;
                let dst = ((ny as usize) * (old_h as usize) + (nx as usize)) * 4;
                next[dst..dst + 4].copy_from_slice(&self.pixels[src..src + 4]);
            }
        }
        self.width = old_h;
        self.height = old_w;
        self.pixels = next;
    }

    pub fn rotate_180(&mut self) {
        self.flip_horizontal();
        self.flip_vertical();
    }

    pub fn resize_canvas(
        &self,
        new_width: u32,
        new_height: u32,
        offset_x: i32,
        offset_y: i32,
    ) -> Result<Self, SpriteError> {
        let mut out = Self::new(new_width, new_height)?;
        for y in 0..self.height as i32 {
            for x in 0..self.width as i32 {
                let px = self.get_pixel(x, y);
                if px.a > 0 {
                    out.set_pixel(x + offset_x, y + offset_y, px);
                }
            }
        }
        Ok(out)
    }

    pub fn scale_nearest(&self, new_width: u32, new_height: u32) -> Result<Self, SpriteError> {
        let mut out = Self::new(new_width, new_height)?;
        for ny in 0..new_height {
            let sy = ((ny as u64 * self.height as u64) / new_height as u64) as i32;
            for nx in 0..new_width {
                let sx = ((nx as u64 * self.width as u64) / new_width as u64) as i32;
                out.set_pixel(nx as i32, ny as i32, self.get_pixel(sx, sy));
            }
        }
        Ok(out)
    }

    /// Scales like `scale_nearest`, but each output pixel takes the most common color of the
    /// block of source pixels it covers, so shrinking keeps flat areas and outlines instead of
    /// whichever pixel sampling happens to hit. A block that is more than half transparent becomes
    /// transparent; ties go to the darkest color, which keeps outlines. Axes that grow (or blocks
    /// of one pixel) behave like nearest neighbor.
    pub fn scale_dominant(&self, new_width: u32, new_height: u32) -> Result<Self, SpriteError> {
        let mut out = Self::new(new_width, new_height)?;
        let span = |n: u32, new: u32, old: u32| -> (u32, u32) {
            let a = ((n as u64 * old as u64) / new as u64) as u32;
            let b = ((((n as u64 + 1) * old as u64) / new as u64) as u32).max(a + 1).min(old.max(1));
            (a.min(old.saturating_sub(1)), b)
        };
        // A map, so a large block of many colors stays linear in its pixel count.
        let mut counts: std::collections::HashMap<[u8; 4], u32> = std::collections::HashMap::new();
        for ny in 0..new_height {
            let (y0, y1) = span(ny, new_height, self.height);
            for nx in 0..new_width {
                let (x0, x1) = span(nx, new_width, self.width);
                counts.clear();
                let mut clear = 0u32;
                let mut opaque = 0u64;
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let px = self.get_pixel(sx as i32, sy as i32);
                        if px.a < 128 {
                            clear += 1;
                            continue;
                        }
                        opaque += 1;
                        *counts.entry([px.r, px.g, px.b, px.a]).or_insert(0) += 1;
                    }
                }
                // A block stays when at least half of it is drawn, so thin shapes survive.
                if opaque == 0 || clear as u64 > opaque {
                    continue;
                }
                // The most common color wins; on a tie the darkest does, which keeps outlines.
                // The color itself breaks a tie in darkness, so the result does not depend on map order.
                let best = counts.values().copied().max().unwrap_or(0);
                let pick = counts
                    .iter()
                    .filter(|(_, n)| **n == best)
                    .map(|(c, _)| *c)
                    .min_by_key(|c| (299 * c[0] as u32 + 587 * c[1] as u32 + 114 * c[2] as u32, *c));
                if let Some([r, g, b, a]) = pick {
                    out.set_pixel(nx as i32, ny as i32, Rgba { r, g, b, a });
                }
            }
        }
        Ok(out)
    }

    pub fn scale_integer(&self, factor: u32) -> Result<Self, SpriteError> {
        let factor = factor.max(1);
        self.scale_nearest(self.width * factor, self.height * factor)
    }

    /// Returns `Some((x, y, width, height))` bounding box of non-transparent pixels, or `None` if empty.
    pub fn trim_bounds(&self) -> Option<(u32, u32, u32, u32)> {
        let mut min_x = self.width;
        let mut min_y = self.height;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        let mut found = false;

        for y in 0..self.height {
            for x in 0..self.width {
                if self.get_pixel(x as i32, y as i32).a > 0 {
                    found = true;
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        if found {
            Some((min_x, min_y, max_x - min_x + 1, max_y - min_y + 1))
        } else {
            None
        }
    }

    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Result<Self, SpriteError> {
        let mut out = Self::new(w, h)?;
        for dy in 0..h {
            for dx in 0..w {
                out.set_pixel(
                    dx as i32,
                    dy as i32,
                    self.get_pixel((x + dx) as i32, (y + dy) as i32),
                );
            }
        }
        Ok(out)
    }
}
