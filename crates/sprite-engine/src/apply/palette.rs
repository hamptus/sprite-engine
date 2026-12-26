//! Palette and color mode operations.
//!
//! Cels always store RGBA. In indexed mode every pixel is a palette color, so palette edits there
//! remap pixels by palette index, like Aseprite does with its index-based images.

use crate::{
    error::{EngineError, ErrorCode},
    ops::{ColorDitherSpec, Op, PaletteSortSpec},
    refs::resolve_color,
    session::{build_palette, ColorModeSpec, CreatedRef, PaletteSpec},
};
use sprite_core::{
    canvas::CanvasBuffer,
    color::Rgba,
    document::{CelData, ColorMode, Document, LayerId},
    palette::{Palette, PaletteSortBy},
};
use std::{collections::HashMap, sync::Arc};

/// Most colors a palette may hold.
const MAX_PALETTE: usize = 256;
/// Most pixels sampled when quantizing (the core quantizer subsamples to this anyway).
const MAX_QUANTIZE_SAMPLES: u64 = 65_536;
/// Strength of ordered dithering, in 0..=255 channel units.
const ORDERED_SPREAD: f32 = 64.0;

pub(super) fn apply(doc: &mut Document, op: &Op, created: &mut Vec<CreatedRef>) -> Result<(), EngineError> {
    apply_op(doc, op, created)?;
    // A locked sprite stays on its palette, so a new palette recolors the art that is there.
    let replaces = matches!(op, Op::SetPalette { .. } | Op::SetPaletteColor { .. } | Op::QuantizePalette { .. });
    if replaces && doc.palette_lock && doc.color_mode == ColorMode::Rgba {
        if let Ok(palette) = opaque_palette(doc) {
            let mut snap = snapper(&palette);
            map_images(doc, |buf| map_pixels(buf, &mut snap));
        }
    }
    Ok(())
}

