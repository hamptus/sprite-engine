use crate::{canvas::CanvasBuffer, color::Rgba, selection::SelectionMask};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OutlineMatrix {
    #[default]
    Cross4,
    Square8,
    Horizontal,
    Vertical,
    DropShadowBottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ConvolutionPreset {
    #[default]
    Blur,
    Sharpen,
    Emboss,
    EdgeDetect,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PixelFx {
    BrightnessContrast {
        /// `-100..=100`
        brightness: i32,
        /// `-100..=100`
        contrast: i32,
    },
    HsvAdjust {
        /// `-180.0..=180.0`
        hue_delta: f32,
        /// `-1.0..=1.0`
        sat_delta: f32,
        /// `-1.0..=1.0`
        val_delta: f32,
    },
    ColorCurve {
        /// Gamma exponent (`0.1..=5.0`, `1.0` = identity)
        gamma: f32,
    },
    Invert,
    ReplaceColor {
        from: Rgba,
        to: Rgba,
        tolerance: u8,
    },
    Outline {
        color: Rgba,
        matrix: OutlineMatrix,
    },
    Convolution {
        preset: ConvolutionPreset,
    },
    Despeckle,
}

pub fn apply_fx(canvas: &mut CanvasBuffer, fx: &PixelFx, selection: Option<&SelectionMask>) {
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    let sel = selection.filter(|s| !s.is_empty());

    match fx {
        PixelFx::BrightnessContrast {
            brightness,
            contrast,
        } => {
            let b_off = (*brightness as f32 / 100.0) * 255.0;
            let c_norm = (*contrast as f32).clamp(-100.0, 100.0) * 2.55;
            let factor = (259.0 * (c_norm + 255.0)) / (255.0 * (259.0 - c_norm));
            for y in 0..h {
                for x in 0..w {
                    if sel.is_some_and(|m| !m.contains(x, y)) {
                        continue;
                    }
                    let px = canvas.get_pixel(x, y);
                    if px.a == 0 {
                        continue;
                    }
                    let adj = |v: u8| -> u8 {
                        (factor * (v as f32 + b_off - 128.0) + 128.0)
                            .round()
                            .clamp(0.0, 255.0) as u8
                    };
                    canvas.set_pixel(x, y, Rgba::new(adj(px.r), adj(px.g), adj(px.b), px.a));
                }
            }
        }
        PixelFx::HsvAdjust {
            hue_delta,
            sat_delta,
            val_delta,
        } => {
            for y in 0..h {
                for x in 0..w {
                    if sel.is_some_and(|m| !m.contains(x, y)) {
                        continue;
                    }
                    let px = canvas.get_pixel(x, y);
                    if px.a == 0 {
                        continue;
                    }
                    let (hue, sat, val) = px.to_hsv();
                    canvas.set_pixel(
                        x,
                        y,
                        Rgba::from_hsv(
                            hue + *hue_delta,
                            (sat + *sat_delta).clamp(0.0, 1.0),
                            (val + *val_delta).clamp(0.0, 1.0),
                            px.a,
                        ),
                    );
                }
            }
        }
        PixelFx::ColorCurve { gamma } => {
            let inv_g = 1.0 / gamma.clamp(0.1, 5.0);
            for y in 0..h {
                for x in 0..w {
                    if sel.is_some_and(|m| !m.contains(x, y)) {
                        continue;
                    }
                    let px = canvas.get_pixel(x, y);
                    if px.a == 0 {
                        continue;
                    }
                    let map = |v: u8| -> u8 {
                        ((v as f32 / 255.0).powf(inv_g) * 255.0)
                            .round()
                            .clamp(0.0, 255.0) as u8
                    };
                    canvas.set_pixel(x, y, Rgba::new(map(px.r), map(px.g), map(px.b), px.a));
                }
            }
        }
        PixelFx::Invert => {
            for y in 0..h {
                for x in 0..w {
                    if sel.is_some_and(|m| !m.contains(x, y)) {
                        continue;
                    }
                    let px = canvas.get_pixel(x, y);
                    if px.a == 0 {
                        continue;
                    }
                    canvas.set_pixel(x, y, Rgba::new(255 - px.r, 255 - px.g, 255 - px.b, px.a));
                }
            }
        }
        PixelFx::ReplaceColor {
            from,
            to,
            tolerance,
        } => {
            for y in 0..h {
                for x in 0..w {
                    if sel.is_some_and(|m| !m.contains(x, y)) {
                        continue;
                    }
                    if canvas.get_pixel(x, y).max_channel_diff(*from) <= *tolerance {
                        canvas.set_pixel(x, y, *to);
                    }
                }
            }
        }
        PixelFx::Outline { color, matrix } => {
            let orig = canvas.clone();
            let offsets: &[(i32, i32)] = match matrix {
                OutlineMatrix::Cross4 => &[(-1, 0), (1, 0), (0, -1), (0, 1)],
                OutlineMatrix::Square8 => &[
                    (-1, 0),
                    (1, 0),
                    (0, -1),
                    (0, 1),
                    (-1, -1),
                    (1, -1),
                    (-1, 1),
                    (1, 1),
                ],
                OutlineMatrix::Horizontal => &[(-1, 0), (1, 0)],
                OutlineMatrix::Vertical => &[(0, -1), (0, 1)],
                OutlineMatrix::DropShadowBottomRight => &[(-1, -1)],
            };

            for y in 0..h {
                for x in 0..w {
                    if sel.is_some_and(|m| !m.contains(x, y)) {
                        continue;
                    }
                    if orig.get_pixel(x, y).a > 0 {
                        continue;
                    }
                    let touches_opaque = offsets
                        .iter()
                        .any(|&(dx, dy)| orig.in_bounds(x + dx, y + dy) && orig.get_pixel(x + dx, y + dy).a > 0);
                    if touches_opaque {
                        canvas.set_pixel(x, y, *color);
                    }
                }
            }
        }
        PixelFx::Convolution { preset } => {
            let orig = canvas.clone();
            let (kernel, div, bias): ([[f32; 3]; 3], f32, f32) = match preset {
                ConvolutionPreset::Blur => (
                    [[1.0, 2.0, 1.0], [2.0, 4.0, 2.0], [1.0, 2.0, 1.0]],
                    16.0,
                    0.0,
                ),
                ConvolutionPreset::Sharpen => (
                    [[0.0, -1.0, 0.0], [-1.0, 5.0, -1.0], [0.0, -1.0, 0.0]],
                    1.0,
                    0.0,
                ),
                ConvolutionPreset::Emboss => (
                    [[-2.0, -1.0, 0.0], [-1.0, 1.0, 1.0], [0.0, 1.0, 2.0]],
                    1.0,
                    128.0,
                ),
                ConvolutionPreset::EdgeDetect => (
                    [[-1.0, -1.0, -1.0], [-1.0, 8.0, -1.0], [-1.0, -1.0, -1.0]],
                    1.0,
                    0.0,
                ),
            };

            for y in 0..h {
                for x in 0..w {
                    if sel.is_some_and(|m| !m.contains(x, y)) {
                        continue;
                    }
                    let center = orig.get_pixel(x, y);
                    if center.a == 0 && !matches!(preset, ConvolutionPreset::Blur) {
                        continue;
                    }
                    if matches!(preset, ConvolutionPreset::Blur) {
                        let mut premul_r = 0.0f32;
                        let mut premul_g = 0.0f32;
                        let mut premul_b = 0.0f32;
                        let mut sum_a = 0.0f32;
                        for (ky, row) in kernel.iter().enumerate() {
                            for (kx, &weight) in row.iter().enumerate() {
                                let sx = (x + kx as i32 - 1).clamp(0, w - 1);
                                let sy = (y + ky as i32 - 1).clamp(0, h - 1);
                                let p = orig.get_pixel(sx, sy);
                                let aw = (p.a as f32) * weight;
                                premul_r += (p.r as f32) * aw;
                                premul_g += (p.g as f32) * aw;
                                premul_b += (p.b as f32) * aw;
                                sum_a += aw;
                            }
                        }
                        let out_a = (sum_a / div).round().clamp(0.0, 255.0) as u8;
                        if out_a == 0 || sum_a <= 0.001 {
                            canvas.set_pixel(x, y, Rgba::TRANSPARENT);
                        } else {
                            canvas.set_pixel(
                                x,
                                y,
                                Rgba::new(
                                    (premul_r / sum_a).round().clamp(0.0, 255.0) as u8,
                                    (premul_g / sum_a).round().clamp(0.0, 255.0) as u8,
                                    (premul_b / sum_a).round().clamp(0.0, 255.0) as u8,
                                    out_a,
                                ),
                            );
                        }
                    } else {
                        let mut r = 0.0f32;
                        let mut g = 0.0f32;
                        let mut b = 0.0f32;
                        for (ky, row) in kernel.iter().enumerate() {
                            for (kx, &weight) in row.iter().enumerate() {
                                let sx = (x + kx as i32 - 1).clamp(0, w - 1);
                                let sy = (y + ky as i32 - 1).clamp(0, h - 1);
                                let p = orig.get_pixel(sx, sy);
                                r += p.r as f32 * weight;
                                g += p.g as f32 * weight;
                                b += p.b as f32 * weight;
                            }
                        }
                        canvas.set_pixel(
                            x,
                            y,
                            Rgba::new(
                                (r / div + bias).round().clamp(0.0, 255.0) as u8,
                                (g / div + bias).round().clamp(0.0, 255.0) as u8,
                                (b / div + bias).round().clamp(0.0, 255.0) as u8,
                                center.a,
                            ),
                        );
                    }
                }
            }
        }
        PixelFx::Despeckle => {
            let orig = canvas.clone();
            for y in 0..h {
                for x in 0..w {
                    if sel.is_some_and(|m| !m.contains(x, y)) {
                        continue;
                    }
                    let mut rs = Vec::with_capacity(9);
                    let mut gs = Vec::with_capacity(9);
                    let mut bs = Vec::with_capacity(9);
                    let center = orig.get_pixel(x, y);
                    if center.a == 0 {
                        continue;
                    }
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            if orig.in_bounds(x + dx, y + dy) {
                                let p = orig.get_pixel(x + dx, y + dy);
                                if p.a > 0 {
                                    rs.push(p.r);
                                    gs.push(p.g);
                                    bs.push(p.b);
                                }
                            }
                        }
                    }
                    rs.sort_unstable();
                    gs.sort_unstable();
                    bs.sort_unstable();
                    let mid = rs.len() / 2;
                    canvas.set_pixel(x, y, Rgba::new(rs[mid], gs[mid], bs[mid], center.a));
                }
            }
        }
    }
}
