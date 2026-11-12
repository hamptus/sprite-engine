use crate::canvas::CanvasBuffer;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SelectionMode {
    #[default]
    Replace,
    Add,
    Subtract,
    Intersect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

    pub fn select_lasso(&mut self, polygon: &[(i32, i32)], mode: SelectionMode) {
        if polygon.len() < 3 {
            return;
        }
        let mut incoming = vec![false; self.mask.len()];
        for py in 0..self.height as i32 {
            let yf = py as f32 + 0.5;
            for px in 0..self.width as i32 {
                let xf = px as f32 + 0.5;
                let mut inside = false;
                let mut j = polygon.len() - 1;
                for i in 0..polygon.len() {
                    let (xi, yi) = (polygon[i].0 as f32 + 0.5, polygon[i].1 as f32 + 0.5);
                    let (xj, yj) = (polygon[j].0 as f32 + 0.5, polygon[j].1 as f32 + 0.5);
                    if ((yi > yf) != (yj > yf))
                        && (xf < (xj - xi) * (yf - yi) / (yj - yi) + xi)
                    {
                        inside = !inside;
                    }
                    j = i;
                }
                if inside {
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

    pub fn expand(&mut self, radius: u32) {
        for _ in 0..radius {
            let prev = self.mask.clone();
            for y in 0..self.height as i32 {
                for x in 0..self.width as i32 {
                    let idx = (y as usize) * (self.width as usize) + (x as usize);
                    if prev[idx] {
                        continue;
                    }
                    for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                        if self.in_bounds(nx, ny)
                            && prev[(ny as usize) * (self.width as usize) + (nx as usize)]
                        {
                            self.mask[idx] = true;
                            break;
                        }
                    }
                }
            }
        }
    }

    pub fn contract(&mut self, radius: u32) {
        for _ in 0..radius {
            let prev = self.mask.clone();
            for y in 0..self.height as i32 {
                for x in 0..self.width as i32 {
                    let idx = (y as usize) * (self.width as usize) + (x as usize);
                    if !prev[idx] {
                        continue;
                    }
                    for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                        if !self.in_bounds(nx, ny)
                            || !prev[(ny as usize) * (self.width as usize) + (nx as usize)]
                        {
                            self.mask[idx] = false;
                            break;
                        }
                    }
                }
            }
        }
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