fn apply_op(doc: &mut Document, op: &Op, created: &mut Vec<CreatedRef>) -> Result<(), EngineError> {
    match op {
        Op::SetPalette { colors, preset } => {
            let mut palette = match (colors, preset) {
                (Some(list), None) => {
                    if list.is_empty() || list.len() > MAX_PALETTE {
                        return Err(EngineError::invalid(format!(
                            "A palette needs 1 to {MAX_PALETTE} colors, got {}",
                            list.len()
                        )));
                    }
                    let colors = list.iter().map(|c| resolve_color(doc, c)).collect::<Result<Vec<_>, _>>()?;
                    Palette::from_colors("Custom", colors)
                }
                (None, Some(name)) => build_palette(&PaletteSpec::Preset(name.clone()))?,
                _ => return Err(EngineError::invalid("set_palette needs exactly one of `colors` or `preset`")),
            };
            if let ColorMode::Indexed { transparent_index } = doc.color_mode {
                ensure_transparent(&mut palette, transparent_index)?;
            }
            replace_palette(doc, palette);
            Ok(())
        }
        Op::SetPaletteColor { index, color } => {
            let index = usize::from(*index);
            if index >= doc.palette.len() {
                return Err(EngineError::invalid(format!(
                    "Palette index {index} is out of range (palette has {} colors); use add_ramp or set_palette to add colors",
                    doc.palette.len()
                )));
            }
            let color = resolve_color(doc, color)?;
            let mut palette = doc.palette.clone();
            palette.set(index, color)?;
            replace_palette(doc, palette);
            Ok(())
        }
        Op::SortPalette { by } => {
            let by = match by {
                PaletteSortSpec::Hue => PaletteSortBy::Hue,
                PaletteSortSpec::Luminance => PaletteSortBy::Luminance,
                PaletteSortSpec::Saturation => PaletteSortBy::Saturation,
            };
            let palette = &mut doc.palette;
            match doc.color_mode {
                ColorMode::Indexed { transparent_index } if (transparent_index as usize) < palette.len() && palette.len() > 1 => {
                    // The transparent entry keeps its index; the rest are sorted around it.
                    let at = transparent_index as usize;
                    let transparent = palette.remove(at)?;
                    palette.sort(by);
                    palette.insert(at.min(palette.len()), transparent)?;
                }
                _ => palette.sort(by),
            }
            // Pixels store colors, so the sprite looks the same.
            Ok(())
        }
        Op::AddRamp { from, to, steps } => {
            let steps = usize::from(*steps);
            if !(2..=MAX_PALETTE).contains(&steps) {
                return Err(EngineError::invalid(format!("steps must be 2..={MAX_PALETTE}, got {steps}")));
            }
            let first = doc.palette.len();
            let (a, b) = (resolve_color(doc, from)?, resolve_color(doc, to)?);
            // A ramp between colors the palette already has would add them a second time.
            let mut fresh: Vec<Rgba> = Vec::new();
            for i in 0..steps {
                let color = a.lerp(b, i as f32 / (steps - 1) as f32);
                if !doc.palette.colors().contains(&color) && !fresh.contains(&color) {
                    fresh.push(color);
                }
            }
            if first + fresh.len() > MAX_PALETTE {
                return Err(EngineError::new(
                    ErrorCode::LimitExceeded,
                    format!(
                        "The palette has {first} colors; adding {} would pass the limit of {MAX_PALETTE}",
                        fresh.len()
                    ),
                )
                .with_details(serde_json::json!({ "what": "palette colors", "limit": MAX_PALETTE, "requested": first + fresh.len() })));
            }
            let count = fresh.len();
            for color in fresh {
                doc.palette.push(color);
            }
            if count > 0 {
                created.push(CreatedRef::PaletteEntries { first, count });
            }
            Ok(())
        }
        Op::QuantizePalette { max_colors } => {
            let indexed = match doc.color_mode {
                ColorMode::Indexed { transparent_index } => Some(transparent_index),
                _ => None,
            };
            let max = usize::from(*max_colors);
            let min = if indexed.is_some() { 3 } else { 2 };
            if !(min..=MAX_PALETTE).contains(&max) {
                return Err(EngineError::invalid(format!(
                    "max_colors must be {min}..={MAX_PALETTE}{}, got {max}",
                    if indexed.is_some() { " in indexed mode (one entry is the transparent color)" } else { "" }
                )));
            }
            let samples = sample_pixels(doc);
            let opaque = if indexed.is_some() { max - 1 } else { max };
            let mut palette = Palette::quantize_from_rgba_samples("Quantized", &samples, opaque);
            if indexed.is_some() {
                palette.insert(0, Rgba::TRANSPARENT)?;
                doc.palette = palette;
                doc.color_mode = ColorMode::Indexed { transparent_index: 0 };
                remap_nearest(doc, ColorDitherSpec::None);
            } else {
                doc.palette = palette;
            }
            Ok(())
        }
        Op::SetColorMode { mode, dither } => {
            if *dither != ColorDitherSpec::None && *mode != ColorModeSpec::Indexed {
                return Err(EngineError::invalid("dither only applies when converting to \"indexed\""));
            }
            match (mode, doc.color_mode) {
                (ColorModeSpec::Rgba, ColorMode::Rgba)
                | (ColorModeSpec::Grayscale, ColorMode::Grayscale)
                | (ColorModeSpec::Indexed, ColorMode::Indexed { .. }) => Ok(()),
                (ColorModeSpec::Rgba, _) => {
                    doc.color_mode = ColorMode::Rgba;
                    Ok(())
                }
                (ColorModeSpec::Grayscale, _) => {
                    map_images(doc, |buf| {
                        let mut out = buf.clone();
                        for px in out.raw_rgba_mut().chunks_exact_mut(4) {
                            if px[3] != 0 {
                                let g = Rgba::new(px[0], px[1], px[2], px[3]).to_grayscale();
                                px.copy_from_slice(&g.to_array());
                            }
                        }
                        (out != *buf).then_some(out)
                    });
                    doc.color_mode = ColorMode::Grayscale;
                    Ok(())
                }
                (ColorModeSpec::Indexed, _) => {
                    if crate::session::palette_unset(doc) {
                        // No palette was chosen, so the sprite's own colors become it.
                        let samples = sample_pixels(doc);
                        if !samples.iter().any(|c| c.a != 0) {
                            return Err(EngineError::invalid("Indexed mode needs a palette and this sprite has no palette or colors yet; run set_palette first"));
                        }
                        doc.palette = Palette::quantize_from_rgba_samples("Sprite colors", &samples, MAX_PALETTE - 1);
                    }
                    let mut palette = doc.palette.clone();
                    ensure_transparent(&mut palette, 0)?;
                    doc.palette = palette;
                    doc.color_mode = ColorMode::Indexed { transparent_index: 0 };
                    remap_nearest(doc, *dither);
                    Ok(())
                }
            }
        }
        Op::SetPaletteLock { locked } => {
            if *locked {
                opaque_palette(doc)?;
            }
            doc.palette_lock = *locked;
            Ok(())
        }
        Op::SnapToPalette { target } => {
            let palette = opaque_palette(doc)?;
            let mut snap = snapper(&palette);
            match target {
                None => map_images(doc, |buf| map_pixels(buf, &mut snap)),
                Some(target) => {
                    let (layer, frame) = super::draw::drawable(doc, target)?;
                    let new = match doc.cel_image_buffer(layer, frame)? {
                        Some(buf) => map_pixels(buf, &mut snap),
                        None => None,
                    };
                    if let Some(new) = new {
                        *doc.ensure_editable_cel_buffer(layer, frame)? = new;
                    }
                }
            }
            Ok(())
        }
        other => Err(EngineError::internal(format!("'{}' is not a palette operation", other.name()))),
    }
}

