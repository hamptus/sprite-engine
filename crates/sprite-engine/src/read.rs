//! Reading a sprite back: its structure, its palette, and pixels as a text grid in the same
//! format `pixels_grid` writes, so a read region can be written back unchanged.

use crate::{
    error::{EngineError, ErrorCode},
    ops::Bounds,
    refs::{resolve_frame, resolve_layer, CelRef},
    session::{Session, SpriteSummary},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sprite_core::{
    color::Rgba,
    document::{ColorMode, Document, LayerKind},
};
use std::collections::{BTreeMap, HashMap};

/// Largest region width and height a read returns.
pub const MAX_READ_DIM: u32 = 64;

/// Legend characters, assigned in this order to colors as they are first seen.
pub const LEGEND_CHARS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

/// A part of the sprite to return.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReadInclude {
    /// The sprite summary: size, color mode, frames, layers, tags, selection.
    Structure,
    /// The palette as `#rrggbb` colors (`#rrggbbaa` when not opaque), plus the transparent index in indexed mode.
    Palette,
    /// Pixels of one region, as described by `pixels`.
    Pixels,
    /// Checks of the sprite as it renders: colors outside the palette, colors that look the
    /// same, isolated pixels, partly transparent pixels, with advice for each.
    Lint,
    /// The undo history: step labels, the cursor, and whether undo and redo are possible. The
    /// service fills this in from the history it stores; the engine keeps no history and returns
    /// none.
    History,
}

/// Which pixels to read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PixelsRequest {
    /// The layer and frame to read. With `composite: true` only the frame is used.
    pub target: CelRef,
    /// Region in canvas pixels, at most 64x64 and inside the canvas. Defaults to the whole sprite
    /// when it is at most 64x64; larger sprites need a region.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<Bounds>,
    /// Read the flattened frame (visible layers, as exported) instead of one layer's cel.
    /// Defaults to false.
    #[serde(default)]
    pub composite: bool,
}

/// What to read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadRequest {
    /// Parts to return: `"structure"`, `"palette"`, `"pixels"`, `"lint"`, `"history"`. Defaults to
    /// `["structure"]`.
    /// Pixels are also returned whenever `pixels` is given.
    #[serde(default = "default_include")]
    pub include: Vec<ReadInclude>,
    /// The pixel region to read. Required when `include` has `"pixels"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixels: Option<PixelsRequest>,
}

fn default_include() -> Vec<ReadInclude> {
    vec![ReadInclude::Structure]
}

/// A region of pixels. With at most 62 distinct colors, `rows` holds one string per row with
/// `.` for fully transparent pixels and `legend` maps every other character to its color; this
/// is exactly the `pixels_grid` input format. Note that `pixels_grid` treats `.` as "leave
/// unchanged", so writing these rows back onto a layer that is not blank keeps whatever is under
/// the `.` cells. With more colors, `hex_rows` holds every pixel as
/// `#rrggbbaa` (`#00000000` when transparent) and `legend` is empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PixelGrid {
    /// Canvas x of the first column.
    pub x: u32,
    /// Canvas y of the first row.
    pub y: u32,
    /// Region width.
    pub w: u32,
    /// Region height.
    pub h: u32,
    /// Rows of legend characters, top to bottom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<String>>,
    /// Rows of `#rrggbb` colors (`#rrggbbaa` when not opaque), used instead of `rows` when the region has over 62 colors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hex_rows: Option<Vec<Vec<String>>>,
    /// Character to `#rrggbb` color (`#rrggbbaa` when not opaque), assigned from `a-z`, `A-Z`, `0-9` in first-seen order
    /// (row by row, left to right).
    #[serde(default)]
    pub legend: BTreeMap<char, String>,
}

/// The parts of the sprite that were asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReadResult {
    /// Sprite summary, when `"structure"` was included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<SpriteSummary>,
    /// Palette colors as `#rrggbb` (`#rrggbbaa` when not opaque), by index, when `"palette"` was included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<Vec<String>>,
    /// In indexed mode, the palette index that means transparent (with `"palette"`). When a
    /// sprite was created with an opaque first color, a transparent entry was put at index 0 and
    /// the given colors start at index 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transparent_index: Option<u8>,
    /// The pixel region, when pixels were asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixels: Option<PixelGrid>,
    /// Checks of the sprite, when `"lint"` was included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lint: Option<crate::lint::LintReport>,
    /// The undo history, when `"history"` was included (added by the service).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<HistoryListing>,
}

/// A sprite's undo history, oldest step first. At most 100 steps are kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryListing {
    /// The label of every stored step, oldest first: the `label` given to `apply_ops`, or one made
    /// from the operation names, such as `"add_layer + 2 more"`.
    pub labels: Vec<String>,
    /// How many of `labels` are applied. `labels[cursor - 1]` is the step `undo` would undo, and
    /// `labels[cursor]` (when present) the step `redo` would redo.
    pub cursor: usize,
    /// True when `undo` would undo a step.
    pub can_undo: bool,
    /// True when `redo` would redo a step.
    pub can_redo: bool,
}

/// `#rrggbb` in lower case, or `#rrggbbaa` when the color is not opaque: the form the sprite
/// summary, edit reports, and lint use, so colors compare as text.
pub fn hex_rgba(c: Rgba) -> String {
    c.to_hex(c.a != 255).to_lowercase()
}

/// The transparent palette index in indexed mode.
pub(crate) fn transparent_index(doc: &Document) -> Option<u8> {
    match doc.color_mode {
        ColorMode::Indexed { transparent_index } => Some(transparent_index),
        _ => None,
    }
}

