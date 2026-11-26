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

/// Multiplies two 8-bit unit values (`a * b / 255`) with the rounding Aseprite uses:
/// `t = a * b + 0x80; ((t >> 8) + t) >> 8`.
#[inline]
pub const fn mul_un8(a: u8, b: u8) -> u8 {
    let t = a as u32 * b as u32 + 0x80;
    (((t >> 8) + t) >> 8) as u8
}

/// Divides two 8-bit unit values (`a * 255 / b`) rounding to nearest. `b` must be non-zero.
#[inline]
const fn div_un8(a: u8, b: u8) -> u8 {
    ((a as u32 * 0xff + b as u32 / 2) / b as u32) as u8
}

#[inline]
fn blend_multiply(b: u8, s: u8) -> u8 {
    mul_un8(b, s)
}

#[inline]
fn blend_screen(b: u8, s: u8) -> u8 {
    (b as u16 + s as u16 - mul_un8(b, s) as u16) as u8
}

#[inline]
fn blend_hard_light(b: u8, s: u8) -> u8 {
    if s < 128 {
        blend_multiply(b, s << 1)
    } else {
        blend_screen(b, ((s as u16) * 2 - 255) as u8)
    }
}

#[inline]
fn blend_color_dodge(b: u8, s: u8) -> u8 {
    if b == 0 {
        return 0;
    }
    let s = 255 - s;
    if b >= s {
        255
    } else {
        div_un8(b, s)
    }
}

#[inline]
fn blend_color_burn(b: u8, s: u8) -> u8 {
    if b == 255 {
        return 255;
    }
    let b = 255 - b;
    if b >= s {
        0
    } else {
        255 - div_un8(b, s)
    }
}