/// The palette's fully opaque colors, which pixels snap to.
fn opaque_palette(doc: &Document) -> Result<Palette, EngineError> {
    let colors: Vec<Rgba> = doc.palette.colors().iter().copied().filter(|c| c.a == 255).collect();
    if colors.is_empty() {
        return Err(EngineError::invalid("The palette has no opaque colors to snap to; set_palette first"));
    }
    Ok(Palette::from_colors("Opaque", colors))
}

/// A function that maps a pixel to the nearest color of `palette`, keeping its alpha. Results
/// are remembered per color.
fn snapper(palette: &Palette) -> impl FnMut(Rgba) -> Rgba + '_ {
    let mut cache: HashMap<[u8; 3], [u8; 3]> = HashMap::new();
    move |p: Rgba| {
        let c = *cache.entry([p.r, p.g, p.b]).or_insert_with(|| {
            let c = palette.get(palette.nearest_color_index(Rgba::new(p.r, p.g, p.b, 255), None)).unwrap_or(p);
            [c.r, c.g, c.b]
        });
        Rgba::new(c[0], c[1], c[2], p.a)
    }
}

/// What the palette lock did to a batch.
#[derive(Debug, Default)]
pub(crate) struct LockOutcome {
    /// Pixels recolored.
    pub pixels: u64,
    /// The first few recolorings, as `(from, to)` hex colors.
    pub examples: Vec<(String, String)>,
    /// True when indexed mode did the recoloring, not the palette lock.
    pub indexed: bool,
}

/// Indexed mode: every pixel is a palette entry. Pixels the batch left partly transparent or in
/// a color the palette lacks (a color with alpha, a blur, an effect) become fully transparent
/// (alpha under 128) or the nearest opaque palette color.
pub(crate) fn enforce_indexed(before: &Document, after: &mut Document) -> LockOutcome {
    let mut outcome = LockOutcome { indexed: true, ..LockOutcome::default() };
    if !matches!(after.color_mode, ColorMode::Indexed { .. }) {
        return outcome;
    }
    let Ok(palette) = opaque_palette(after) else {
        return outcome;
    };
    let mut snap = snapper(&palette);
    let old: std::collections::HashSet<*const CanvasBuffer> = before
        .layers()
        .iter()
        .flat_map(|l| l.cels.iter())
        .filter_map(|c| match &c.data {
            CelData::Image(a) => Some(Arc::as_ptr(a)),
            _ => None,
        })
        .collect();
    let mut examples: std::collections::BTreeMap<[u8; 4], Rgba> = std::collections::BTreeMap::new();
    let mut pixels = 0u64;
    map_images(after, |buf| {
        if old.contains(&(buf as *const CanvasBuffer)) {
            return None;
        }
        map_pixels(buf, |p| {
            let q = if p.a < 128 {
                Rgba::TRANSPARENT
            } else {
                let c = snap(Rgba::new(p.r, p.g, p.b, 255));
                Rgba::new(c.r, c.g, c.b, 255)
            };
            if q != p {
                pixels += 1;
                if examples.len() < 4 {
                    examples.entry([p.r, p.g, p.b, p.a]).or_insert(q);
                }
            }
            q
        })
    });
    outcome.pixels = pixels;
    let hex = |c: Rgba| if c.a == 0 { "transparent".to_owned() } else { c.to_hex(c.a != 255).to_lowercase() };
    outcome.examples = examples.iter().map(|(from, to)| (hex(Rgba::new(from[0], from[1], from[2], from[3])), hex(*to))).collect();
    outcome
}

