use crate::{canvas::CanvasBuffer, error::MAX_BUFFER_DIM};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SelectionMode {
    #[default]
    Replace,
    Add,
    Subtract,
    Intersect,
}

/// A per-pixel selection. Serialized compactly as `{ "width", "height", "bits" }`, where `bits`
/// is a hex string packing four pixels per character (row major, first pixel in the high bit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionMask {
    width: u32,
    height: u32,
    mask: Vec<bool>,
}

impl SelectionMask {
    pub fn new(width: u32, height: u32) -> Self {
        let len = (width as usize) * (height as usize);
        Self {
            width,
            height,
            mask: vec![false; len],
        }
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
    pub fn raw(&self) -> &[bool] {
        &self.mask
    }

    #[inline]
    pub fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height
    }

    #[inline]
    pub fn contains(&self, x: i32, y: i32) -> bool {
        if !self.in_bounds(x, y) {
            return false;
        }
        self.mask[(y as usize) * (self.width as usize) + (x as usize)]
    }

    #[inline]
    pub fn set(&mut self, x: i32, y: i32, selected: bool) {
        if self.in_bounds(x, y) {
            self.mask[(y as usize) * (self.width as usize) + (x as usize)] = selected;
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.mask.iter().any(|&b| b)
    }

    pub fn selected_count(&self) -> usize {
        self.mask.iter().filter(|&&b| b).count()
    }

    pub fn select_all(&mut self) {
        self.mask.fill(true);
    }

    pub fn deselect(&mut self) {
        self.mask.fill(false);
    }

    pub fn invert(&mut self) {
        for v in &mut self.mask {
            *v = !*v;
        }
    }

    pub fn bounds(&self) -> Option<(u32, u32, u32, u32)> {
        let mut min_x = self.width;
        let mut min_y = self.height;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        let mut any = false;
        for y in 0..self.height {
            for x in 0..self.width {
                if self.mask[(y as usize) * (self.width as usize) + (x as usize)] {
                    any = true;
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        if any {
            Some((min_x, min_y, max_x - min_x + 1, max_y - min_y + 1))
        } else {
            None
        }
    }

    pub fn combine(&mut self, incoming: &[bool], mode: SelectionMode) {
        if incoming.len() != self.mask.len() {
            return;
        }
        for (cur, &inc) in self.mask.iter_mut().zip(incoming.iter()) {
            *cur = match mode {
                SelectionMode::Replace => inc,
                SelectionMode::Add => *cur || inc,
                SelectionMode::Subtract => *cur && !inc,
                SelectionMode::Intersect => *cur && inc,
            };
        }
    }

    pub fn select_rect(&mut self, x: i32, y: i32, width: i32, height: i32, mode: SelectionMode) {
        let ex = x.saturating_add(width);
        let ey = y.saturating_add(height);
        let x0 = x.min(ex);
        let y0 = y.min(ey);
        let x1 = x.max(ex);
        let y1 = y.max(ey);

        let mut incoming = vec![false; self.mask.len()];
        for py in y0.max(0)..y1.min(self.height as i32) {
            for px in x0.max(0)..x1.min(self.width as i32) {
                incoming[(py as usize) * (self.width as usize) + (px as usize)] = true;
            }
        }
        self.combine(&incoming, mode);
    }

    pub fn select_ellipse(&mut self, x: i32, y: i32, width: i32, height: i32, mode: SelectionMode) {
        let ex = x.saturating_add(width);
        let ey = y.saturating_add(height);
        let x0 = x.min(ex);
        let y0 = y.min(ey);
        let w = (width as i64).abs().max(1) as f32;
        let h = (height as i64).abs().max(1) as f32;
        let cx = x0 as f32 + w * 0.5;
        let cy = y0 as f32 + h * 0.5;
        let rx = (w * 0.5).max(0.5);
        let ry = (h * 0.5).max(0.5);

        let mut incoming = vec![false; self.mask.len()];
        for py in 0..self.height as i32 {
            for px in 0..self.width as i32 {
                let dx = (px as f32 + 0.5 - cx) / rx;
                let dy = (py as f32 + 0.5 - cy) / ry;
                if dx * dx + dy * dy <= 1.0 {
                    incoming[(py as usize) * (self.width as usize) + (px as usize)] = true;
                }
            }
        }
        self.combine(&incoming, mode);
    }

    /// Selects the pixels whose centers are inside the polygon (even-odd rule), with vertices on
    /// pixel centers. Each row intersects the edges once and sweeps the sorted crossings, so the
    /// cost is rows x (edges + width) rather than pixels x edges.
    pub fn select_lasso(&mut self, polygon: &[(i32, i32)], mode: SelectionMode) {
        if polygon.len() < 3 {
            return;
        }
        let mut incoming = vec![false; self.mask.len()];
        let mut crossings: Vec<f32> = Vec::with_capacity(polygon.len());
        for py in 0..self.height as i32 {
            let yf = py as f32 + 0.5;
            crossings.clear();
            let mut j = polygon.len() - 1;
            for i in 0..polygon.len() {
                let (xi, yi) = (polygon[i].0 as f32 + 0.5, polygon[i].1 as f32 + 0.5);
                let (xj, yj) = (polygon[j].0 as f32 + 0.5, polygon[j].1 as f32 + 0.5);
                if (yi > yf) != (yj > yf) {
                    crossings.push((xj - xi) * (yf - yi) / (yj - yi) + xi);
                }
                j = i;
            }
            crossings.sort_unstable_by(f32::total_cmp);
            // A pixel is inside when an odd number of crossings lie strictly right of its center.
            let mut passed = 0usize;
            for px in 0..self.width as i32 {
                let xf = px as f32 + 0.5;
                while passed < crossings.len() && crossings[passed] <= xf {
                    passed += 1;
                }
                if (crossings.len() - passed) % 2 == 1 {
                    incoming[(py as usize) * (self.width as usize) + (px as usize)] = true;
                }
            }
        }
        self.combine(&incoming, mode);
    }

    pub fn select_magic_wand(
        &mut self,
        canvas: &CanvasBuffer,
        seed_x: i32,
        seed_y: i32,
        tolerance: u8,
        contiguous: bool,
        mode: SelectionMode,
    ) {
        if !canvas.in_bounds(seed_x, seed_y) {
            return;
        }
        let target = canvas.get_pixel(seed_x, seed_y);
        let mut incoming = vec![false; self.mask.len()];
        let w = self.width as usize;

        if contiguous {
            let mut queue = VecDeque::new();
            queue.push_back((seed_x, seed_y));
            incoming[(seed_y as usize) * w + (seed_x as usize)] = true;
            while let Some((cx, cy)) = queue.pop_front() {
                for (nx, ny) in [(cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)] {
                    if !self.in_bounds(nx, ny) {
                        continue;
                    }
                    let idx = (ny as usize) * w + (nx as usize);
                    if incoming[idx] {
                        continue;
                    }
                    if canvas.get_pixel(nx, ny).max_channel_diff(target) <= tolerance {
                        incoming[idx] = true;
                        queue.push_back((nx, ny));
                    }
                }
            }
        } else {
            for y in 0..self.height as i32 {
                for x in 0..self.width as i32 {
                    if canvas.get_pixel(x, y).max_channel_diff(target) <= tolerance {
                        incoming[(y as usize) * w + (x as usize)] = true;
                    }
                }
            }
        }
        self.combine(&incoming, mode);
    }

    /// Grows the selection by `radius` pixels in the 4-connected (diamond) sense: a pixel becomes
    /// selected when its city-block distance to a selected pixel is at most `radius`. Runs in
    /// time proportional to the mask size whatever the radius.
    pub fn expand(&mut self, radius: u32) {
        if radius == 0 || self.is_empty() {
            return;
        }
        let dist = self.city_block_distance(true);
        for (cur, d) in self.mask.iter_mut().zip(dist) {
            *cur = d <= radius;
        }
    }

    /// Shrinks the selection by `radius` pixels: a selected pixel stays selected only when its
    /// city-block distance to an unselected pixel, or to the outside of the mask, is more than
    /// `radius`.
    pub fn contract(&mut self, radius: u32) {
        if radius == 0 {
            return;
        }
        let dist = self.city_block_distance(false);
        let (w, h) = (self.width as usize, self.height as usize);
        for (idx, (cur, d)) in self.mask.iter_mut().zip(dist).enumerate() {
            let (x, y) = (idx % w, idx / w);
            let to_edge = (x + 1).min(y + 1).min(w - x).min(h - y) as u32;
            *cur = *cur && d.min(to_edge) > radius;
        }
    }

    /// City-block distance from each pixel to the nearest pixel whose selected state is
    /// `selected` (`u32::MAX` when there is none), by the two-pass chamfer transform.
    fn city_block_distance(&self, selected: bool) -> Vec<u32> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut d: Vec<u32> = self.mask.iter().map(|&m| if m == selected { 0 } else { u32::MAX }).collect();
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if x > 0 {
                    d[i] = d[i].min(d[i - 1].saturating_add(1));
                }
                if y > 0 {
                    d[i] = d[i].min(d[i - w].saturating_add(1));
                }
            }
        }
        for y in (0..h).rev() {
            for x in (0..w).rev() {
                let i = y * w + x;
                if x + 1 < w {
                    d[i] = d[i].min(d[i + 1].saturating_add(1));
                }
                if y + 1 < h {
                    d[i] = d[i].min(d[i + w].saturating_add(1));
                }
            }
        }
        d
    }

    pub fn outline_border(&mut self, width: u32) {
        let mut inner = self.clone();
        inner.contract(width.max(1));
        for (cur, &inn) in self.mask.iter_mut().zip(inner.mask.iter()) {
            *cur = *cur && !inn;
        }
    }

    /// Extracts `[x1, y1, x2, y2]` pixel-grid boundary segments for marching ants rendering.
    pub fn marching_ants_segments(&self) -> Vec<[i32; 4]> {
        let mut segments = Vec::new();
        for y in 0..self.height as i32 {
            for x in 0..self.width as i32 {
                if !self.contains(x, y) {
                    continue;
                }
                if !self.contains(x, y - 1) {
                    segments.push([x, y, x + 1, y]);
                }
                if !self.contains(x, y + 1) {
                    segments.push([x, y + 1, x + 1, y + 1]);
                }
                if !self.contains(x - 1, y) {
                    segments.push([x, y, x, y + 1]);
                }
                if !self.contains(x + 1, y) {
                    segments.push([x + 1, y, x + 1, y + 1]);
                }
            }
        }
        segments
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MaskRepr<S> {
    width: u32,
    height: u32,
    bits: S,
}

const HEX: &[u8; 16] = b"0123456789abcdef";

impl Serialize for SelectionMask {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let bits: String = self
            .mask
            .chunks(4)
            .map(|nib| {
                let v = nib.iter().enumerate().fold(0usize, |acc, (i, &b)| acc | (usize::from(b) << (3 - i)));
                HEX[v] as char
            })
            .collect();
        MaskRepr {
            width: self.width,
            height: self.height,
            bits,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SelectionMask {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let repr = MaskRepr::<String>::deserialize(deserializer)?;
        let (w, h) = (repr.width, repr.height);
        if w == 0 || h == 0 || w > MAX_BUFFER_DIM || h > MAX_BUFFER_DIM {
            return Err(D::Error::custom(format!("invalid selection size {w}x{h}")));
        }
        let len = w as usize * h as usize;
        if repr.bits.len() != len.div_ceil(4) {
            return Err(D::Error::custom("selection bits do not match its size"));
        }
        let mut mask = Vec::with_capacity(len);
        for c in repr.bits.bytes() {
            let v = (c as char)
                .to_digit(16)
                .ok_or_else(|| D::Error::custom("selection bits must be hex digits"))?;
            for i in 0..4 {
                if mask.len() < len {
                    mask.push(v & (8 >> i) != 0);
                }
            }
        }
        Ok(Self {
            width: w,
            height: h,
            mask,
        })
    }
}
