use crate::{
    blend::{blend_pixel, BlendMode},
    canvas::CanvasBuffer,
    color::Rgba,
    document::{Document, LayerId, SymmetryConfig},
    error::SpriteError,
    selection::SelectionMask,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BrushShape {
    #[default]
    Circle,
    Square,
    SlashForward,
    SlashBack,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomStamp {
    pub buffer: CanvasBuffer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brush {
    pub size: u32,
    pub shape: BrushShape,
    pub stamp: Option<CustomStamp>,
}

impl Default for Brush {
    fn default() -> Self {
        Self::single_pixel()
    }
}

impl Brush {
    pub fn single_pixel() -> Self {
        Self {
            size: 1,
            shape: BrushShape::Square,
            stamp: None,
        }
    }

    pub fn footprint_offsets(&self) -> Vec<(i32, i32, Option<Rgba>)> {
        if let Some(stamp) = &self.stamp {
            let mut out = Vec::new();
            let hw = (stamp.buffer.width() as i32) / 2;
            let hh = (stamp.buffer.height() as i32) / 2;
            for y in 0..stamp.buffer.height() as i32 {
                for x in 0..stamp.buffer.width() as i32 {
                    let px = stamp.buffer.get_pixel(x, y);
                    if px.a > 0 {
                        out.push((x - hw, y - hh, Some(px)));
                    }
                }
            }
            return out;
        }

        let sz = self.size.clamp(1, 128) as i32;
        if sz == 1 {
            return vec![(0, 0, None)];
        }
        let half = sz / 2;
        let start = -half;
        let end = start + sz;
        let mut out = Vec::new();

        match self.shape {
            BrushShape::Square => {
                for dy in start..end {
                    for dx in start..end {
                        out.push((dx, dy, None));
                    }
                }
            }
            BrushShape::Circle => {
                let cx = (start as f32 + end as f32) * 0.5;
                let cy = cx;
                let r = sz as f32 * 0.5;
                for dy in start..end {
                    for dx in start..end {
                        let fx = dx as f32 + 0.5 - cx;
                        let fy = dy as f32 + 0.5 - cy;
                        if fx * fx + fy * fy <= r * r + 0.15 {
                            out.push((dx, dy, None));
                        }
                    }
                }
            }
            BrushShape::SlashForward => {
                for i in 0..sz {
                    out.push((start + i, end - 1 - i, None));
                }
            }
            BrushShape::SlashBack => {
                for i in 0..sz {
                    out.push((start + i, start + i, None));
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum InkMode {
    #[default]
    Simple,
    AlphaCompositing,
    CopyColorAlpha,
    LockAlpha,
    Shading,
    Eraser,
    ColorReplacer,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrokeParams {
    pub brush: Brush,
    pub ink: InkMode,
    pub primary: Rgba,
    pub secondary: Rgba,
    pub use_secondary: bool,
    pub shading_ramp: Vec<Rgba>,
    pub pixel_perfect: bool,
}

impl Default for StrokeParams {
    fn default() -> Self {
        Self {
            brush: Brush::single_pixel(),
            ink: InkMode::Simple,
            primary: Rgba::BLACK,
            secondary: Rgba::TRANSPARENT,
            use_secondary: false,
            shading_ramp: Vec::new(),
            pixel_perfect: true,
        }
    }
}

/// Aseprite's Pixel-Perfect filter: removes L-shaped 1-pixel corner artifacts
/// from sequential freehand points.
pub fn filter_pixel_perfect(points: &[(i32, i32)]) -> Vec<(i32, i32)> {
    if points.is_empty() {
        return Vec::new();
    }
    // Deduplicate consecutive identical coordinates first
    let mut dedup: Vec<(i32, i32)> = Vec::with_capacity(points.len());
    for &pt in points {
        if dedup.last().copied() != Some(pt) {
            dedup.push(pt);
        }
    }
    if dedup.len() < 3 {
        return dedup;
    }

    let mut out = Vec::with_capacity(dedup.len());
    let mut i = 0;
    while i < dedup.len() {
        if i > 0 && i + 1 < dedup.len() {
            let prev = *out.last().unwrap_or(&dedup[i - 1]);
            let cur = dedup[i];
            let next = dedup[i + 1];
            let l_corner = ((prev.0 == cur.0 && (prev.1 - cur.1).abs() == 1)
                && (next.1 == cur.1 && (next.0 - cur.0).abs() == 1))
                || ((prev.1 == cur.1 && (prev.0 - cur.0).abs() == 1)
                    && (next.0 == cur.0 && (next.1 - cur.1).abs() == 1));
            if l_corner && (prev.0 - next.0).abs() == 1 && (prev.1 - next.1).abs() == 1 {
                // Skip `cur`, keep `next` immediately so double-eliminations don't detach lines
                out.push(next);
                i += 2;
                continue;
            }
        }
        out.push(dedup[i]);
        i += 1;
    }
    out
}

const MIN_SHAPE_COORD: i32 = -4096;
const MAX_SHAPE_COORD: i32 = 8192;

#[inline]
fn clamp_pt(x: i32, y: i32) -> (i32, i32) {
    (
        x.clamp(MIN_SHAPE_COORD, MAX_SHAPE_COORD),
        y.clamp(MIN_SHAPE_COORD, MAX_SHAPE_COORD),
    )
}

pub fn bresenham_line(x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<(i32, i32)> {
    let (x0, y0) = clamp_pt(x0, y0);
    let (x1, y1) = clamp_pt(x1, y1);
    let mut pts = Vec::new();
    let dx = (x1 as i64 - x0 as i64).abs();
    let sx: i64 = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 as i64 - y0 as i64).abs();
    let sy: i64 = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let mut cx = x0 as i64;
    let mut cy = y0 as i64;
    let tx = x1 as i64;
    let ty = y1 as i64;

    loop {
        pts.push((cx as i32, cy as i32));
        if cx == tx && cy == ty {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            cx += sx;
        }
        if e2 <= dx {
            err += dx;
            cy += sy;
        }
    }
    pts
}

/// Snaps `(x1, y1)` relative to `(x0, y0)` to pixel-art friendly angles:
/// 0°, 26.565° (2:1 isometric), 45° (1:1), 63.435° (1:2), 90°.
pub fn snap_line_endpoint(x0: i32, y0: i32, x1: i32, y1: i32) -> (i32, i32) {
    let (x0, y0) = clamp_pt(x0, y0);
    let (x1, y1) = clamp_pt(x1, y1);
    let dx = x1 - x0;
    let dy = y1 - y0;
    if dx == 0 && dy == 0 {
        return (x1, y1);
    }
    let adx = dx.abs() as f32;
    let ady = dy.abs() as f32;
    let sx = dx.signum();
    let sy = dy.signum();
    let ratio = if adx < 0.001 { 999.0 } else { ady / adx };

    if ratio < 0.25 {
        // Horizontal
        (x1, y0)
    } else if ratio < 0.72 {
        // 2:1 isometric pixel-art slope
        let steps = (adx / 2.0).round() as i32;
        (x0 + sx * steps * 2, y0 + sy * steps)
    } else if ratio < 1.38 {
        // 45° 1:1 diagonal
        let len = adx.max(ady).round() as i32;
        (x0 + sx * len, y0 + sy * len)
    } else if ratio < 4.0 {
        // 1:2 steep pixel-art slope
        let steps = (ady / 2.0).round() as i32;
        (x0 + sx * steps, y0 + sy * steps * 2)
    } else {
        // Vertical
        (x0, y1)
    }
}

pub fn quadratic_bezier_points(
    p0: (i32, i32),
    p1: (i32, i32),
    p2: (i32, i32),
) -> Vec<(i32, i32)> {
    let p0 = clamp_pt(p0.0, p0.1);
    let p1 = clamp_pt(p1.0, p1.1);
    let p2 = clamp_pt(p2.0, p2.1);
    let approx_len = ((p1.0 - p0.0).abs()
        + (p1.1 - p0.1).abs()
        + (p2.0 - p1.0).abs()
        + (p2.1 - p1.1).abs())
    .clamp(4, 16_384);
    let steps = (approx_len * 2) as usize;
    let mut raw = Vec::with_capacity(steps + 1);
    let mut prev = p0;
    raw.push(p0);
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let inv = 1.0 - t;
        let x = (inv * inv * p0.0 as f32 + 2.0 * inv * t * p1.0 as f32 + t * t * p2.0 as f32).round() as i32;
        let y = (inv * inv * p0.1 as f32 + 2.0 * inv * t * p1.1 as f32 + t * t * p2.1 as f32).round() as i32;
        if (x, y) != prev {
            for seg in bresenham_line(prev.0, prev.1, x, y).into_iter().skip(1) {
                raw.push(seg);
            }
            prev = (x, y);
        }
    }
    filter_pixel_perfect(&raw)
}

/// Pixels along a cubic bezier from `p0` to `p3` with controls `p1` and `p2`, connected with
/// Bresenham segments and cleaned with the pixel-perfect filter like `quadratic_bezier_points`.
pub fn cubic_bezier_points(p0: (i32, i32), p1: (i32, i32), p2: (i32, i32), p3: (i32, i32)) -> Vec<(i32, i32)> {
    let p0 = clamp_pt(p0.0, p0.1);
    let p1 = clamp_pt(p1.0, p1.1);
    let p2 = clamp_pt(p2.0, p2.1);
    let p3 = clamp_pt(p3.0, p3.1);
    let approx_len = ((p1.0 - p0.0).abs()
        + (p1.1 - p0.1).abs()
        + (p2.0 - p1.0).abs()
        + (p2.1 - p1.1).abs()
        + (p3.0 - p2.0).abs()
        + (p3.1 - p2.1).abs())
    .clamp(4, 16_384);
    let steps = (approx_len * 2) as usize;
    let mut raw = Vec::with_capacity(steps + 1);
    let mut prev = p0;
    raw.push(p0);
    let at = |a: i32, b: i32, c: i32, d: i32, t: f32| {
        let inv = 1.0 - t;
        (inv * inv * inv * a as f32 + 3.0 * inv * inv * t * b as f32 + 3.0 * inv * t * t * c as f32 + t * t * t * d as f32)
            .round() as i32
    };
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let x = at(p0.0, p1.0, p2.0, p3.0, t);
        let y = at(p0.1, p1.1, p2.1, p3.1, t);
        if (x, y) != prev {
            raw.extend(bresenham_line(prev.0, prev.1, x, y).into_iter().skip(1));
            prev = (x, y);
        }
    }
    filter_pixel_perfect(&raw)
}

/// An inclusive clip window `(min_x, min_y, max_x, max_y)`.
pub type ClipRect = (i32, i32, i32, i32);

#[inline]
fn in_clip(clip: ClipRect, (x, y): (i32, i32)) -> bool {
    x >= clip.0 && y >= clip.1 && x <= clip.2 && y <= clip.3
}

/// The pixels of `ellipse_points(x0, y0, x1, y1, filled)` that fall inside `clip`, computed by
/// visiting only the clipped part of the bounding box (so a huge ellipse clipped to the canvas
/// costs canvas-sized work). Unlike `ellipse_points`, the bounding box is not capped at 4096.
pub fn ellipse_points_in(x0: i32, y0: i32, x1: i32, y1: i32, filled: bool, clip: ClipRect) -> Vec<(i32, i32)> {
    let (x0, y0) = clamp_pt(x0, y0);
    let (x1, y1) = clamp_pt(x1, y1);
    let min_x = x0.min(x1);
    let max_x = x0.max(x1);
    let min_y = y0.min(y1);
    let max_y = y0.max(y1);
    let w = (max_x - min_x + 1) as f32;
    let h = (max_y - min_y + 1) as f32;
    let cx = min_x as f32 + w * 0.5;
    let cy = min_y as f32 + h * 0.5;
    let rx = (w * 0.5).max(0.5);
    let ry = (h * 0.5).max(0.5);
    // Pixel centers outside the bounding box are always outside, matching `ellipse_points`.
    let inside = |x: i32, y: i32| {
        let dx = x as f32 + 0.5 - cx;
        let dy = y as f32 + 0.5 - cy;
        (dx * dx) / (rx * rx) + (dy * dy) / (ry * ry) <= 1.0
    };
    let mut pts = Vec::new();
    for y in min_y.max(clip.1)..=max_y.min(clip.3) {
        for x in min_x.max(clip.0)..=max_x.min(clip.2) {
            if !inside(x, y) {
                continue;
            }
            if filled || !inside(x - 1, y) || !inside(x + 1, y) || !inside(x, y - 1) || !inside(x, y + 1) {
                pts.push((x, y));
            }
        }
    }
    pts
}

/// The pixels of `contour_polygon_points(vertices)` that fall inside `clip`, computed with
/// per-row crossings instead of a point-in-polygon test per pixel. Unlike
/// `contour_polygon_points`, the bounding box is not capped at 4096.
pub fn polygon_points_in(vertices: &[(i32, i32)], clip: ClipRect) -> Vec<(i32, i32)> {
    let clamped: Vec<(i32, i32)> = vertices.iter().map(|&(x, y)| clamp_pt(x, y)).collect();
    let keep = |pts: Vec<(i32, i32)>| pts.into_iter().filter(|&p| in_clip(clip, p)).collect::<Vec<_>>();
    match clamped.len() {
        0 => return Vec::new(),
        1 => return keep(clamped),
        2 => return keep(bresenham_line(clamped[0].0, clamped[0].1, clamped[1].0, clamped[1].1)),
        _ => {}
    }
    let min_x = clamped.iter().map(|p| p.0).min().unwrap_or(0).max(clip.0);
    let max_x = clamped.iter().map(|p| p.0).max().unwrap_or(0).min(clip.2);
    let min_y = clamped.iter().map(|p| p.1).min().unwrap_or(0).max(clip.1);
    let max_y = clamped.iter().map(|p| p.1).max().unwrap_or(0).min(clip.3);
    let mut pts = Vec::new();
    let mut crossings: Vec<f32> = Vec::with_capacity(clamped.len());
    for py in min_y..=max_y {
        let yf = py as f32 + 0.5;
        crossings.clear();
        let mut j = clamped.len() - 1;
        for i in 0..clamped.len() {
            let (xi, yi) = (clamped[i].0 as f32 + 0.5, clamped[i].1 as f32 + 0.5);
            let (xj, yj) = (clamped[j].0 as f32 + 0.5, clamped[j].1 as f32 + 0.5);
            if (yi > yf) != (yj > yf) {
                // Same expression as `contour_polygon_points`, so results match bit for bit.
                crossings.push((xj - xi) * (yf - yi) / (yj - yi) + xi);
            }
            j = i;
        }
        crossings.sort_unstable_by(f32::total_cmp);
        // A pixel is inside when an odd number of crossings lie strictly right of its center.
        let mut passed = 0usize;
        for px in min_x..=max_x {
            let xf = px as f32 + 0.5;
            while passed < crossings.len() && crossings[passed] <= xf {
                passed += 1;
            }
            if (crossings.len() - passed) % 2 == 1 {
                pts.push((px, py));
            }
        }
    }
    for i in 0..clamped.len() {
        let a = clamped[i];
        let b = clamped[(i + 1) % clamped.len()];
        pts.extend(bresenham_line(a.0, a.1, b.0, b.1).into_iter().filter(|&p| in_clip(clip, p)));
    }
    pts.sort_unstable();
    pts.dedup();
    pts
}

pub fn rect_points(x0: i32, y0: i32, x1: i32, y1: i32, filled: bool) -> Vec<(i32, i32)> {
    let (x0, y0) = clamp_pt(x0, y0);
    let (x1, y1) = clamp_pt(x1, y1);
    let min_x = x0.min(x1);
    let max_x = x0.max(x1);
    let min_y = y0.min(y1);
    let max_y = y0.max(y1);
    let mut pts = Vec::new();
    if filled {
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                pts.push((x, y));
            }
        }
    } else {
        for x in min_x..=max_x {
            pts.push((x, min_y));
            if max_y != min_y {
                pts.push((x, max_y));
            }
        }
        for y in (min_y + 1)..max_y {
            pts.push((min_x, y));
            if max_x != min_x {
                pts.push((max_x, y));
            }
        }
    }
    pts
}

pub fn ellipse_points(x0: i32, y0: i32, x1: i32, y1: i32, filled: bool) -> Vec<(i32, i32)> {
    let (x0, y0) = clamp_pt(x0, y0);
    let (x1, y1) = clamp_pt(x1, y1);
    let min_x = x0.min(x1);
    let max_x = x0.max(x1);
    let min_y = y0.min(y1);
    let max_y = y0.max(y1);
    let wi = (max_x - min_x + 1).clamp(1, 4096);
    let hi = (max_y - min_y + 1).clamp(1, 4096);
    let w = wi as f32;
    let h = hi as f32;
    let cx = min_x as f32 + w * 0.5;
    let cy = min_y as f32 + h * 0.5;
    let rx = (w * 0.5).max(0.5);
    let ry = (h * 0.5).max(0.5);

    let mut inside_grid = vec![false; (wi as usize) * (hi as usize)];
    for ly in 0..hi {
        for lx in 0..wi {
            let dx = (min_x + lx) as f32 + 0.5 - cx;
            let dy = (min_y + ly) as f32 + 0.5 - cy;
            if (dx * dx) / (rx * rx) + (dy * dy) / (ry * ry) <= 1.0 {
                inside_grid[(ly as usize) * (wi as usize) + (lx as usize)] = true;
            }
        }
    }

    let mut pts = Vec::new();
    for ly in 0..hi {
        for lx in 0..wi {
            let idx = (ly as usize) * (wi as usize) + (lx as usize);
            if !inside_grid[idx] {
                continue;
            }
            if filled {
                pts.push((min_x + lx, min_y + ly));
            } else {
                // Outline pixel if any 4-neighbor is outside the ellipse
                let border = [(lx - 1, ly), (lx + 1, ly), (lx, ly - 1), (lx, ly + 1)]
                    .into_iter()
                    .any(|(nx, ny)| {
                        nx < 0
                            || ny < 0
                            || nx >= wi
                            || ny >= hi
                            || !inside_grid[(ny as usize) * (wi as usize) + (nx as usize)]
                    });
                if border {
                    pts.push((min_x + lx, min_y + ly));
                }
            }
        }
    }
    pts
}

pub fn contour_polygon_points(vertices: &[(i32, i32)]) -> Vec<(i32, i32)> {
    if vertices.is_empty() {
        return Vec::new();
    }
    let clamped: Vec<(i32, i32)> = vertices.iter().map(|&(x, y)| clamp_pt(x, y)).collect();
    if clamped.len() < 3 {
        return if clamped.len() == 2 {
            bresenham_line(clamped[0].0, clamped[0].1, clamped[1].0, clamped[1].1)
        } else {
            clamped
        };
    }
    let min_x = clamped.iter().map(|p| p.0).min().unwrap_or(0);
    let max_x = clamped.iter().map(|p| p.0).max().unwrap_or(0).min(min_x + 4096);
    let min_y = clamped.iter().map(|p| p.1).min().unwrap_or(0);
    let max_y = clamped.iter().map(|p| p.1).max().unwrap_or(0).min(min_y + 4096);
    let mut pts = Vec::new();

    for py in min_y..=max_y {
        let yf = py as f32 + 0.5;
        for px in min_x..=max_x {
            let xf = px as f32 + 0.5;
            let mut inside = false;
            let mut j = clamped.len() - 1;
            for i in 0..clamped.len() {
                let (xi, yi) = (clamped[i].0 as f32 + 0.5, clamped[i].1 as f32 + 0.5);
                let (xj, yj) = (clamped[j].0 as f32 + 0.5, clamped[j].1 as f32 + 0.5);
                if ((yi > yf) != (yj > yf)) && (xf < (xj - xi) * (yf - yi) / (yj - yi) + xi) {
                    inside = !inside;
                }
                j = i;
            }
            if inside {
                pts.push((px, py));
            }
        }
    }
    // Include clean perimeter edges
    for i in 0..clamped.len() {
        let next = clamped[(i + 1) % clamped.len()];
        pts.extend(bresenham_line(clamped[i].0, clamped[i].1, next.0, next.1));
    }
    pts.sort_unstable();
    pts.dedup();
    pts
}

pub fn spray_points(center: (i32, i32), radius: u32, density: u32, mut seed: u64) -> Vec<(i32, i32)> {
    let r = radius.clamp(1, 64) as i32;
    let count = density.clamp(1, 128);
    let mut pts = Vec::with_capacity(count as usize);
    if seed == 0 {
        seed = 0x9e37_79b9_7f4a_7c15;
    }
    for _ in 0..count {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let dx = ((seed as i32).rem_euclid(2 * r + 1)) - r;
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let dy = ((seed as i32).rem_euclid(2 * r + 1)) - r;
        if dx * dx + dy * dy <= r * r {
            pts.push((center.0 + dx, center.1 + dy));
        }
    }
    pts
}

/// Mirrors `v` across `axis` (in pixel-edge coordinates, so axis 4.0 maps 0 to 7).
#[inline]
fn mirror(axis: f32, v: i32) -> i32 {
    (2.0 * axis - 1.0 - v as f32).round() as i32
}

/// Writes `(x, y)` and its symmetry images into `out`, de-duplicated.
fn symmetry_images(sym: &SymmetryConfig, x: i32, y: i32, out: &mut Vec<(i32, i32)>) {
    out.clear();
    out.push((x, y));
    if sym.horizontal {
        out.push((mirror(sym.x_axis, x), y));
    }
    if sym.vertical {
        for i in 0..out.len() {
            let (px, py) = out[i];
            out.push((px, mirror(sym.y_axis, py)));
        }
    }
    if sym.diagonal {
        for i in 0..out.len() {
            let (px, py) = out[i];
            out.push((py, px));
        }
    }
    out.sort_unstable();
    out.dedup();
}

/// The `(x, y)` offset of a cel. Cel buffers are canvas sized, and canvas pixel `(x, y)` shows
/// buffer pixel `(x - cel.x, y - cel.y)`.
fn cel_offset(doc: &Document, layer_id: LayerId, frame: usize) -> (i32, i32) {
    doc.cel(layer_id, frame).map_or((0, 0), |c| (c.x, c.y))
}

fn apply_ink_pixel(existing: Rgba, draw_color: Rgba, params: &StrokeParams) -> Rgba {
    match params.ink {
        InkMode::Simple | InkMode::CopyColorAlpha => draw_color,
        InkMode::Eraser => Rgba::TRANSPARENT,
        InkMode::AlphaCompositing => blend_pixel(existing, draw_color, BlendMode::Normal, 255),
        InkMode::LockAlpha => {
            if existing.a == 0 {
                existing
            } else {
                Rgba::new(draw_color.r, draw_color.g, draw_color.b, existing.a)
            }
        }
        InkMode::ColorReplacer => {
            if params.use_secondary {
                if existing == params.secondary {
                    params.primary
                } else {
                    existing
                }
            } else if existing == params.primary {
                params.secondary
            } else {
                existing
            }
        }
        InkMode::Shading => {
            if existing.a == 0 || params.shading_ramp.len() < 2 {
                return existing;
            }
            if let Some(pos) = params.shading_ramp.iter().position(|&c| {
                c.r == existing.r && c.g == existing.g && c.b == existing.b
            }) {
                let next_idx = if params.use_secondary {
                    pos.saturating_sub(1)
                } else {
                    (pos + 1).min(params.shading_ramp.len() - 1)
                };
                let c = params.shading_ramp[next_idx];
                Rgba::new(c.r, c.g, c.b, existing.a)
            } else {
                existing
            }
        }
    }
}

/// Draws a freehand stroke: consecutive points are joined with Bresenham segments, the
/// pixel-perfect filter runs when enabled for a 1 px brush, and the result is stamped with
/// `apply_dabs`.
pub fn apply_stroke_points(
    doc: &mut Document,
    layer_id: LayerId,
    frame: usize,
    raw_points: &[(i32, i32)],
    params: &StrokeParams,
    selection: Option<&SelectionMask>,
) -> Result<(), SpriteError> {
    if raw_points.is_empty() {
        return Ok(());
    }
    let mut expanded = Vec::new();
    for (idx, &pt) in raw_points.iter().enumerate() {
        if idx == 0 {
            expanded.push(pt);
        } else {
            let prev = raw_points[idx - 1];
            expanded.extend(bresenham_line(prev.0, prev.1, pt.0, pt.1).into_iter().skip(1));
        }
    }
    let points = if params.pixel_perfect && params.brush.size == 1 && params.brush.stamp.is_none() {
        filter_pixel_perfect(&expanded)
    } else {
        expanded
    };
    apply_dabs(doc, layer_id, frame, &points, params, selection)
}

/// Stamps the brush once at each center, with no interpolation between centers. Centers are
/// canvas coordinates: the document symmetry mirrors them in canvas space, the cel offset maps
/// them into the cel buffer, tiled mode wraps them in buffer space, and the selection (also in
/// canvas space) masks the result. Colors are mapped to the color mode first. Shading and
/// alpha compositing touch each pixel at most once per call.
pub fn apply_dabs(
    doc: &mut Document,
    layer_id: LayerId,
    frame: usize,
    centers: &[(i32, i32)],
    params: &StrokeParams,
    selection: Option<&SelectionMask>,
) -> Result<(), SpriteError> {
    if centers.is_empty() {
        return Ok(());
    }
    let mut coerced_params = params.clone();
    coerced_params.primary = doc.coerce_color(params.primary);
    coerced_params.secondary = doc.coerce_color(params.secondary);
    coerced_params.shading_ramp = params.shading_ramp.iter().map(|&c| doc.coerce_color(c)).collect();

    let active_color = if coerced_params.use_secondary
        && !matches!(coerced_params.ink, InkMode::Shading | InkMode::ColorReplacer)
    {
        coerced_params.secondary
    } else {
        coerced_params.primary
    };

    let footprint: Vec<(i32, i32, Option<Rgba>)> = coerced_params
        .brush
        .footprint_offsets()
        .into_iter()
        .map(|(ox, oy, spx)| (ox, oy, spx.map(|c| doc.coerce_color(c))))
        .collect();
    let wrap_x = doc.tiled_mode.wraps_x();
    let wrap_y = doc.tiled_mode.wraps_y();
    let sel_active = selection.filter(|s| !s.is_empty());
    let sym = doc.symmetry;
    let (off_x, off_y) = cel_offset(doc, layer_id, frame);

    // Shading and alpha compositing must not re-apply where dabs overlap.
    let single_hit_per_stroke = matches!(coerced_params.ink, InkMode::Shading | InkMode::AlphaCompositing);
    let w = doc.width() as usize;
    let h = doc.height() as usize;
    let mut visited = if single_hit_per_stroke { vec![false; w * h] } else { Vec::new() };

    {
        let buf = doc.ensure_editable_cel_buffer(layer_id, frame)?;
        let mut images = Vec::with_capacity(8);
        for &(cx, cy) in centers {
            symmetry_images(&sym, cx, cy, &mut images);
            for &(ix, iy) in &images {
                for &(fx, fy, stamp_px) in &footprint {
                    let bx = ix.saturating_add(fx).saturating_sub(off_x);
                    let by = iy.saturating_add(fy).saturating_sub(off_y);
                    let Some((rx, ry)) = buf.resolve_coords(bx, by, wrap_x, wrap_y) else {
                        continue;
                    };
                    if sel_active.is_some_and(|m| !m.contains(rx.saturating_add(off_x), ry.saturating_add(off_y))) {
                        continue;
                    }
                    if single_hit_per_stroke {
                        let v_idx = (ry as usize) * w + (rx as usize);
                        if visited[v_idx] {
                            continue;
                        }
                        visited[v_idx] = true;
                    }
                    let existing = buf.get_pixel(rx, ry);
                    let draw_col = stamp_px.unwrap_or(active_color);
                    buf.set_pixel(rx, ry, apply_ink_pixel(existing, draw_col, &coerced_params));
                }
            }
        }
    }
    doc.coerce_cel(layer_id, frame);
    Ok(())
}

/// Sets each point (and its symmetry images) to `color` with a 1 px brush and simple ink.
pub fn apply_shape_points(
    doc: &mut Document,
    layer_id: LayerId,
    frame: usize,
    points: &[(i32, i32)],
    color: Rgba,
    selection: Option<&SelectionMask>,
) -> Result<(), SpriteError> {
    let params = StrokeParams {
        brush: Brush::single_pixel(),
        ink: InkMode::Simple,
        primary: color,
        secondary: Rgba::TRANSPARENT,
        use_secondary: false,
        shading_ramp: Vec::new(),
        pixel_perfect: false,
    };
    apply_dabs(doc, layer_id, frame, points, &params, selection)
}

#[allow(clippy::too_many_arguments)]
pub fn apply_jumble_or_blur(
    doc: &mut Document,
    layer_id: LayerId,
    frame: usize,
    points: &[(i32, i32)],
    radius: u32,
    jumble: bool,
    mut seed: u64,
    selection: Option<&SelectionMask>,
) -> Result<(), SpriteError> {
    let sel_active = selection.filter(|s| !s.is_empty());
    let brush = Brush {
        size: radius.clamp(1, 32),
        shape: BrushShape::Circle,
        stamp: None,
    };
    let footprint = brush.footprint_offsets();
    let buf = doc.ensure_editable_cel_buffer(layer_id, frame)?;
    if seed == 0 {
        seed = 0x517c_c1b7_2722_0a95;
    }

    if jumble {
        for &(cx, cy) in points {
            for &(ox, oy, _) in &footprint {
                let x = cx + ox;
                let y = cy + oy;
                if !buf.in_bounds(x, y) || sel_active.is_some_and(|m| !m.contains(x, y)) {
                    continue;
                }
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let dir = (seed % 4) as usize;
                let (nx, ny) = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)][dir];
                if buf.in_bounds(nx, ny) && sel_active.is_none_or(|m| m.contains(nx, ny)) {
                    let a = buf.get_pixel(x, y);
                    let b = buf.get_pixel(nx, ny);
                    buf.set_pixel(x, y, b);
                    buf.set_pixel(nx, ny, a);
                }
            }
        }
    } else {
        let orig = buf.clone();
        for &(cx, cy) in points {
            for &(ox, oy, _) in &footprint {
                let x = cx + ox;
                let y = cy + oy;
                if !buf.in_bounds(x, y) || sel_active.is_some_and(|m| !m.contains(x, y)) {
                    continue;
                }
                let mut premul_r = 0u32;
                let mut premul_g = 0u32;
                let mut premul_b = 0u32;
                let mut sa = 0u32;
                let mut cnt = 0u32;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        if orig.in_bounds(x + dx, y + dy) {
                            let p = orig.get_pixel(x + dx, y + dy);
                            let pa = p.a as u32;
                            premul_r += (p.r as u32) * pa;
                            premul_g += (p.g as u32) * pa;
                            premul_b += (p.b as u32) * pa;
                            sa += pa;
                            cnt += 1;
                        }
                    }
                }
                if let Some(avg_a) = sa.checked_div(cnt) {
                    let out_a = avg_a as u8;
                    let out_px = if out_a == 0 || sa == 0 {
                        Rgba::TRANSPARENT
                    } else {
                        Rgba::new(
                            ((premul_r + sa / 2) / sa).min(255) as u8,
                            ((premul_g + sa / 2) / sa).min(255) as u8,
                            ((premul_b + sa / 2) / sa).min(255) as u8,
                            out_a,
                        )
                    };
                    buf.set_pixel(x, y, out_px);
                }
            }
        }
    }
    let _ = buf;
    doc.coerce_cel(layer_id, frame);
    Ok(())
}

// --- Flood Fill & Bayer Dithering Gradients ---

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct FloodFillOptions {
    pub tolerance: u8,
    pub contiguous: bool,
    pub eight_connected: bool,
    pub sample_all_layers: bool,
    pub stop_at_grid: bool,
}

impl Default for FloodFillOptions {
    fn default() -> Self {
        Self {
            tolerance: 0,
            contiguous: true,
            eight_connected: false,
            sample_all_layers: false,
            stop_at_grid: false,
        }
    }
}

/// Flood fills from canvas pixel `(seed_x, seed_y)`. The seed, the selection, the grid, and
/// composite sampling are all in canvas space; the cel offset maps them onto the cel buffer.
#[allow(clippy::too_many_arguments)]
pub fn apply_flood_fill(
    doc: &mut Document,
    layer_id: LayerId,
    frame: usize,
    seed_x: i32,
    seed_y: i32,
    fill_color: Rgba,
    opts: &FloodFillOptions,
    selection: Option<&SelectionMask>,
) -> Result<(), SpriteError> {
    let w = doc.width() as i32;
    let h = doc.height() as i32;
    let (off_x, off_y) = cel_offset(doc, layer_id, frame);
    // Seed in buffer coordinates; canvas = buffer + offset.
    let bsx = seed_x.saturating_sub(off_x);
    let bsy = seed_y.saturating_sub(off_y);
    if bsx < 0 || bsy < 0 || bsx >= w || bsy >= h {
        return Ok(());
    }
    let canvas = |x: i32, y: i32| (x.saturating_add(off_x), y.saturating_add(off_y));
    let sel_active = selection.filter(|s| !s.is_empty());
    if sel_active.is_some_and(|m| !m.contains(seed_x, seed_y)) {
        return Ok(());
    }

    let coerced_fill = doc.coerce_color(fill_color);
    let grid = doc.grid;
    let sample_buf = if opts.sample_all_layers {
        let comp = doc.composite_frame(frame, false);
        if (off_x, off_y) == (0, 0) {
            comp
        } else {
            let mut shifted = CanvasBuffer::new(w as u32, h as u32)?;
            for y in 0..h {
                for x in 0..w {
                    let (cx, cy) = canvas(x, y);
                    shifted.set_pixel(x, y, comp.get_pixel(cx, cy));
                }
            }
            shifted
        }
    } else {
        doc.ensure_editable_cel_buffer(layer_id, frame)?.clone()
    };

    let target = sample_buf.get_pixel(bsx, bsy);
    if target == coerced_fill && opts.tolerance == 0 {
        return Ok(());
    }

    let cell = |(cx, cy): (i32, i32)| {
        (
            cx.saturating_sub(grid.offset_x).div_euclid(grid.grid_width.max(1) as i32),
            cy.saturating_sub(grid.offset_y).div_euclid(grid.grid_height.max(1) as i32),
        )
    };
    let seed_cell = cell((seed_x, seed_y));

    let mut to_fill = vec![false; (w as usize) * (h as usize)];
    if opts.contiguous {
        let mut queue = VecDeque::new();
        queue.push_back((bsx, bsy));
        to_fill[(bsy as usize) * (w as usize) + (bsx as usize)] = true;

        while let Some((cx, cy)) = queue.pop_front() {
            let neighbors: &[(i32, i32)] = if opts.eight_connected {
                &[
                    (cx - 1, cy),
                    (cx + 1, cy),
                    (cx, cy - 1),
                    (cx, cy + 1),
                    (cx - 1, cy - 1),
                    (cx + 1, cy - 1),
                    (cx - 1, cy + 1),
                    (cx + 1, cy + 1),
                ]
            } else {
                &[(cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)]
            };

            for &(nx, ny) in neighbors {
                if nx < 0 || ny < 0 || nx >= w || ny >= h {
                    continue;
                }
                let (canvas_x, canvas_y) = canvas(nx, ny);
                if sel_active.is_some_and(|m| !m.contains(canvas_x, canvas_y)) {
                    continue;
                }
                if opts.stop_at_grid && cell((canvas_x, canvas_y)) != seed_cell {
                    continue;
                }
                let idx = (ny as usize) * (w as usize) + (nx as usize);
                if to_fill[idx] {
                    continue;
                }
                if sample_buf.get_pixel(nx, ny).max_channel_diff(target) <= opts.tolerance {
                    to_fill[idx] = true;
                    queue.push_back((nx, ny));
                }
            }
        }
    } else {
        for y in 0..h {
            for x in 0..w {
                let (canvas_x, canvas_y) = canvas(x, y);
                if sel_active.is_some_and(|m| !m.contains(canvas_x, canvas_y)) {
                    continue;
                }
                if sample_buf.get_pixel(x, y).max_channel_diff(target) <= opts.tolerance {
                    to_fill[(y as usize) * (w as usize) + (x as usize)] = true;
                }
            }
        }
    }

    let dst = doc.ensure_editable_cel_buffer(layer_id, frame)?;
    for y in 0..h {
        for x in 0..w {
            if to_fill[(y as usize) * (w as usize) + (x as usize)] {
                dst.set_pixel(x, y, coerced_fill);
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GradientKind {
    #[default]
    Linear,
    Radial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DitherMatrix {
    #[default]
    None,
    Bayer2x2,
    Bayer4x4,
    Bayer8x8,
    Checkerboard,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct GradientOptions {
    pub kind: GradientKind,
    pub dither: DitherMatrix,
    pub start: (i32, i32),
    pub end: (i32, i32),
    pub primary: Rgba,
    pub secondary: Rgba,
}

pub fn bayer_threshold(x: u32, y: u32, matrix: DitherMatrix) -> f32 {
    const BAYER2: [[u8; 2]; 2] = [[0, 2], [3, 1]];
    const BAYER4: [[u8; 4]; 4] = [
        [0, 8, 2, 10],
        [12, 4, 14, 6],
        [3, 11, 1, 9],
        [15, 7, 13, 5],
    ];
    const BAYER8: [[u8; 8]; 8] = [
        [0, 32, 8, 40, 2, 34, 10, 42],
        [48, 16, 56, 24, 50, 18, 58, 26],
        [12, 44, 4, 36, 14, 46, 6, 38],
        [60, 28, 52, 20, 62, 30, 54, 22],
        [3, 35, 11, 43, 1, 33, 9, 41],
        [51, 19, 59, 27, 49, 17, 57, 25],
        [15, 47, 7, 39, 13, 45, 5, 37],
        [63, 31, 55, 23, 61, 29, 53, 21],
    ];

    match matrix {
        DitherMatrix::None => 0.5,
        DitherMatrix::Checkerboard => {
            if ((x + y) & 1) == 0 {
                0.33
            } else {
                0.67
            }
        }
        DitherMatrix::Bayer2x2 => (BAYER2[(y & 1) as usize][(x & 1) as usize] as f32 + 0.5) / 4.0,
        DitherMatrix::Bayer4x4 => (BAYER4[(y & 3) as usize][(x & 3) as usize] as f32 + 0.5) / 16.0,
        DitherMatrix::Bayer8x8 => (BAYER8[(y & 7) as usize][(x & 7) as usize] as f32 + 0.5) / 64.0,
    }
}

/// Fills the cel with a gradient from `start` to `end` (canvas coordinates). The gradient
/// position, the dither pattern, and the selection are all in canvas space, and the result is
/// mapped to the color mode (so undithered gradients in indexed mode use palette colors).
pub fn apply_gradient(
    doc: &mut Document,
    layer_id: LayerId,
    frame: usize,
    opts: &GradientOptions,
    selection: Option<&SelectionMask>,
) -> Result<(), SpriteError> {
    let w = doc.width() as i32;
    let h = doc.height() as i32;
    let sel_active = selection.filter(|s| !s.is_empty());
    let c0 = doc.coerce_color(opts.primary);
    let c1 = doc.coerce_color(opts.secondary);
    let (off_x, off_y) = cel_offset(doc, layer_id, frame);

    // Float arithmetic from the start so extreme endpoints cannot overflow.
    let dx = opts.end.0 as f32 - opts.start.0 as f32;
    let dy = opts.end.1 as f32 - opts.start.1 as f32;
    let len_sq = (dx * dx + dy * dy).max(1.0);
    let len = len_sq.sqrt();

    let buf = doc.ensure_editable_cel_buffer(layer_id, frame)?;
    for y in 0..h {
        for x in 0..w {
            let cx = x.saturating_add(off_x);
            let cy = y.saturating_add(off_y);
            if sel_active.is_some_and(|m| !m.contains(cx, cy)) {
                continue;
            }
            let px = cx as f32 - opts.start.0 as f32;
            let py = cy as f32 - opts.start.1 as f32;
            let t = match opts.kind {
                GradientKind::Linear => ((px * dx + py * dy) / len_sq).clamp(0.0, 1.0),
                GradientKind::Radial => ((px * px + py * py).sqrt() / len).clamp(0.0, 1.0),
            };

            let out = if opts.dither == DitherMatrix::None {
                c0.lerp(c1, t)
            } else {
                // Bit casts keep the pattern continuous across negative canvas coordinates.
                let thresh = bayer_threshold(cx as u32, cy as u32, opts.dither);
                if t > thresh {
                    c1
                } else {
                    c0
                }
            };
            buf.set_pixel(x, y, out);
        }
    }
    doc.coerce_cel(layer_id, frame);
    Ok(())
}