pub(crate) fn read(session: &Session, req: &ReadRequest) -> Result<ReadResult, EngineError> {
    let doc = session.document();
    let wants = |part: ReadInclude| req.include.contains(&part);
    let pixels = match (&req.pixels, wants(ReadInclude::Pixels)) {
        (Some(spec), _) => Some(read_pixels(doc, spec)?),
        (None, true) => {
            return Err(EngineError::invalid(
                "include has \"pixels\" but no pixels request was given; add { \"pixels\": { \"target\": { \"layer\": ... } } }",
            ))
        }
        (None, false) => None,
    };
    let with_palette = wants(ReadInclude::Palette);
    Ok(ReadResult {
        summary: wants(ReadInclude::Structure).then(|| session.summary()),
        palette: with_palette.then(|| doc.palette.colors().iter().map(|&c| hex_rgba(c)).collect()),
        transparent_index: if with_palette { transparent_index(doc) } else { None },
        pixels,
        lint: wants(ReadInclude::Lint).then(|| crate::lint::lint(doc)),
        history: None,
    })
}

fn read_pixels(doc: &Document, spec: &PixelsRequest) -> Result<PixelGrid, EngineError> {
    let frame = resolve_frame(doc, spec.target.frame)?;
    let (width, height) = (doc.width(), doc.height());
    let region = match spec.region {
        Some(r) => r,
        None if width <= MAX_READ_DIM && height <= MAX_READ_DIM => Bounds { x: 0, y: 0, w: width, h: height },
        None => {
            return Err(EngineError::new(
                ErrorCode::LimitExceeded,
                format!(
                    "The sprite is {width}x{height}; pass a region of at most {MAX_READ_DIM}x{MAX_READ_DIM} pixels, such as {{ \"x\": 0, \"y\": 0, \"w\": {}, \"h\": {} }}",
                    width.min(MAX_READ_DIM),
                    height.min(MAX_READ_DIM)
                ),
            )
            .with_details(serde_json::json!({ "what": "read region", "limit": MAX_READ_DIM, "requested": width.max(height) })))
        }
    };
    if region.w == 0 || region.h == 0 {
        return Err(EngineError::invalid("region w and h must be at least 1"));
    }
    if region.w > MAX_READ_DIM || region.h > MAX_READ_DIM {
        return Err(EngineError::new(
            ErrorCode::LimitExceeded,
            format!(
                "A read region is at most {MAX_READ_DIM}x{MAX_READ_DIM} pixels, got {}x{}; read larger areas in pieces",
                region.w, region.h
            ),
        )
        .with_details(serde_json::json!({ "what": "read region", "limit": MAX_READ_DIM, "requested": region.w.max(region.h) })));
    }
    let (x0, y0) = (region.x as i64, region.y as i64);
    if x0 < 0 || y0 < 0 || x0 + region.w as i64 > width as i64 || y0 + region.h as i64 > height as i64 {
        return Err(EngineError::invalid(format!(
            "Region {}x{} at ({}, {}) is not inside the {width}x{height} canvas",
            region.w, region.h, region.x, region.y
        )));
    }
    let (x0, y0) = (region.x, region.y);

    let colors: Vec<Rgba> = if spec.composite {
        let canvas = doc.composite_frame(frame, false);
        collect(region, |x, y| canvas.get_pixel(x, y))
    } else {
        let id = resolve_layer(doc, &spec.target.layer)?;
        let layer = doc.layer(id).ok_or_else(|| EngineError::internal("resolved layer vanished"))?;
        if layer.kind != LayerKind::Image {
            return Err(EngineError::new(
                ErrorCode::IncompatibleLayer,
                format!("Layer '{}' is not an image layer; read an image layer or use composite: true", layer.name),
            ));
        }
        let (ox, oy) = doc.cel(id, frame).map_or((0, 0), |c| (c.x, c.y));
        match doc.cel_image_buffer(id, frame)? {
            Some(buf) => collect(region, |x, y| buf.get_pixel(x.saturating_sub(ox), y.saturating_sub(oy))),
            None => collect(region, |_, _| Rgba::TRANSPARENT),
        }
    };

    let mut order: HashMap<Rgba, usize> = HashMap::new();
    let mut distinct = Vec::new();
    for &c in colors.iter().filter(|c| c.a != 0) {
        order.entry(c).or_insert_with(|| {
            distinct.push(c);
            distinct.len() - 1
        });
    }
    let w = region.w as usize;
    let mut grid = PixelGrid {
        x: x0 as u32,
        y: y0 as u32,
        w: region.w,
        h: region.h,
        rows: None,
        hex_rows: None,
        legend: BTreeMap::new(),
    };
    let chars: Vec<char> = LEGEND_CHARS.chars().collect();
    if distinct.len() <= chars.len() {
        grid.legend = distinct.iter().enumerate().map(|(i, &c)| (chars[i], hex_rgba(c))).collect();
        grid.rows = Some(
            colors
                .chunks(w)
                .map(|row| row.iter().map(|c| if c.a == 0 { '.' } else { chars[order[c]] }).collect())
                .collect(),
        );
    } else {
        grid.hex_rows = Some(
            colors
                .chunks(w)
                .map(|row| row.iter().map(|&c| hex_rgba(if c.a == 0 { Rgba::TRANSPARENT } else { c })).collect())
                .collect(),
        );
    }
    Ok(grid)
}

/// Pixels of `region` in row-major order, from a canvas-space reader.
fn collect(region: Bounds, pixel: impl Fn(i32, i32) -> Rgba) -> Vec<Rgba> {
    let mut out = Vec::with_capacity(region.w as usize * region.h as usize);
    for y in region.y..region.y + region.h as i32 {
        for x in region.x..region.x + region.w as i32 {
            out.push(pixel(x, y));
        }
    }
    out
}