/// The palette lock: in RGBA sprites whose lock is on, recolors to the nearest palette color
/// every pixel whose color the batch brought into the sprite. A color the sprite already held
/// (art drawn before the lock was turned on) is left alone wherever the batch moved it.
pub(crate) fn enforce_palette_lock(before: &Document, after: &mut Document) -> LockOutcome {
    let mut outcome = LockOutcome::default();
    if !after.palette_lock || after.color_mode != ColorMode::Rgba {
        return outcome;
    }
    let Ok(palette) = opaque_palette(after) else {
        return outcome;
    };
    let mut snap = snapper(&palette);
    let images = |doc: &Document| -> Vec<Arc<CanvasBuffer>> {
        doc.layers()
            .iter()
            .flat_map(|l| l.cels.iter())
            .filter_map(|c| match &c.data {
                CelData::Image(a) => Some(a.clone()),
                _ => None,
            })
            .collect()
    };
    let old_images = images(before);
    let old: std::collections::HashSet<*const CanvasBuffer> = old_images.iter().map(Arc::as_ptr).collect();

    // Off-palette colors in the cels the batch changed, with what each snaps to.
    let mut fresh: HashMap<[u8; 4], Rgba> = HashMap::new();
    for buf in images(after).iter().filter(|b| !old.contains(&Arc::as_ptr(b))) {
        for px in buf.raw_rgba().chunks_exact(4) {
            if px[3] == 0 || fresh.contains_key(px) {
                continue;
            }
            let p = Rgba::new(px[0], px[1], px[2], px[3]);
            let q = snap(p);
            if q != p {
                fresh.insert([px[0], px[1], px[2], px[3]], q);
            }
        }
    }
    if fresh.is_empty() {
        return outcome;
    }
    // Colors the sprite held before the batch are not new, so they stay.
    let mut seen: std::collections::HashSet<*const CanvasBuffer> = std::collections::HashSet::new();
    'scan: for buf in old_images.iter().filter(|b| seen.insert(Arc::as_ptr(b))) {
        for px in buf.raw_rgba().chunks_exact(4) {
            if px[3] != 0 && fresh.remove(px).is_some() && fresh.is_empty() {
                break 'scan;
            }
        }
    }
    if fresh.is_empty() {
        return outcome;
    }
    let mut examples: Vec<(&[u8; 4], &Rgba)> = fresh.iter().collect();
    examples.sort_by_key(|(from, _)| **from);
    outcome.examples = examples
        .iter()
        .take(4)
        .map(|(from, to)| (Rgba::new(from[0], from[1], from[2], from[3]).to_hex(from[3] != 255).to_lowercase(), to.to_hex(to.a != 255).to_lowercase()))
        .collect();

    let mut done: HashMap<*const CanvasBuffer, Option<Arc<CanvasBuffer>>> = HashMap::new();
    // Replaced buffers stay alive until the end so their addresses cannot be reused as keys.
    let mut kept: Vec<Arc<CanvasBuffer>> = Vec::new();
    let layers: Vec<LayerId> = after.layers().iter().map(|l| l.id).collect();
    for id in layers {
        let Some(layer) = after.layer_mut(id) else { continue };
        for cel in layer.cels.iter_mut() {
            let CelData::Image(buf) = &mut cel.data else { continue };
            let key = Arc::as_ptr(buf);
            if old.contains(&key) {
                continue;
            }
            if let Some(result) = done.get(&key) {
                if let Some(new) = result {
                    *buf = new.clone();
                }
                continue;
            }
            let mut out: Option<CanvasBuffer> = None;
            for (i, px) in buf.raw_rgba().chunks_exact(4).enumerate() {
                if px[3] == 0 {
                    continue;
                }
                if let Some(q) = fresh.get(px) {
                    outcome.pixels += 1;
                    out.get_or_insert_with(|| (**buf).clone()).raw_rgba_mut()[i * 4..i * 4 + 4].copy_from_slice(&q.to_array());
                }
            }
            let new = out.map(Arc::new);
            done.insert(key, new.clone());
            if let Some(new) = new {
                kept.push(std::mem::replace(buf, new));
            }
        }
    }
    outcome
}

