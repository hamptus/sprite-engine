use crate::{canvas::CanvasBuffer, color::Rgba, error::SpriteError};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaletteFormat {
    Gpl,
    JascPal,
    Hex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaletteSortBy {
    Luminance,
    Hue,
    Saturation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Palette {
    pub name: String,
    colors: Vec<Rgba>,
    /// Per-entry names (Aseprite palette entry names). Either empty or the same length as
    /// `colors`; kept in step by every method that adds, removes, or reorders colors.
    #[serde(default)]
    names: Vec<Option<String>>,
}

impl Default for Palette {
    fn default() -> Self {
        Self::preset("endesga-32").unwrap_or_else(|| {
            Self::from_colors("Default", vec![Rgba::TRANSPARENT, Rgba::BLACK, Rgba::WHITE])
        })
    }
}

impl Palette {
    pub fn from_colors(name: impl Into<String>, colors: Vec<Rgba>) -> Self {
        let colors = if colors.is_empty() {
            vec![Rgba::BLACK]
        } else {
            colors
        };
        Self {
            name: name.into(),
            colors,
            names: Vec::new(),
        }
    }

    /// The name of entry `idx`, if it has one.
    pub fn entry_name(&self, idx: usize) -> Option<&str> {
        self.names.get(idx).and_then(|n| n.as_deref())
    }

    /// Sets or clears the name of entry `idx`.
    pub fn set_entry_name(&mut self, idx: usize, name: Option<String>) -> Result<(), SpriteError> {
        if idx >= self.colors.len() {
            return Err(SpriteError::PaletteError {
                message: format!("Palette index {idx} out of bounds (len {})", self.colors.len()),
            });
        }
        if name.is_none() && self.names.is_empty() {
            return Ok(());
        }
        self.names.resize(self.colors.len(), None);
        self.names[idx] = name;
        if self.names.iter().all(Option::is_none) {
            self.names.clear();
        }
        Ok(())
    }

    pub fn preset_names() -> &'static [&'static str] {
        &[
            "endesga-32",
            "pico-8",
            "sweetie-16",
            "db16",
            "db32",
            "gameboy",
            "grayscale-16",
        ]
    }

    pub fn preset(id: &str) -> Option<Self> {
        let parse_list = |name: &str, hexes: &[&str]| -> Self {
            let colors = hexes
                .iter()
                .filter_map(|h| Rgba::from_hex(h).ok())
                .collect::<Vec<_>>();
            Self::from_colors(name, colors)
        };

        match id.to_ascii_lowercase().as_str() {
            "pico-8" | "pico8" => Some(parse_list(
                "PICO-8",
                &[
                    "#000000", "#1D2B53", "#7E2553", "#008751", "#AB5236", "#5F574F", "#C2C3C7",
                    "#FFF1E8", "#FF004D", "#FFA300", "#FFEC27", "#00E436", "#29ADFF", "#83769C",
                    "#FF77A8", "#FFCCAA",
                ],
            )),
            "sweetie-16" | "sweetie16" => Some(parse_list(
                "Sweetie 16",
                &[
                    "#1A1C2C", "#5D275D", "#B13E53", "#EF7D57", "#FFCD75", "#A7F070", "#38B764",
                    "#257179", "#29366F", "#3B5DC9", "#41A6F6", "#73EFF7", "#F4F4F4", "#94B0C2",
                    "#566C86", "#333C57",
                ],
            )),
            "db16" => Some(parse_list(
                "DawnBringer 16",
                &[
                    "#140C1C", "#442434", "#30346D", "#4E4A4E", "#854C30", "#346524", "#D04648",
                    "#757161", "#597DCE", "#D27D2C", "#8595A1", "#6DAA2C", "#D2AA99", "#6DC2CA",
                    "#DAD45E", "#DEEED6",
                ],
            )),
            "db32" => Some(parse_list(
                "DawnBringer 32",
                &[
                    "#000000", "#222034", "#45283C", "#663931", "#8F563B", "#DF7126", "#D9A066",
                    "#EEC39A", "#FBF236", "#99E550", "#6ABE30", "#37946E", "#4B692F", "#524B24",
                    "#323C39", "#3F3F74", "#306082", "#5B6EE1", "#639BFF", "#5FCDE4", "#CBDBFC",
                    "#FFFFFF", "#9BADB7", "#847E87", "#696A6A", "#595652", "#76428A", "#AC3232",
                    "#D95763", "#D77BBA", "#8F974A", "#8A6F30",
                ],
            )),
            "endesga-32" | "endesga32" => Some(parse_list(
                "Endesga 32",
                &[
                    "#BE4A2F", "#D77643", "#EAD4AA", "#E4A672", "#B86F50", "#733E39", "#3E2731",
                    "#A22633", "#E43B44", "#F77622", "#FEAE34", "#FEE761", "#63C74D", "#3E8948",
                    "#265C42", "#193C3E", "#124E89", "#0099DB", "#2CE8F5", "#FFFFFF", "#C0CBDC",
                    "#8B9BB4", "#5A6988", "#3A4466", "#262B44", "#181425", "#FF0044", "#68386C",
                    "#B55088", "#F6757A", "#E8B796", "#C28569",
                ],
            )),
            "gameboy" | "dmg" => Some(parse_list(
                "Game Boy DMG",
                &["#0F380F", "#306230", "#8BAC0F", "#9BBC0F"],
            )),
            "grayscale-16" => {
                let colors = (0..16)
                    .map(|i| {
                        let v = (i * 17) as u8;
                        Rgba::new(v, v, v, 255)
                    })
                    .collect();
                Some(Self::from_colors("Grayscale 16", colors))
            }
            _ => None,
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.colors.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.colors.is_empty()
    }

    #[inline]
    pub fn colors(&self) -> &[Rgba] {
        &self.colors
    }

    #[inline]
    pub fn get(&self, idx: usize) -> Option<Rgba> {
        self.colors.get(idx).copied()
    }

    pub fn set(&mut self, idx: usize, color: Rgba) -> Result<(), SpriteError> {
        let len = self.colors.len();
        let slot = self.colors.get_mut(idx).ok_or_else(|| SpriteError::PaletteError {
            message: format!("Palette index {idx} out of bounds (len {len})"),
        })?;
        *slot = color;
        Ok(())
    }

    pub fn push(&mut self, color: Rgba) -> usize {
        self.colors.push(color);
        if !self.names.is_empty() {
            self.names.push(None);
        }
        self.colors.len() - 1
    }

    /// Inserts `color` at `idx` (at most `len`), shifting later entries up. Entry names stay with
    /// their colors.
    pub fn insert(&mut self, idx: usize, color: Rgba) -> Result<(), SpriteError> {
        if idx > self.colors.len() {
            return Err(SpriteError::PaletteError {
                message: format!("Palette index {idx} out of bounds (len {})", self.colors.len()),
            });
        }
        self.colors.insert(idx, color);
        if !self.names.is_empty() {
            self.names.insert(idx.min(self.names.len()), None);
        }
        Ok(())
    }

    pub fn remove(&mut self, idx: usize) -> Result<Rgba, SpriteError> {
        if self.colors.len() <= 1 {
            return Err(SpriteError::PaletteError {
                message: "Palette must retain at least 1 color".into(),
            });
        }
        if idx >= self.colors.len() {
            return Err(SpriteError::PaletteError {
                message: format!("Palette index {idx} out of bounds"),
            });
        }
        if idx < self.names.len() {
            self.names.remove(idx);
        }
        Ok(self.colors.remove(idx))
    }

    pub fn generate_ramp(&mut self, from_idx: usize, to_idx: usize) -> Result<(), SpriteError> {
        let (lo, hi) = if from_idx <= to_idx {
            (from_idx, to_idx)
        } else {
            (to_idx, from_idx)
        };
        if hi >= self.colors.len() {
            return Err(SpriteError::PaletteError {
                message: format!("Ramp index {hi} out of bounds"),
            });
        }
        if hi - lo <= 1 {
            return Ok(());
        }
        let start = self.colors[lo];
        let end = self.colors[hi];
        let span = (hi - lo) as f32;
        for idx in (lo + 1)..hi {
            let t = (idx - lo) as f32 / span;
            self.colors[idx] = start.lerp(end, t);
        }
        Ok(())
    }

    pub fn sort(&mut self, by: PaletteSortBy) {
        if !self.names.is_empty() {
            // Sort entries and names together so each name stays with its color.
            let mut entries: Vec<(Rgba, Option<String>)> = self
                .colors
                .iter()
                .copied()
                .zip(std::mem::take(&mut self.names))
                .collect();
            entries.sort_by(|a, b| Self::compare(by, &a.0, &b.0));
            (self.colors, self.names) = entries.into_iter().unzip();
            return;
        }
        self.colors.sort_by(|a, b| Self::compare(by, a, b));
    }

    fn compare(by: PaletteSortBy, a: &Rgba, b: &Rgba) -> std::cmp::Ordering {
        match by {
            PaletteSortBy::Luminance => a.luminance().total_cmp(&b.luminance()),
            PaletteSortBy::Hue => {
                let ha = a.to_hsv();
                let hb = b.to_hsv();
                ha.0.total_cmp(&hb.0).then_with(|| ha.2.total_cmp(&hb.2))
            }
            PaletteSortBy::Saturation => {
                let sa = a.to_hsv();
                let sb = b.to_hsv();
                sa.1.total_cmp(&sb.1).then_with(|| sa.2.total_cmp(&sb.2))
            }
        }
    }

    /// The index of the palette color that looks nearest to `target`: OKLab distance for color,
    /// with alpha compared separately so an opaque target never matches a transparent entry
    /// while an opaque one exists. An exact match wins outright.
    pub fn nearest_color_index(&self, target: Rgba, skip_index: Option<usize>) -> usize {
        let want = target.to_oklab();
        let mut best_idx = 0;
        let mut best_dist = f32::MAX;
        for (idx, c) in self.colors.iter().copied().enumerate() {
            if Some(idx) == skip_index {
                continue;
            }
            if c == target {
                return idx;
            }
            let lab = c.to_oklab();
            let da = (target.a as f32 - c.a as f32) / 255.0;
            // Alpha is weighted so a full alpha difference outweighs any color difference.
            let dist = (want[0] - lab[0]).powi(2) + (want[1] - lab[1]).powi(2) + (want[2] - lab[2]).powi(2) + da * da * 4.0;
            if dist < best_dist {
                best_dist = dist;
                best_idx = idx;
            }
        }
        best_idx
    }

    pub fn nearest_opaque_color(&self, target: Rgba) -> Rgba {
        if target.a == 0 {
            return Rgba::TRANSPARENT;
        }
        let idx = self.nearest_color_index(Rgba::new(target.r, target.g, target.b, 255), None);
        let c = self.colors.get(idx).copied().unwrap_or(target);
        Rgba::new(c.r, c.g, c.b, target.a)
    }

    /// Median-Cut color quantization from visible opaque pixels in `canvas`.
    pub fn quantize_from_canvas(canvas: &CanvasBuffer, max_colors: usize) -> Self {
        let mut samples = Vec::new();
        for chunk in canvas.raw_rgba().chunks_exact(4) {
            if chunk[3] >= 16 {
                samples.push(Rgba::new(chunk[0], chunk[1], chunk[2], 255));
            }
        }
        Self::quantize_from_rgba_samples("Quantized", &samples, max_colors)
    }

    /// Median-Cut color quantization from an arbitrary slice of opaque RGBA samples.
    pub fn quantize_from_rgba_samples(name: &str, raw_samples: &[Rgba], max_colors: usize) -> Self {
        let target_count = max_colors.clamp(2, 256);
        if raw_samples.is_empty() {
            return Self::from_colors(name, vec![Rgba::BLACK, Rgba::WHITE]);
        }

        // Subsample evenly if input exceeds 65,536 samples to bound memory and runtime
        let step = (raw_samples.len() / 65_536).max(1);
        let samples: Vec<Rgba> = raw_samples
            .iter()
            .step_by(step)
            .map(|c| Rgba::new(c.r, c.g, c.b, 255))
            .collect();

        // Deduplicate exact colors first if already <= target_count
        let mut unique = samples.clone();
        unique.sort_by_key(|c| (c.r, c.g, c.b));
        unique.dedup();
        if unique.len() <= target_count {
            return Self::from_colors(name, unique);
        }

        let mut boxes: Vec<Vec<Rgba>> = vec![samples];
        while boxes.len() < target_count {
            // Find box with largest channel range and > 1 element
            let mut split_candidate: Option<(usize, u8, u8)> = None;
            for (idx, bucket) in boxes.iter().enumerate() {
                if bucket.len() <= 1 {
                    continue;
                }
                let (mut min_r, mut max_r) = (255u8, 0u8);
                let (mut min_g, mut max_g) = (255u8, 0u8);
                let (mut min_b, mut max_b) = (255u8, 0u8);
                for c in bucket {
                    min_r = min_r.min(c.r);
                    max_r = max_r.max(c.r);
                    min_g = min_g.min(c.g);
                    max_g = max_g.max(c.g);
                    min_b = min_b.min(c.b);
                    max_b = max_b.max(c.b);
                }
                let rr = max_r - min_r;
                let rg = max_g - min_g;
                let rb = max_b - min_b;
                let (chan, span) = if rr >= rg && rr >= rb {
                    (0u8, rr)
                } else if rg >= rb {
                    (1u8, rg)
                } else {
                    (2u8, rb)
                };
                if span == 0 {
                    continue;
                }
                if split_candidate.is_none_or(|(_, _, best_span)| span > best_span) {
                    split_candidate = Some((idx, chan, span));
                }
            }

            let Some((box_idx, chan, _)) = split_candidate else {
                break;
            };
            let mut bucket = boxes.swap_remove(box_idx);
            bucket.sort_by_key(|c| match chan {
                0 => c.r,
                1 => c.g,
                _ => c.b,
            });
            let mid = bucket.len() / 2;
            let right = bucket.split_off(mid);
            boxes.push(bucket);
            boxes.push(right);
        }

        let mut result: Vec<Rgba> = boxes
            .into_iter()
            .filter(|b| !b.is_empty())
            .map(|b| {
                let len = b.len() as u64;
                let (sr, sg, sb) = b.iter().fold((0u64, 0u64, 0u64), |(r, g, bl), c| {
                    (r + c.r as u64, g + c.g as u64, bl + c.b as u64)
                });
                Rgba::new((sr / len) as u8, (sg / len) as u8, (sb / len) as u8, 255)
            })
            .collect();
        result.sort_by(|a, b| a.luminance().total_cmp(&b.luminance()));
        Self::from_colors("Quantized", result)
    }

    pub fn export_text(&self, format: PaletteFormat) -> String {
        match format {
            PaletteFormat::Gpl => {
                let mut out = String::new();
                out.push_str("GIMP Palette\n");
                out.push_str(&format!("Name: {}\n", self.name));
                out.push_str("Columns: 8\n#\n");
                for (i, c) in self.colors.iter().enumerate() {
                    out.push_str(&format!("{:3} {:3} {:3}\tColor {}\n", c.r, c.g, c.b, i));
                }
                out
            }
            PaletteFormat::JascPal => {
                let mut out = String::new();
                out.push_str("JASC-PAL\n0100\n");
                out.push_str(&format!("{}\n", self.colors.len()));
                for c in &self.colors {
                    out.push_str(&format!("{} {} {}\n", c.r, c.g, c.b));
                }
                out
            }
            PaletteFormat::Hex => {
                let mut out = String::new();
                for c in &self.colors {
                    out.push_str(&format!("{:02X}{:02X}{:02X}\n", c.r, c.g, c.b));
                }
                out
            }
        }
    }

    pub fn import_text(text: &str, format: PaletteFormat) -> Result<Self, SpriteError> {
        match format {
            PaletteFormat::Gpl => {
                let mut name = String::from("Imported GPL");
                let mut colors = Vec::new();
                let mut lines = text.lines();
                let Some(first) = lines.next() else {
                    return Err(SpriteError::PaletteError {
                        message: "Empty GPL file".into(),
                    });
                };
                if !first.trim().starts_with("GIMP Palette") {
                    return Err(SpriteError::PaletteError {
                        message: "Missing 'GIMP Palette' header".into(),
                    });
                }
                for line in lines {
                    let trimmed = line.trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("Columns:") {
                        continue;
                    }
                    if let Some(rest) = trimmed.strip_prefix("Name:") {
                        name = rest.trim().to_string();
                        continue;
                    }
                    let mut parts = trimmed.split_whitespace();
                    if let (Some(rs), Some(gs), Some(bs)) = (parts.next(), parts.next(), parts.next()) {
                        let r = rs.parse::<u8>().map_err(|_| SpriteError::PaletteError {
                            message: format!("Invalid R channel in GPL line: '{trimmed}'"),
                        })?;
                        let g = gs.parse::<u8>().map_err(|_| SpriteError::PaletteError {
                            message: format!("Invalid G channel in GPL line: '{trimmed}'"),
                        })?;
                        let b = bs.parse::<u8>().map_err(|_| SpriteError::PaletteError {
                            message: format!("Invalid B channel in GPL line: '{trimmed}'"),
                        })?;
                        colors.push(Rgba::new(r, g, b, 255));
                    }
                }
                if colors.is_empty() {
                    return Err(SpriteError::PaletteError {
                        message: "GPL palette contains no colors".into(),
                    });
                }
                Ok(Self::from_colors(name, colors))
            }
            PaletteFormat::JascPal => {
                let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
                let header = lines.next().unwrap_or_default();
                if header != "JASC-PAL" {
                    return Err(SpriteError::PaletteError {
                        message: "Missing 'JASC-PAL' header".into(),
                    });
                }
                let _version = lines.next().ok_or_else(|| SpriteError::PaletteError {
                    message: "Missing JASC-PAL version line".into(),
                })?;
                let count_str = lines.next().ok_or_else(|| SpriteError::PaletteError {
                    message: "Missing JASC-PAL color count".into(),
                })?;
                let expected = count_str.parse::<usize>().map_err(|_| SpriteError::PaletteError {
                    message: format!("Invalid JASC-PAL count '{count_str}'"),
                })?;
                let mut colors = Vec::with_capacity(expected.min(1024));
                for line in lines.take(expected.max(1)) {
                    let mut parts = line.split_whitespace();
                    let (Some(rs), Some(gs), Some(bs)) = (parts.next(), parts.next(), parts.next()) else {
                        return Err(SpriteError::PaletteError {
                            message: format!("Malformed JASC-PAL color line '{line}'"),
                        });
                    };
                    let r = rs.parse::<u8>().map_err(|_| SpriteError::PaletteError {
                        message: format!("Invalid R in '{line}'"),
                    })?;
                    let g = gs.parse::<u8>().map_err(|_| SpriteError::PaletteError {
                        message: format!("Invalid G in '{line}'"),
                    })?;
                    let b = bs.parse::<u8>().map_err(|_| SpriteError::PaletteError {
                        message: format!("Invalid B in '{line}'"),
                    })?;
                    colors.push(Rgba::new(r, g, b, 255));
                }
                if colors.is_empty() {
                    return Err(SpriteError::PaletteError {
                        message: "JASC-PAL contained zero colors".into(),
                    });
                }
                Ok(Self::from_colors("Imported PAL", colors))
            }
            PaletteFormat::Hex => {
                let mut colors = Vec::new();
                for line in text.lines() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with("//") {
                        continue;
                    }
                    colors.push(Rgba::from_hex(trimmed)?);
                }
                if colors.is_empty() {
                    return Err(SpriteError::PaletteError {
                        message: "HEX file contained no colors".into(),
                    });
                }
                Ok(Self::from_colors("Imported HEX", colors))
            }
        }
    }
}
