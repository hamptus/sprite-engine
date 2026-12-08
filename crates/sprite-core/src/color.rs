use crate::error::SpriteError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
    pub const BLACK: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };

    #[inline]
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub const fn to_array(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }

    #[inline]
    pub const fn from_array(arr: [u8; 4]) -> Self {
        Self {
            r: arr[0],
            g: arr[1],
            b: arr[2],
            a: arr[3],
        }
    }

    pub fn from_hex(hex: &str) -> Result<Self, SpriteError> {
        let trimmed = hex.trim().trim_start_matches('#');
        // Byte slicing below needs ASCII; anything else is not a hex color.
        if !trimmed.is_ascii() {
            return Err(SpriteError::PaletteError {
                message: format!("Invalid hex color '{hex}'"),
            });
        }
        match trimmed.len() {
            6 => {
                let r = u8::from_str_radix(&trimmed[0..2], 16).map_err(|_| SpriteError::PaletteError {
                    message: format!("Invalid hex color '{hex}'"),
                })?;
                let g = u8::from_str_radix(&trimmed[2..4], 16).map_err(|_| SpriteError::PaletteError {
                    message: format!("Invalid hex color '{hex}'"),
                })?;
                let b = u8::from_str_radix(&trimmed[4..6], 16).map_err(|_| SpriteError::PaletteError {
                    message: format!("Invalid hex color '{hex}'"),
                })?;
                Ok(Self::new(r, g, b, 255))
            }
            8 => {
                let r = u8::from_str_radix(&trimmed[0..2], 16).map_err(|_| SpriteError::PaletteError {
                    message: format!("Invalid hex color '{hex}'"),
                })?;
                let g = u8::from_str_radix(&trimmed[2..4], 16).map_err(|_| SpriteError::PaletteError {
                    message: format!("Invalid hex color '{hex}'"),
                })?;
                let b = u8::from_str_radix(&trimmed[4..6], 16).map_err(|_| SpriteError::PaletteError {
                    message: format!("Invalid hex color '{hex}'"),
                })?;
                let a = u8::from_str_radix(&trimmed[6..8], 16).map_err(|_| SpriteError::PaletteError {
                    message: format!("Invalid hex color '{hex}'"),
                })?;
                Ok(Self::new(r, g, b, a))
            }
            3 => {
                let r = u8::from_str_radix(&trimmed[0..1], 16).map_err(|_| SpriteError::PaletteError {
                    message: format!("Invalid short hex color '{hex}'"),
                })?;
                let g = u8::from_str_radix(&trimmed[1..2], 16).map_err(|_| SpriteError::PaletteError {
                    message: format!("Invalid short hex color '{hex}'"),
                })?;
                let b = u8::from_str_radix(&trimmed[2..3], 16).map_err(|_| SpriteError::PaletteError {
                    message: format!("Invalid short hex color '{hex}'"),
                })?;
                Ok(Self::new(r * 17, g * 17, b * 17, 255))
            }
            _ => Err(SpriteError::PaletteError {
                message: format!("Expected 3, 6, or 8 hex digits, got '{hex}'"),
            }),
        }
    }

    pub fn to_hex(self, include_alpha: bool) -> String {
        if include_alpha {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        } else {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        }
    }

    /// Perceptual Rec.709 luminance in `0.0..=1.0`.
    #[inline]
    pub fn luminance(self) -> f32 {
        (0.2126 * self.r as f32 + 0.7152 * self.g as f32 + 0.0722 * self.b as f32) / 255.0
    }

    #[inline]
    pub fn to_grayscale(self) -> Self {
        let luma = (0.299 * self.r as f32 + 0.587 * self.g as f32 + 0.114 * self.b as f32)
            .round()
            .clamp(0.0, 255.0) as u8;
        Self::new(luma, luma, luma, self.a)
    }

    #[inline]
    pub fn distance_sq(self, other: Self) -> u32 {
        let dr = self.r as i32 - other.r as i32;
        let dg = self.g as i32 - other.g as i32;
        let db = self.b as i32 - other.b as i32;
        let da = self.a as i32 - other.a as i32;
        (dr * dr + dg * dg + db * db + da * da) as u32
    }

    /// This color in OKLab (`[L, a, b]`, L from 0 to 1), ignoring alpha. Distances in OKLab
    /// match how different two colors look far better than distances in RGB.
    pub fn to_oklab(self) -> [f32; 3] {
        fn linear(v: u8) -> f32 {
            static TABLE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
            TABLE.get_or_init(|| {
                std::array::from_fn(|i| {
                    let c = i as f32 / 255.0;
                    if c <= 0.04045 {
                        c / 12.92
                    } else {
                        ((c + 0.055) / 1.055).powf(2.4)
                    }
                })
            })[v as usize]
        }
        let (r, g, b) = (linear(self.r), linear(self.g), linear(self.b));
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        ]
    }

    /// The color for OKLab `[L, a, b]`, clamped into sRGB, with alpha `a`.
    pub fn from_oklab(lab: [f32; 3], alpha: u8) -> Self {
        let [l, a, b] = lab;
        let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        let r = 4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_;
        let g = -1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_38 * s_;
        let bl = -0.004_196_086_3 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_;
        let enc = |v: f32| {
            let v = v.clamp(0.0, 1.0);
            let c = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
            (c * 255.0).round().clamp(0.0, 255.0) as u8
        };
        Self::new(enc(r), enc(g), enc(bl), alpha)
    }

    /// Squared OKLab distance to `other`, ignoring alpha. About 0.0004 is a just-visible step.
    pub fn perceptual_distance_sq(self, other: Self) -> f32 {
        let (a, b) = (self.to_oklab(), other.to_oklab());
        (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
    }

    #[inline]
    pub fn max_channel_diff(self, other: Self) -> u8 {
        let dr = self.r.abs_diff(other.r);
        let dg = self.g.abs_diff(other.g);
        let db = self.b.abs_diff(other.b);
        let da = self.a.abs_diff(other.a);
        dr.max(dg).max(db).max(da)
    }

    /// Returns `(h_deg 0..360, s 0..1, v 0..1)`.
    pub fn to_hsv(self) -> (f32, f32, f32) {
        let r = self.r as f32 / 255.0;
        let g = self.g as f32 / 255.0;
        let b = self.b as f32 / 255.0;

        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;

        let h = if delta <= f32::EPSILON {
            0.0
        } else if (max - r).abs() <= f32::EPSILON {
            60.0 * (((g - b) / delta).rem_euclid(6.0))
        } else if (max - g).abs() <= f32::EPSILON {
            60.0 * (((b - r) / delta) + 2.0)
        } else {
            60.0 * (((r - g) / delta) + 4.0)
        };

        let s = if max <= f32::EPSILON { 0.0 } else { delta / max };
        (h.rem_euclid(360.0), s.clamp(0.0, 1.0), max.clamp(0.0, 1.0))
    }

    pub fn from_hsv(h_deg: f32, s: f32, v: f32, a: u8) -> Self {
        let h = h_deg.rem_euclid(360.0);
        let s = s.clamp(0.0, 1.0);
        let v = v.clamp(0.0, 1.0);

        let c = v * s;
        let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
        let m = v - c;

        let (r1, g1, b1) = if h < 60.0 {
            (c, x, 0.0)
        } else if h < 120.0 {
            (x, c, 0.0)
        } else if h < 180.0 {
            (0.0, c, x)
        } else if h < 240.0 {
            (0.0, x, c)
        } else if h < 300.0 {
            (x, 0.0, c)
        } else {
            (c, 0.0, x)
        };

        Self::new(
            ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            a,
        )
    }

    /// Returns `(h_deg 0..360, s 0..1, l 0..1)`.
    pub fn to_hsl(self) -> (f32, f32, f32) {
        let r = self.r as f32 / 255.0;
        let g = self.g as f32 / 255.0;
        let b = self.b as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) * 0.5;
        let delta = max - min;

        if delta <= f32::EPSILON {
            return (0.0, 0.0, l);
        }
        let s = delta / (1.0 - (2.0 * l - 1.0).abs()).max(f32::EPSILON);
        let (h, _, _) = self.to_hsv();
        (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
    }

    pub fn from_hsl(h_deg: f32, s: f32, l: f32, a: u8) -> Self {
        let h = h_deg.rem_euclid(360.0);
        let s = s.clamp(0.0, 1.0);
        let l = l.clamp(0.0, 1.0);

        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
        let m = l - c * 0.5;

        let (r1, g1, b1) = if h < 60.0 {
            (c, x, 0.0)
        } else if h < 120.0 {
            (x, c, 0.0)
        } else if h < 180.0 {
            (0.0, c, x)
        } else if h < 240.0 {
            (0.0, x, c)
        } else if h < 300.0 {
            (x, 0.0, c)
        } else {
            (c, 0.0, x)
        };

        Self::new(
            ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            a,
        )
    }

    pub fn complementary(self) -> Self {
        let (h, s, v) = self.to_hsv();
        Self::from_hsv(h + 180.0, s, v, self.a)
    }

    pub fn triadic(self) -> [Self; 2] {
        let (h, s, v) = self.to_hsv();
        [
            Self::from_hsv(h + 120.0, s, v, self.a),
            Self::from_hsv(h + 240.0, s, v, self.a),
        ]
    }

    pub fn analogous(self) -> [Self; 2] {
        let (h, s, v) = self.to_hsv();
        [
            Self::from_hsv(h - 30.0, s, v, self.a),
            Self::from_hsv(h + 30.0, s, v, self.a),
        ]
    }

    pub fn split_complementary(self) -> [Self; 2] {
        let (h, s, v) = self.to_hsv();
        [
            Self::from_hsv(h + 150.0, s, v, self.a),
            Self::from_hsv(h + 210.0, s, v, self.a),
        ]
    }

    /// Generates a classic pixel-art hue-shifted shading ramp from dark cool shadows
    /// to bright warm highlights centered around `self`.
    pub fn pixel_art_shading_ramp(self, steps: usize) -> Vec<Self> {
        let count = steps.clamp(2, 16);
        let (base_h, base_s, base_v) = self.to_hsv();
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let t = i as f32 / (count - 1) as f32; // 0.0 (shadow) -> 1.0 (highlight)
            let centered = (t - 0.5) * 2.0; // -1.0 -> +1.0

            // Shift shadows toward cool violet/blue (240°), highlights toward warm yellow (55°)
            let target_hue = if centered < 0.0 { 240.0 } else { 55.0 };
            let mut diff = (target_hue - base_h + 540.0).rem_euclid(360.0) - 180.0;
            diff = diff.clamp(-90.0, 90.0);
            let h = base_h + diff * centered.abs() * 0.28;

            // Shadows slightly boost saturation; brightest highlights slightly desaturate
            let s = if centered < 0.0 {
                (base_s + (-centered) * 0.18).clamp(0.0, 1.0)
            } else {
                (base_s - centered * 0.22).clamp(0.0, 1.0)
            };

            let min_v = (base_v * 0.22).clamp(0.08, 0.35);
            let max_v = (base_v + (1.0 - base_v) * 0.85).clamp(0.65, 0.98);
            let v = if centered < 0.0 {
                base_v + (base_v - min_v) * centered
            } else {
                base_v + (max_v - base_v) * centered
            };

            out.push(Self::from_hsv(h, s, v, self.a));
        }
        out
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        Self::new(
            (self.r as f32 * inv + other.r as f32 * t).round() as u8,
            (self.g as f32 * inv + other.g as f32 * t).round() as u8,
            (self.b as f32 * inv + other.b as f32 * t).round() as u8,
            (self.a as f32 * inv + other.a as f32 * t).round() as u8,
        )
    }
}