/// In indexed mode the transparent index must hold a transparent color: when index 0 is opaque,
/// a transparent entry is put in front (as `create` does).
fn ensure_transparent(palette: &mut Palette, transparent_index: u8) -> Result<(), EngineError> {
    if transparent_index != 0 || palette.get(0).is_none_or(|c| c.a == 0) {
        return Ok(());
    }
    if palette.len() >= MAX_PALETTE {
        return Err(EngineError::invalid(
            "Indexed palettes need a transparent color at index 0; use at most 255 colors or make the first one \"transparent\"",
        ));
    }
    palette.insert(0, Rgba::TRANSPARENT)?;
    Ok(())
}

/// Installs a new palette. In indexed mode each pixel keeps its palette index and takes the new
/// color there (the nearest new color when the index no longer exists).
fn replace_palette(doc: &mut Document, palette: Palette) {
    let old = std::mem::replace(&mut doc.palette, palette);
    let ColorMode::Indexed { transparent_index } = doc.color_mode else {
        return;
    };
    let new = doc.palette.clone();
    let skip = Some(transparent_index as usize);
    let mut cache: HashMap<[u8; 3], [u8; 3]> = HashMap::new();
    map_images(doc, |buf| {
        map_pixels(buf, |p| {
            let rgb = *cache.entry([p.r, p.g, p.b]).or_insert_with(|| {
                let idx = old.nearest_color_index(Rgba::new(p.r, p.g, p.b, 255), skip);
                let c = match new.get(idx) {
                    Some(c) => c,
                    None => new.nearest_opaque_color(Rgba::new(p.r, p.g, p.b, 255)),
                };
                [c.r, c.g, c.b]
            });
            Rgba::new(rgb[0], rgb[1], rgb[2], p.a)
        })
    });
}

/// Maps every pixel to the nearest color of the (indexed) palette, optionally dithered.
fn remap_nearest(doc: &mut Document, dither: ColorDitherSpec) {
    let palette = doc.palette.clone();
    let skip = match doc.color_mode {
        ColorMode::Indexed { transparent_index } => Some(transparent_index as usize),
        _ => None,
    };
    let mut cache: HashMap<[u8; 3], [u8; 3]> = HashMap::new();
    let mut nearest = move |r: u8, g: u8, b: u8| -> [u8; 3] {
        *cache.entry([r, g, b]).or_insert_with(|| {
            let c = palette.get(palette.nearest_color_index(Rgba::new(r, g, b, 255), skip)).unwrap_or(Rgba::BLACK);
            [c.r, c.g, c.b]
        })
    };
    map_images(doc, |buf| match dither {
        ColorDitherSpec::None => map_pixels(buf, |p| {
            let c = nearest(p.r, p.g, p.b);
            Rgba::new(c[0], c[1], c[2], p.a)
        }),
        ColorDitherSpec::Ordered => {
            let mut out = buf.clone();
            let w = buf.width() as usize;
            for (i, px) in out.raw_rgba_mut().chunks_exact_mut(4).enumerate() {
                if px[3] == 0 {
                    continue;
                }
                let (x, y) = (i % w, i / w);
                let t = ((bayer8(x, y) as f32 + 0.5) / 64.0 - 0.5) * ORDERED_SPREAD;
                let ch = |v: u8| (v as f32 + t).round().clamp(0.0, 255.0) as u8;
                let c = nearest(ch(px[0]), ch(px[1]), ch(px[2]));
                px[..3].copy_from_slice(&c);
            }
            (out != *buf).then_some(out)
        }
        ColorDitherSpec::FloydSteinberg => {
            let mut out = buf.clone();
            let (w, h) = (buf.width() as usize, buf.height() as usize);
            let mut cur = vec![[0f32; 3]; w + 2];
            let mut next = vec![[0f32; 3]; w + 2];
            let raw = out.raw_rgba_mut();
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 4;
                    if raw[i + 3] == 0 {
                        continue;
                    }
                    let want: [f32; 3] = std::array::from_fn(|c| (raw[i + c] as f32 + cur[x + 1][c]).clamp(0.0, 255.0));
                    let got = nearest(want[0].round() as u8, want[1].round() as u8, want[2].round() as u8);
                    for c in 0..3 {
                        let err = want[c] - got[c] as f32;
                        cur[x + 2][c] += err * 7.0 / 16.0;
                        next[x][c] += err * 3.0 / 16.0;
                        next[x + 1][c] += err * 5.0 / 16.0;
                        next[x + 2][c] += err / 16.0;
                    }
                    raw[i..i + 3].copy_from_slice(&got);
                }
                std::mem::swap(&mut cur, &mut next);
                next.iter_mut().for_each(|e| *e = [0.0; 3]);
            }
            (out != *buf).then_some(out)
        }
    });
}

