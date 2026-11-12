use crate::color::Rgba;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
    Addition,
    Subtract,
    Divide,
}

impl BlendMode {
    pub const ALL: [BlendMode; 19] = [
        Self::Normal,
        Self::Multiply,
        Self::Screen,
        Self::Overlay,
        Self::Darken,
        Self::Lighten,
        Self::ColorDodge,
        Self::ColorBurn,
        Self::HardLight,
        Self::SoftLight,
        Self::Difference,
        Self::Exclusion,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
        Self::Addition,
        Self::Subtract,
        Self::Divide,
    ];

    /// Matches Aseprite binary Layer chunk (`0x2004`) blend mode IDs.
    pub const fn to_aseprite_id(self) -> u16 {
        match self {
            Self::Normal => 0,
            Self::Multiply => 1,
            Self::Screen => 2,
            Self::Overlay => 3,
            Self::Darken => 4,
            Self::Lighten => 5,
            Self::ColorDodge => 6,
            Self::ColorBurn => 7,
            Self::HardLight => 8,
            Self::SoftLight => 9,
            Self::Difference => 10,
            Self::Exclusion => 11,
            Self::Hue => 12,
            Self::Saturation => 13,
            Self::Color => 14,
            Self::Luminosity => 15,
            Self::Addition => 16,
            Self::Subtract => 17,
            Self::Divide => 18,
        }
    }

    pub const fn from_aseprite_id(id: u16) -> Self {
        match id {
            1 => Self::Multiply,
            2 => Self::Screen,
            3 => Self::Overlay,
            4 => Self::Darken,
            5 => Self::Lighten,
            6 => Self::ColorDodge,
            7 => Self::ColorBurn,
            8 => Self::HardLight,
            9 => Self::SoftLight,
            10 => Self::Difference,
            11 => Self::Exclusion,
            12 => Self::Hue,
            13 => Self::Saturation,
            14 => Self::Color,
            15 => Self::Luminosity,
            16 => Self::Addition,
            17 => Self::Subtract,
            18 => Self::Divide,
            _ => Self::Normal,
        }
    }
}

#[inline]
fn separable_channel(b: f32, s: f32, mode: BlendMode) -> f32 {
    match mode {
        BlendMode::Normal => s,
        BlendMode::Multiply => b * s,
        BlendMode::Screen => b + s - b * s,
        BlendMode::Overlay => {
            if b <= 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        }
        BlendMode::Darken => b.min(s),
        BlendMode::Lighten => b.max(s),
        BlendMode::ColorDodge => {
            if b <= 0.0 {
                0.0
            } else if s >= 1.0 {
                1.0
            } else {
                (b / (1.0 - s)).min(1.0)
            }
        }
        BlendMode::ColorBurn => {
            if b >= 1.0 {
                1.0
            } else if s <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - b) / s).min(1.0)
            }
        }
        BlendMode::HardLight => {
            if s <= 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        }
        BlendMode::SoftLight => {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 {
                    ((16.0 * b - 12.0) * b + 4.0) * b
                } else {
                    b.sqrt()
                };
                b + (2.0 * s - 1.0) * (d - b)
            }
        }
        BlendMode::Difference => (b - s).abs(),
        BlendMode::Exclusion => b + s - 2.0 * b * s,
        BlendMode::Addition => (b + s).min(1.0),
        BlendMode::Subtract => (b - s).max(0.0),
        BlendMode::Divide => {
            if s <= 1.0 / 255.0 {
                if b <= 0.0 {
                    0.0
                } else {
                    1.0
                }
            } else {
                (b / s).min(1.0)
            }
        }
        _ => s,
    }
}

#[inline]
fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

#[inline]
fn clip_color(mut c: [f32; 3]) -> [f32; 3] {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    if n < 0.0 && (l - n) > f32::EPSILON {
        for ch in &mut c {
            *ch = l + ((*ch - l) * l) / (l - n);
        }
    }
    if x > 1.0 && (x - l) > f32::EPSILON {
        for ch in &mut c {
            *ch = l + ((*ch - l) * (1.0 - l)) / (x - l);
        }
    }
    [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)]
}

#[inline]
fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    clip_color([c[0] + d, c[1] + d, c[2] + d])
}

#[inline]
fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn set_sat(mut c: [f32; 3], s: f32) -> [f32; 3] {
    let mut indices = [0usize, 1, 2];
    indices.sort_by(|&i, &j| c[i].total_cmp(&c[j]));
    let (min_i, mid_i, max_i) = (indices[0], indices[1], indices[2]);
    if c[max_i] > c[min_i] {
        c[mid_i] = ((c[mid_i] - c[min_i]) * s) / (c[max_i] - c[min_i]);
        c[max_i] = s;
    } else {
        c[mid_i] = 0.0;
        c[max_i] = 0.0;
    }
    c[min_i] = 0.0;
    c
}

/// Composites `src` onto `dst` using W3C / Aseprite straight-alpha backdrop blending
/// and an additional `opacity` multiplier (`0..=255`).
pub fn blend_pixel(dst: Rgba, src: Rgba, mode: BlendMode, opacity: u8) -> Rgba {
    if src.a == 0 || opacity == 0 {
        return dst;
    }
    let sa = (src.a as f32 / 255.0) * (opacity as f32 / 255.0);
    if sa <= 0.0 {
        return dst;
    }
    if dst.a == 0 {
        return Rgba::new(src.r, src.g, src.b, (sa * 255.0).round() as u8);
    }

    let da = dst.a as f32 / 255.0;
    let b = [
        dst.r as f32 / 255.0,
        dst.g as f32 / 255.0,
        dst.b as f32 / 255.0,
    ];
    let s = [
        src.r as f32 / 255.0,
        src.g as f32 / 255.0,
        src.b as f32 / 255.0,
    ];

    let blended = match mode {
        BlendMode::Hue => set_lum(set_sat(s, sat(b)), lum(b)),
        BlendMode::Saturation => set_lum(set_sat(b, sat(s)), lum(b)),
        BlendMode::Color => set_lum(s, lum(b)),
        BlendMode::Luminosity => set_lum(b, lum(s)),
        _ => [
            separable_channel(b[0], s[0], mode),
            separable_channel(b[1], s[1], mode),
            separable_channel(b[2], s[2], mode),
        ],
    };

    // W3C Porter-Duff source-over with blend function B(Cb, Cs):
    // Co = ((1 - sa) * da * Cb + (1 - da) * sa * Cs + sa * da * B(Cb, Cs)) / ao
    let out_a = sa + da * (1.0 - sa);
    if out_a <= f32::EPSILON {
        return Rgba::TRANSPARENT;
    }

    let mut out_rgb = [0u8; 3];
    for i in 0..3 {
        let premul = (1.0 - sa) * da * b[i] + (1.0 - da) * sa * s[i] + sa * da * blended[i];
        let unpremul = (premul / out_a).clamp(0.0, 1.0);
        out_rgb[i] = (unpremul * 255.0).round() as u8;
    }

    Rgba::new(
        out_rgb[0],
        out_rgb[1],
        out_rgb[2],
        (out_a.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}