#[inline]
fn blend_soft_light(b: u8, s: u8) -> u8 {
    let b = b as f64 / 255.0;
    let s = s as f64 / 255.0;
    let d = if b <= 0.25 {
        ((16.0 * b - 12.0) * b + 4.0) * b
    } else {
        b.sqrt()
    };
    let r = if s <= 0.5 {
        b - (1.0 - 2.0 * s) * b * (1.0 - b)
    } else {
        b + (2.0 * s - 1.0) * (d - b)
    };
    (r * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

#[inline]
fn blend_divide(b: u8, s: u8) -> u8 {
    if b == 0 {
        0
    } else if b >= s {
        255
    } else {
        div_un8(b, s)
    }
}

#[inline]
fn separable_channel(b: u8, s: u8, mode: BlendMode) -> u8 {
    match mode {
        BlendMode::Multiply => blend_multiply(b, s),
        BlendMode::Screen => blend_screen(b, s),
        BlendMode::Overlay => blend_hard_light(s, b),
        BlendMode::Darken => b.min(s),
        BlendMode::Lighten => b.max(s),
        BlendMode::ColorDodge => blend_color_dodge(b, s),
        BlendMode::ColorBurn => blend_color_burn(b, s),
        BlendMode::HardLight => blend_hard_light(b, s),
        BlendMode::SoftLight => blend_soft_light(b, s),
        BlendMode::Difference => b.abs_diff(s),
        BlendMode::Exclusion => {
            let t = mul_un8(b, s) as i32;
            (b as i32 + s as i32 - 2 * t).clamp(0, 255) as u8
        }
        BlendMode::Addition => b.saturating_add(s),
        BlendMode::Subtract => b.saturating_sub(s),
        BlendMode::Divide => blend_divide(b, s),
        _ => s,
    }
}

/// `0.3 r + 0.59 g + 0.11 b`, evaluated as `fma(0.11, b, fma(0.3, r, 0.59 g))`. That is the
/// rounding Aseprite's arm64 build produces (its compiler fuses the multiply-adds), and the
/// truncating conversion back to 8 bits makes the last bit visible.
#[inline]
fn lum(c: [f64; 3]) -> f64 {
    0.11f64.mul_add(c[2], 0.3f64.mul_add(c[0], 0.59 * c[1]))
}

#[inline]
fn clip_color(mut c: [f64; 3]) -> [f64; 3] {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    if n < 0.0 {
        for ch in &mut c {
            *ch = l + ((*ch - l) * l) / (l - n);
        }
    }
    if x > 1.0 {
        for ch in &mut c {
            *ch = l + ((*ch - l) * (1.0 - l)) / (x - l);
        }
    }
    c
}

#[inline]
fn set_lum(c: [f64; 3], l: f64) -> [f64; 3] {
    let d = l - lum(c);
    clip_color([c[0] + d, c[1] + d, c[2] + d])
}

#[inline]
fn sat(c: [f64; 3]) -> f64 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn set_sat(mut c: [f64; 3], s: f64) -> [f64; 3] {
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

#[inline]
fn unit_to_u8(v: f64) -> u8 {
    (v * 255.0).clamp(0.0, 255.0) as u8
}

/// Hue, Saturation, Color and Luminosity in f64, truncated back to 8 bits.
///
/// Known, accepted deviation: Hue and Saturation can differ from Aseprite 1.3.18 by 1 on one
/// channel for rare inputs whose exact result lands on an integer (measured: 2 and 37 of 65,536
/// random opaque pairs). Color and Luminosity matched all 65,536 pairs.
fn non_separable(b: [u8; 3], s: [u8; 3], mode: BlendMode) -> [u8; 3] {
    let b = b.map(|v| v as f64 / 255.0);
    let s = s.map(|v| v as f64 / 255.0);
    let out = match mode {
        BlendMode::Hue => set_lum(set_sat(s, sat(b)), lum(b)),
        BlendMode::Saturation => set_lum(set_sat(b, sat(s)), lum(b)),
        BlendMode::Color => set_lum(s, lum(b)),
        _ => set_lum(b, lum(s)),
    };
    out.map(unit_to_u8)
}

/// Aseprite's normal (source-over) compositing on straight-alpha pixels in 8-bit integer math.
fn blend_normal(dst: Rgba, src: Rgba, opacity: u8) -> Rgba {
    let sa = mul_un8(src.a, opacity);
    // An invisible source leaves the backdrop bytes untouched, so no (r, g, b, 0) leftovers.
    if sa == 0 {
        return dst;
    }
    if dst.a == 0 {
        return Rgba::new(src.r, src.g, src.b, sa);
    }
    let sa = sa as i32;
    let ba = dst.a as i32;
    let ra = sa + ba - mul_un8(dst.a, sa as u8) as i32;
    if ra == 0 {
        return Rgba::TRANSPARENT;
    }
    // Rust integer division truncates toward zero, which is the rounding Aseprite produces.
    let mix = |b: u8, s: u8| (b as i32 + (s as i32 - b as i32) * sa / ra) as u8;
    Rgba::new(mix(dst.r, src.r), mix(dst.g, src.g), mix(dst.b, src.b), ra as u8)
}

/// `a * b / 255` for a signed `a` in `-255..=255`, with the same rounding as [`mul_un8`] and
/// arithmetic (flooring) shifts for negative products.
#[inline]
const fn mul_un8_signed(a: i32, b: u8) -> i32 {
    let t = a * b as i32 + 0x80;
    ((t >> 8) + t) >> 8
}

/// Linear interpolation from `from` toward `to` by `t` (`0..=255`) on every channel including
/// alpha. A fully transparent endpoint contributes no color.
fn merge(from: Rgba, to: Rgba, t: u8) -> Rgba {
    let lerp = |f: u8, d: u8| (f as i32 + mul_un8_signed(d as i32 - f as i32, t)) as u8;
    let (r, g, b) = if from.a == 0 {
        (to.r, to.g, to.b)
    } else if to.a == 0 {
        (from.r, from.g, from.b)
    } else {
        (lerp(from.r, to.r), lerp(from.g, to.g), lerp(from.b, to.b))
    };
    let a = lerp(from.a, to.a);
    if a == 0 {
        Rgba::TRANSPARENT
    } else {
        Rgba::new(r, g, b, a)
    }
}

/// Composites `src` onto `dst` with `mode` and an additional `opacity` multiplier (`0..=255`),
/// reproducing Aseprite's integer blend math.
///
/// The blend function is applied to the color channels and the result, carrying the source
/// alpha, is composited onto `dst` with normal blending. That blended result only fully applies
/// where the backdrop is opaque: it is merged with a plain normal composite by the backdrop
/// alpha, then pulled further toward the blended result by the combined alpha of backdrop and
/// source. Over a fully transparent backdrop every mode behaves like `Normal`.
pub fn blend_pixel(dst: Rgba, src: Rgba, mode: BlendMode, opacity: u8) -> Rgba {
    if mode == BlendMode::Normal || dst.a == 0 {
        return blend_normal(dst, src, opacity);
    }
    let b = [dst.r, dst.g, dst.b];
    let s = [src.r, src.g, src.b];
    let color = match mode {
        BlendMode::Hue | BlendMode::Saturation | BlendMode::Color | BlendMode::Luminosity => {
            non_separable(b, s, mode)
        }
        _ => [
            separable_channel(b[0], s[0], mode),
            separable_channel(b[1], s[1], mode),
            separable_channel(b[2], s[2], mode),
        ],
    };
    let normal = blend_normal(dst, src, opacity);
    let blended = blend_normal(dst, Rgba::new(color[0], color[1], color[2], src.a), opacity);
    let toward_blend = merge(normal, blended, dst.a);
    let composite_alpha = mul_un8(dst.a, mul_un8(src.a, opacity));
    merge(toward_blend, blended, composite_alpha)
}