/// The 8x8 Bayer threshold matrix, values 0..64.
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

fn bayer8(x: usize, y: usize) -> u8 {
    BAYER8[y % 8][x % 8]
}

/// A copy of `buf` with `f` applied to every non-transparent pixel, or `None` when nothing
/// changes (so unchanged cels stay shared).
fn map_pixels(buf: &CanvasBuffer, mut f: impl FnMut(Rgba) -> Rgba) -> Option<CanvasBuffer> {
    let mut out: Option<CanvasBuffer> = None;
    for (i, px) in buf.raw_rgba().chunks_exact(4).enumerate() {
        if px[3] == 0 {
            continue;
        }
        let p = Rgba::new(px[0], px[1], px[2], px[3]);
        let q = f(p);
        if q != p {
            let o = out.get_or_insert_with(|| buf.clone());
            o.raw_rgba_mut()[i * 4..i * 4 + 4].copy_from_slice(&q.to_array());
        }
    }
    out
}

/// Replaces every image cel and tileset tile with `f(image)` when it returns a new image. Images
/// shared by several cels are converted once and stay shared.
fn map_images(doc: &mut Document, mut f: impl FnMut(&CanvasBuffer) -> Option<CanvasBuffer>) {
    // Keyed by the old image's address; the old `Arc` is kept so the address cannot be reused.
    type Entry = (Arc<CanvasBuffer>, Option<Arc<CanvasBuffer>>);
    let mut cache: HashMap<*const CanvasBuffer, Entry> = HashMap::new();
    let mut convert = |a: &Arc<CanvasBuffer>| -> Option<Arc<CanvasBuffer>> {
        cache.entry(Arc::as_ptr(a)).or_insert_with(|| (a.clone(), f(a).map(Arc::new))).1.clone()
    };
    let layers: Vec<LayerId> = doc.layers().iter().map(|l| l.id).collect();
    for id in layers {
        if let Some(layer) = doc.layer_mut(id) {
            for cel in &mut layer.cels {
                if let CelData::Image(a) = &mut cel.data {
                    if let Some(new) = convert(a) {
                        *a = new;
                    }
                }
            }
        }
    }
    let tilesets: Vec<u32> = doc.tilesets().iter().map(|t| t.id).collect();
    for id in tilesets {
        if let Some(ts) = doc.tileset_mut(id) {
            for tile in &mut ts.tiles {
                if let Some(new) = convert(tile) {
                    *tile = new;
                }
            }
        }
    }
}

/// Up to `MAX_QUANTIZE_SAMPLES` evenly spaced opaque pixels (alpha 16 or more) from every image.
fn sample_pixels(doc: &Document) -> Vec<Rgba> {
    let mut images: Vec<&CanvasBuffer> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for layer in doc.layers() {
        for cel in &layer.cels {
            if let CelData::Image(a) = &cel.data {
                if seen.insert(Arc::as_ptr(a)) {
                    images.push(a);
                }
            }
        }
    }
    let opaque = |b: &CanvasBuffer| b.raw_rgba().chunks_exact(4).filter(|p| p[3] >= 16).count() as u64;
    let total: u64 = images.iter().map(|b| opaque(b)).sum();
    let step = total.div_ceil(MAX_QUANTIZE_SAMPLES).max(1);
    let mut out = Vec::with_capacity(total.min(MAX_QUANTIZE_SAMPLES) as usize);
    let mut n = 0u64;
    for b in images {
        for p in b.raw_rgba().chunks_exact(4).filter(|p| p[3] >= 16) {
            if n.is_multiple_of(step) {
                out.push(Rgba::new(p[0], p[1], p[2], 255));
            }
            n += 1;
        }
    }
    out
}
