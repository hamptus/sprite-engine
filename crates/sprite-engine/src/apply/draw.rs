//! Drawing operations: pixels, text grids, shapes, fills, gradients, and erasing.
//!
//! Coordinates are canvas pixels, clamped to `-COORD_LIMIT..=COORD_LIMIT` before any arithmetic
//! so nothing can overflow (including on 32-bit wasm). Shapes are generated only inside the
//! area that can reach the cel (the cel buffer, its symmetry mirror, and the brush reach), so a
//! huge shape costs canvas-sized work; what remains is capped by `MAX_SHAPE_PIXELS`.

use crate::{
    error::{EngineError, ErrorCode},
    ops::{
        BrushShapeSpec, BrushSpec, DitherSpec, FillSample, FontSpec, GradientKindSpec, GridMode, InkSpec, Op, Point,
        ShadeDirection, SymmetrySpec, TiledSpec,
    },
    refs::{resolve_color, resolve_frame, resolve_layer, ColorRef, Target},
};
use sprite_core::{
    canvas::CanvasBuffer,
    color::Rgba,
    document::{CelData, Document, LayerId, LayerKind, SymmetryConfig, TiledMode},
    selection::SelectionMask,
    tools::{
        apply_dabs, apply_flood_fill, apply_gradient, bresenham_line, cubic_bezier_points, ellipse_points_in,
        polygon_points_in, quadratic_bezier_points, rect_points, Brush, BrushShape, ClipRect, DitherMatrix,
        FloodFillOptions, GradientKind, GradientOptions, InkMode, StrokeParams,
    },
};
use std::collections::BTreeMap;

/// Every input coordinate is clamped to this magnitude first.
const COORD_LIMIT: i32 = 4096;
/// Longest line or curve, in pixels.
const MAX_LINE_POINTS: usize = 8192;
/// Most points in one `pixels` or `erase` operation.
const MAX_POINTS: usize = 65_536;
/// Most polygon vertices.
const MAX_POLYGON_VERTICES: usize = 1024;
/// Most rows, and characters per row, in a `pixels_grid`.
const MAX_GRID_SIDE: usize = 2048;
/// Most pixels a filled shape (or an ellipse outline scan) may visit after clipping.
const MAX_SHAPE_PIXELS: u64 = 2_097_152;
/// Largest brush diameter.
const MAX_BRUSH_SIZE: u8 = 64;
/// Most colors in a shading ramp.
const MAX_RAMP_COLORS: usize = 256;
/// Most pixel writes one operation may attempt: points x brush footprint x symmetry images.
const MAX_DAB_WORK: u64 = 32 * 1024 * 1024;
/// Most canvas-window cells used to de-duplicate a polygon outline in a bitmap; larger windows
/// (possible only with diagonal document symmetry) fall back to sorting the capped point list.
const MAX_OUTLINE_BITMAP: u64 = 8 * 1024 * 1024;

/// Applies one drawing operation. `selection`, when present and not empty, masks every
/// operation (the gradient included, whatever `selection_only` says).
pub(super) fn apply(doc: &mut Document, op: &Op, selection: Option<&SelectionMask>) -> Result<(), EngineError> {
    let selection = selection.filter(|m| !m.is_empty());
    if let Some(target) = op.target() {
        settle_cel_offset(doc, target);
    }
    match op {
        Op::Pixels {
            target,
            points,
            color,
            brush,
            ink,
            symmetry,
            tiled,
        } => {
            check_count("points", points.len(), MAX_POINTS)?;
            let stroke = Stroke::new(doc, target, Some(color), *brush, ink.as_ref(), symmetry.as_ref(), *tiled)?;
            let pts: Vec<(i32, i32)> = points.iter().map(|p| clamp(*p)).filter(|&p| in_clip(stroke.clip, p)).collect();
            stroke.draw(doc, &pts, selection)
        }
        Op::PixelsGrid {
            target,
            x,
            y,
            center_x,
            rows,
            legend,
            mode,
            flip_x,
            brush,
            ink,
            symmetry,
            tiled,
        } => {
            let grid_w = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
            let start_x = match center_x {
                Some(cx) if cx.is_finite() => {
                    if grid_w == 0 {
                        cx.round() as i32
                    } else {
                        (cx - (grid_w as f32 - 1.0) / 2.0).round() as i32
                    }
                }
                Some(_) => {
                    return Err(EngineError::invalid("pixels_grid center_x must be a finite number"))
                }
                None => *x,
            };
            let (groups, blanks) = grid_points(rows, legend, start_x, *y, *mode == GridMode::Replace, *flip_x)?;
            let base = Stroke::new(doc, target, None, *brush, ink.as_ref(), symmetry.as_ref(), *tiled)?;
            // The budget covers the whole grid, not each color separately.
            base.check_work(groups.values().map(Vec::len).sum::<usize>() + blanks.len())?;
            if *mode == GridMode::ReplaceCel {
                let (layer, frame) = drawable(doc, target)?;
                if let Some(sel) = selection {
                    if let Some(buf) = doc.cel_image_buffer(layer, frame)? {
                        let (w, h) = (buf.width() as i32, buf.height() as i32);
                        let buf = doc.ensure_editable_cel_buffer(layer, frame)?;
                        for py in 0..h {
                            for px in 0..w {
                                if sel.contains(px, py) {
                                    buf.set_pixel(px, py, Rgba::TRANSPARENT);
                                }
                            }
                        }
                    }
                } else {
                    doc.clear_cel(layer, frame)?;
                }
            }
            if !blanks.is_empty() {
                // Replace mode: the empty cells erase, with a plain 1 px eraser.
                let mut eraser = Stroke::new(doc, target, None, None, None, symmetry.as_ref(), *tiled)?;
                eraser.params.ink = InkMode::Eraser;
                let pts: Vec<(i32, i32)> = blanks.into_iter().filter(|&p| in_clip(eraser.clip, p)).collect();
                eraser.draw(doc, &pts, selection)?;
            }
            for (ch, pts) in groups {
                let color = resolve_color(doc, &legend[&ch])?;
                let mut stroke = base.clone();
                stroke.params.primary = color;
                let pts: Vec<(i32, i32)> = pts.into_iter().filter(|&p| in_clip(stroke.clip, p)).collect();
                stroke.draw(doc, &pts, selection)?;
            }
            Ok(())
        }
        Op::Line {
            target,
            from,
            to,
            color,
            brush,
            ink,
            symmetry,
            tiled,
        } => {
            let stroke = Stroke::new(doc, target, Some(color), *brush, ink.as_ref(), symmetry.as_ref(), *tiled)?;
            let pts = line_points(clamp(*from), clamp(*to))?;
            stroke.draw(doc, &stroke.clipped(pts), selection)
        }
        Op::Rect {
            target,
            from,
            to,
            color,
            filled,
            brush,
            ink,
            symmetry,
            tiled,
        } => {
            let stroke = Stroke::new(doc, target, Some(color), *brush, ink.as_ref(), symmetry.as_ref(), *tiled)?;
            let pts = stroke.rect(doc, clamp(*from), clamp(*to), *filled)?;
            stroke.draw(doc, &pts, selection)
        }
        Op::Ellipse {
            target,
            from,
            to,
            color,
            filled,
            brush,
            ink,
            symmetry,
            tiled,
        } => {
            let stroke = Stroke::new(doc, target, Some(color), *brush, ink.as_ref(), symmetry.as_ref(), *tiled)?;
            let (a, b) = (clamp(*from), clamp(*to));
            let bbox = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
            check_area("ellipse", intersect(bbox, stroke.clip))?;
            let pts = ellipse_points_in(a.0, a.1, b.0, b.1, *filled, stroke.clip);
            stroke.draw(doc, &pts, selection)
        }
        Op::Polygon {
            target,
            points,
            color,
            filled,
            brush,
            ink,
            symmetry,
            tiled,
        } => {
            if points.is_empty() {
                return Err(EngineError::invalid("polygon needs at least one point"));
            }
            check_count("polygon vertices", points.len(), MAX_POLYGON_VERTICES)?;
            let stroke = Stroke::new(doc, target, Some(color), *brush, ink.as_ref(), symmetry.as_ref(), *tiled)?;
            let vertices: Vec<(i32, i32)> = points.iter().map(|p| clamp(*p)).collect();
            let pts = if *filled {
                check_area("polygon", intersect(bounds(&vertices), stroke.clip))?;
                polygon_points_in(&vertices, stroke.clip)
            } else {
                stroke.outline(doc, &vertices)?
            };
            stroke.draw(doc, &pts, selection)
        }
        Op::Curve {
            target,
            from,
            to,
            control,
            color,
            brush,
            ink,
            symmetry,
            tiled,
        } => {
            let (a, b) = (clamp(*from), clamp(*to));
            let pts = match control.as_slice() {
                [c] => quadratic_bezier_points(a, clamp(*c), b),
                [c1, c2] => cubic_bezier_points(a, clamp(*c1), clamp(*c2), b),
                _ => {
                    return Err(EngineError::invalid(format!(
                        "curve needs one control point (quadratic) or two (cubic), got {}",
                        control.len()
                    )))
                }
            };
            check_count("curve points", pts.len(), MAX_LINE_POINTS)?;
            let stroke = Stroke::new(doc, target, Some(color), *brush, ink.as_ref(), symmetry.as_ref(), *tiled)?;
            stroke.draw(doc, &stroke.clipped(pts), selection)
        }
        Op::Ribbon {
            target,
            nodes,
            color,
            ink,
            symmetry,
            tiled,
        } => {
            if nodes.len() < 2 {
                return Err(EngineError::invalid("ribbon needs at least 2 nodes [x, y, radius]"));
            }
            check_count("ribbon nodes", nodes.len(), MAX_POLYGON_VERTICES)?;
            let stroke = Stroke::new(doc, target, Some(color), None, ink.as_ref(), symmetry.as_ref(), *tiled)?;
            let mut filled = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for pair in nodes.windows(2) {
                let (x0, y0, r0) = (pair[0][0], pair[0][1], pair[0][2]);
                let (x1, y1, r1) = (pair[1][0], pair[1][1], pair[1][2]);
                if !x0.is_finite() || !y0.is_finite() || !r0.is_finite()
                    || !x1.is_finite() || !y1.is_finite() || !r1.is_finite()
                {
                    return Err(EngineError::invalid("ribbon node coordinates and radius must be finite numbers"));
                }
                if !(0.0..=32.0).contains(&r0) || !(0.0..=32.0).contains(&r1) {
                    return Err(EngineError::invalid("ribbon node radius must be 0.0..=32.0"));
                }
                let dist = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
                let steps = (dist.ceil() as usize * 2).max(1).min(MAX_LINE_POINTS);
                for s in 0..=steps {
                    let t = s as f32 / steps as f32;
                    let cx = x0 + (x1 - x0) * t;
                    let cy = y0 + (y1 - y0) * t;
                    let r = r0 + (r1 - r0) * t;
                    let ri = r.ceil() as i32;
                    let r_sq = (r + 0.01) * (r + 0.01);
                    let (ix0, iy0) = (cx.floor() as i32, cy.floor() as i32);
                    for dy in -ri..=ri {
                        for dx in -ri..=ri {
                            let (px, py) = (ix0 + dx, iy0 + dy);
                            if !in_clip(stroke.clip, (px, py)) {
                                continue;
                            }
                            let dist_sq = (px as f32 - cx).powi(2) + (py as f32 - cy).powi(2);
                            if dist_sq <= r_sq && seen.insert((px, py)) {
                                filled.push((px, py));
                                if filled.len() as u64 > MAX_SHAPE_PIXELS {
                                    return Err(limit_error("ribbon pixels", MAX_SHAPE_PIXELS, filled.len() as u64));
                                }
                            }
                        }
                    }
                }
            }
            stroke.draw(doc, &filled, selection)
        }
        Op::Fill {
            target,
            at,
            color,
            contiguous,
            tolerance,
            sample,
        } => {
            let (layer, frame) = drawable(doc, target)?;
            let color = resolve_color(doc, color)?;
            let (x, y) = clamp(*at);
            let opts = FloodFillOptions {
                tolerance: *tolerance,
                contiguous: *contiguous,
                eight_connected: false,
                sample_all_layers: *sample == FillSample::Composite,
                stop_at_grid: false,
            };
            Ok(apply_flood_fill(doc, layer, frame, x, y, color, &opts, selection)?)
        }
        Op::Gradient {
            target,
            from,
            to,
            colors,
            kind,
            dither,
            selection_only,
            overwrite,
        } => {
            let (layer, frame) = drawable(doc, target)?;
            if *selection_only && selection.is_none() {
                return Err(EngineError::new(
                    ErrorCode::NoSelection,
                    "gradient has selection_only: true but nothing is selected; select an area first or set selection_only to false",
                ));
            }
            if selection.is_none() && !*overwrite {
                let existing = doc
                    .cel_image_buffer(layer, frame)?
                    .map_or(0, |b| b.raw_rgba().chunks_exact(4).filter(|p| p[3] != 0).count());
                if existing > 0 {
                    let name = doc.layer(layer).map(|l| l.name.clone()).unwrap_or_default();
                    return Err(EngineError::invalid(format!(
                        "gradient would replace the {existing} pixels already on layer '{name}' frame {frame}, because nothing is selected and a gradient fills the whole cel. Draw it on its own layer (add_layer with index 0 puts one at the bottom), select the area to fill first, or pass overwrite: true"
                    ))
                    .with_details(serde_json::json!({ "existing_pixels": existing })));
                }
            }
            let mask = selection;
            let opts = GradientOptions {
                kind: match kind {
                    GradientKindSpec::Linear => GradientKind::Linear,
                    GradientKindSpec::Radial => GradientKind::Radial,
                },
                dither: match dither {
                    DitherSpec::None => DitherMatrix::None,
                    DitherSpec::Bayer2 => DitherMatrix::Bayer2x2,
                    DitherSpec::Bayer4 => DitherMatrix::Bayer4x4,
                    DitherSpec::Bayer8 => DitherMatrix::Bayer8x8,
                    DitherSpec::Checker => DitherMatrix::Checkerboard,
                },
                start: clamp(*from),
                end: clamp(*to),
                primary: resolve_color(doc, &colors[0])?,
                secondary: resolve_color(doc, &colors[1])?,
            };
            Ok(apply_gradient(doc, layer, frame, &opts, mask)?)
        }
        Op::Erase {
            target,
            points,
            rect,
            brush,
            symmetry,
            tiled,
        } => {
            let mut stroke = Stroke::new(doc, target, None, *brush, None, symmetry.as_ref(), *tiled)?;
            stroke.params.ink = InkMode::Eraser;
            let pts = match (points, rect) {
                (Some(points), None) => {
                    check_count("points", points.len(), MAX_POINTS)?;
                    points.iter().map(|p| clamp(*p)).filter(|&p| in_clip(stroke.clip, p)).collect()
                }
                (None, Some(area)) => {
                    let (from, to) = area.corners();
                    stroke.rect(doc, clamp(from), clamp(to), true)?
                }
                _ => return Err(EngineError::invalid("erase needs exactly one of `points` or `rect`")),
            };
            stroke.draw(doc, &pts, selection)
        }
        Op::Text {
            target,
            x,
            y,
            text,
            color,
            font,
            spacing,
        } => {
            let stroke = Stroke::new(doc, target, Some(color), None, None, None, Some(TiledSpec::None))?;
            let pts = text_points(text, *font, clamp([*x, *y]), spacing.unwrap_or(1))?;
            stroke.draw(doc, &stroke.clipped(pts), selection)
        }
        other => Err(EngineError::internal(format!("'{}' is not a drawing operation", other.name()))),
    }
}

/// Folds a cel's offset into its pixels so the whole canvas can be drawn on.
///
/// A cel moved by `set_cel` keeps a canvas-sized image at an offset, which leaves the strip of
/// canvas it moved away from outside the image: anything drawn there would be dropped. The
/// offset is folded in only when that loses nothing, which is when no pixel sits off the canvas
/// and no linked cel shares the image. Otherwise the cel is left alone and the edit report says so.
fn settle_cel_offset(doc: &mut Document, target: &Target) {
    let (Ok(layer), Ok(frame)) = (resolve_layer(doc, &target.layer), resolve_frame(doc, target.frame)) else {
        return;
    };
    let (w, h) = (doc.width() as i32, doc.height() as i32);
    let Some(cels) = doc.layer(layer).map(|l| &l.cels) else {
        return;
    };
    let Some(cel) = cels.get(frame) else {
        return;
    };
    let (dx, dy) = (cel.x, cel.y);
    let CelData::Image(image) = &cel.data else {
        return;
    };
    let shared = cels.iter().any(|c| matches!(c.data, CelData::Linked { source_frame } if source_frame == frame));
    if (dx, dy) == (0, 0) || shared || image.width() as i32 != w || image.height() as i32 != h {
        return;
    }
    let Ok(mut moved) = CanvasBuffer::new(w as u32, h as u32) else {
        return;
    };
    for y in 0..h {
        for x in 0..w {
            let px = image.get_pixel(x, y);
            if px.a == 0 {
                continue;
            }
            let (nx, ny) = (x.saturating_add(dx), y.saturating_add(dy));
            if nx < 0 || ny < 0 || nx >= w || ny >= h {
                return;
            }
            moved.set_pixel(nx, ny, px);
        }
    }
    if let Some(cel) = doc.layer_mut(layer).and_then(|l| l.cels.get_mut(frame)) {
        cel.data = CelData::Image(std::sync::Arc::new(moved));
        (cel.x, cel.y) = (0, 0);
    }
}

/// Most characters in one `text` operation.
const MAX_TEXT_CHARS: usize = 512;

/// The pixels of `text` in `font`, with its top-left corner at `origin`.
fn text_points(text: &str, font: FontSpec, origin: (i32, i32), spacing: u8) -> Result<Vec<(i32, i32)>, EngineError> {
    check_count("text characters", text.chars().count(), MAX_TEXT_CHARS)?;
    if spacing > 16 {
        return Err(EngineError::invalid(format!("text spacing must be 0..=16, got {spacing}")));
    }
    let (cell_w, cell_h) = crate::font::cell(font);
    let (mut col, mut row) = (0i32, 0i32);
    let mut out = Vec::new();
    for ch in text.chars() {
        if ch == '\r' {
            continue;
        }
        if ch == '\n' {
            col = 0;
            row += 1;
            continue;
        }
        let Some(glyph) = crate::font::glyph(font, ch) else {
            let hint = match font {
                FontSpec::Standard => "the \"5x7\" font has printable ASCII only",
                FontSpec::Tiny => "the \"3x5\" font has letters (drawn as capitals), digits, and . , ! ? : - + ' \" / ( ) = % # * _ < >; use font \"5x7\" for the rest of ASCII",
            };
            return Err(EngineError::invalid(format!("text cannot draw the character '{}': {hint}", ch.escape_default())));
        };
        let x0 = origin.0 + col * (cell_w + i32::from(spacing));
        let y0 = origin.1 + row * (cell_h + 1);
        out.extend(glyph.into_iter().map(|(dx, dy)| (x0 + dx, y0 + dy)));
        col += 1;
    }
    Ok(out)
}

/// Clamps a point so later arithmetic cannot overflow.
fn clamp([x, y]: Point) -> (i32, i32) {
    (x.clamp(-COORD_LIMIT, COORD_LIMIT), y.clamp(-COORD_LIMIT, COORD_LIMIT))
}

fn in_clip(clip: ClipRect, (x, y): (i32, i32)) -> bool {
    x >= clip.0 && y >= clip.1 && x <= clip.2 && y <= clip.3
}

fn intersect(a: ClipRect, b: ClipRect) -> ClipRect {
    (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3))
}

fn bounds(points: &[(i32, i32)]) -> ClipRect {
    points.iter().fold((i32::MAX, i32::MAX, i32::MIN, i32::MIN), |b, &(x, y)| {
        (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y))
    })
}

fn limit_error(what: &str, limit: u64, requested: u64) -> EngineError {
    EngineError::new(
        ErrorCode::LimitExceeded,
        format!("Too many {what}: {requested} (limit {limit}); split the drawing into smaller operations"),
    )
    .with_details(serde_json::json!({ "what": what, "limit": limit, "requested": requested }))
}

fn check_count(what: &str, count: usize, limit: usize) -> Result<(), EngineError> {
    if count > limit {
        return Err(limit_error(what, limit as u64, count as u64));
    }
    Ok(())
}

/// Rejects a clipped area that would visit more than `MAX_SHAPE_PIXELS` pixels.
fn check_area(what: &str, area: ClipRect) -> Result<(), EngineError> {
    let w = (i64::from(area.2) - i64::from(area.0) + 1).max(0) as u64;
    let h = (i64::from(area.3) - i64::from(area.1) + 1).max(0) as u64;
    if w * h > MAX_SHAPE_PIXELS {
        return Err(limit_error(&format!("{what} pixels"), MAX_SHAPE_PIXELS, w * h));
    }
    Ok(())
}

/// A Bresenham line, rejected when longer than `MAX_LINE_POINTS`.
fn line_points(a: (i32, i32), b: (i32, i32)) -> Result<Vec<(i32, i32)>, EngineError> {
    let len = (a.0 - b.0).unsigned_abs().max((a.1 - b.1).unsigned_abs()) as usize + 1;
    check_count("line points", len, MAX_LINE_POINTS)?;
    Ok(bresenham_line(a.0, a.1, b.0, b.1))
}

/// The points of a pixel grid: those to draw, by legend character, and the blank cells.
type GridPoints = (BTreeMap<char, Vec<(i32, i32)>>, Vec<(i32, i32)>);

/// Checks a text grid against its legend and groups the drawn pixels by character.
fn grid_points(
    rows: &[String],
    legend: &BTreeMap<char, ColorRef>,
    x: i32,
    y: i32,
    keep_blanks: bool,
    flip_x: bool,
) -> Result<GridPoints, EngineError> {
    check_count("grid rows", rows.len(), MAX_GRID_SIDE)?;
    let (x, y) = clamp([x, y]);
    let mut groups: BTreeMap<char, Vec<(i32, i32)>> = BTreeMap::new();
    let mut blanks = Vec::new();
    let mut cells = 0usize;
    let mut missing: Vec<(char, usize, usize)> = Vec::new();
    let mut bad_widths: Vec<(usize, usize)> = Vec::new();
    // In replace mode the grid is a rectangle as wide as its longest row: short rows end in blanks.
    let expected_width = rows.first().map(|r| r.chars().count()).unwrap_or(0);
    let width = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
    for (row, text) in rows.iter().enumerate() {
        let len = text.chars().count();
        check_count("grid row characters", len, MAX_GRID_SIDE)?;
        if len != expected_width && bad_widths.len() < 8 {
            bad_widths.push((row, len));
        }
        let padding = if keep_blanks { width.saturating_sub(len) } else { 0 };
        for (col, ch) in text.chars().chain(std::iter::repeat_n('.', padding)).enumerate() {
            let draw_col = if flip_x { width.saturating_sub(1).saturating_sub(col) } else { col };
            if ch == '.' || ch == ' ' {
                if keep_blanks {
                    cells += 1;
                    check_count("grid cells in replace mode", cells, MAX_POINTS)?;
                    blanks.push(((x + draw_col as i32).clamp(-COORD_LIMIT, COORD_LIMIT), (y + row as i32).clamp(-COORD_LIMIT, COORD_LIMIT)));
                }
                continue;
            }
            if !legend.contains_key(&ch) {
                if missing.len() < 16 {
                    missing.push((ch, row, col));
                }
                continue;
            }
            // Bounded by MAX_GRID_SIDE, so this cannot overflow.
            let px = (x + draw_col as i32).clamp(-COORD_LIMIT, COORD_LIMIT);
            let py = (y + row as i32).clamp(-COORD_LIMIT, COORD_LIMIT);
            cells += 1;
            check_count("grid cells (characters other than '.' and space)", cells, MAX_POINTS)?;
            groups.entry(ch).or_default().push((px, py));
        }
    }
    if !missing.is_empty() {
        let keys: String = legend.keys().collect();
        let (ch, row, col) = missing[0];
        let extra = if missing.len() > 1 {
            let list: Vec<String> = missing.iter().map(|(c, r, co)| format!("'{c}' at ({r},{co})")).collect();
            format!(" (all missing: {})", list.join(", "))
        } else {
            String::new()
        };
        let width_note = if !bad_widths.is_empty() {
            let wlist: Vec<String> = bad_widths.iter().map(|(r, l)| format!("row {r}={l}")).collect();
            format!("; note uneven row widths (row 0={expected_width}: {})", wlist.join(", "))
        } else {
            String::new()
        };
        return Err(EngineError::invalid(format!(
            "Character '{ch}' in row {row}, column {col} is not in the legend (legend has \"{keys}\"){extra}{width_note}; add it to `legend` or use '.' for an empty pixel"
        ))
        .with_details(serde_json::json!({
            "char": ch.to_string(),
            "row": row,
            "column": col,
            "missing_count": missing.len(),
            "missing": missing.iter().map(|(c, r, co)| serde_json::json!({"char": c.to_string(), "row": r, "column": co})).collect::<Vec<_>>()
        })));
    }
    Ok((groups, blanks))
}

/// Checks that a target is an editable image cel and returns its layer and frame.
pub(super) fn drawable(doc: &Document, target: &Target) -> Result<(LayerId, usize), EngineError> {
    target.single("This target")?;
    let id = resolve_layer(doc, &target.layer)?;
    let frame = resolve_frame(doc, target.frame)?;
    let layer = doc.layer(id).ok_or_else(|| EngineError::internal("resolved layer vanished"))?;
    let name = &layer.name;
    let kind = match layer.kind {
        LayerKind::Image => None,
        LayerKind::Group => Some("a group"),
        LayerKind::Tilemap { .. } => Some("a tilemap layer"),
        LayerKind::Reference => Some("a reference layer"),
    };
    if let Some(kind) = kind {
        return Err(EngineError::new(
            ErrorCode::IncompatibleLayer,
            format!("Layer '{name}' is {kind}; drawing operations need an image layer"),
        ));
    }
    if doc.is_layer_effectively_locked(id) {
        return Err(EngineError::invalid(format!(
            "Layer '{name}' is locked (or inside a locked group); unlock it with set_layer before drawing"
        )));
    }
    if !doc.is_layer_effectively_visible(id) {
        return Err(EngineError::invalid(format!(
            "Layer '{name}' is hidden (or inside a hidden group); show it with set_layer before drawing"
        )));
    }
    Ok((id, frame))
}

fn symmetry_axis(value: Option<f32>, size: u32, name: &str) -> Result<f32, EngineError> {
    let axis = value.unwrap_or(size as f32 * 0.5);
    if !axis.is_finite() || axis < 0.0 || axis > size as f32 || (axis * 2.0).fract() != 0.0 {
        return Err(EngineError::invalid(format!(
            "symmetry {name} must be a multiple of 0.5 from 0 to {size}, got {axis}"
        )));
    }
    Ok(axis)
}

/// Everything a brush-based drawing op needs once its options are checked.
#[derive(Clone)]
struct Stroke {
    layer: LayerId,
    frame: usize,
    params: StrokeParams,
    symmetry: SymmetryConfig,
    tiled: TiledMode,
    /// Shape points outside this window cannot reach the cel.
    clip: ClipRect,
    /// Pixel writes per point: brush footprint size times symmetry image count.
    work_per_point: u64,
}

impl Stroke {
    #[allow(clippy::too_many_arguments)]
    fn new(
        doc: &Document,
        target: &Target,
        color: Option<&ColorRef>,
        brush: Option<BrushSpec>,
        ink: Option<&InkSpec>,
        symmetry: Option<&SymmetrySpec>,
        tiled: Option<TiledSpec>,
    ) -> Result<Stroke, EngineError> {
        let (layer, frame) = drawable(doc, target)?;
        let brush = brush.unwrap_or(BrushSpec {
            size: 1,
            shape: BrushShapeSpec::Square,
        });
        if brush.size == 0 || brush.size > MAX_BRUSH_SIZE {
            return Err(EngineError::invalid(format!(
                "brush size must be 1..={MAX_BRUSH_SIZE}, got {}",
                brush.size
            )));
        }
        let mut params = StrokeParams {
            brush: Brush {
                size: u32::from(brush.size),
                shape: match brush.shape {
                    BrushShapeSpec::Square => BrushShape::Square,
                    BrushShapeSpec::Circle => BrushShape::Circle,
                },
                stamp: None,
            },
            ink: InkMode::Simple,
            primary: match color {
                Some(c) => resolve_color(doc, c)?,
                None => Rgba::TRANSPARENT,
            },
            secondary: Rgba::TRANSPARENT,
            use_secondary: false,
            shading_ramp: Vec::new(),
            pixel_perfect: false,
        };
        match ink {
            None | Some(InkSpec::Simple) => {}
            Some(InkSpec::LockAlpha) => params.ink = InkMode::LockAlpha,
            Some(InkSpec::Shading { ramp, direction }) => {
                if ramp.len() < 2 || ramp.len() > MAX_RAMP_COLORS {
                    return Err(EngineError::invalid(format!(
                        "shading ramp needs 2..={MAX_RAMP_COLORS} colors ordered dark to light, got {}",
                        ramp.len()
                    )));
                }
                params.ink = InkMode::Shading;
                params.shading_ramp = ramp.iter().map(|c| resolve_color(doc, c)).collect::<Result<_, _>>()?;
                // Core shading steps toward the start of the ramp when `use_secondary` is set.
                params.use_secondary = *direction == ShadeDirection::Darken;
            }
        }
        let symmetry = match symmetry {
            None => doc.symmetry,
            Some(spec) => SymmetryConfig {
                horizontal: spec.horizontal,
                vertical: spec.vertical,
                diagonal: false,
                x_axis: symmetry_axis(spec.axis_x, doc.width(), "axis_x")?,
                y_axis: symmetry_axis(spec.axis_y, doc.height(), "axis_y")?,
            },
        };
        let tiled = match tiled {
            None => doc.tiled_mode,
            Some(TiledSpec::None) => TiledMode::None,
            Some(TiledSpec::X) => TiledMode::X,
            Some(TiledSpec::Y) => TiledMode::Y,
            Some(TiledSpec::Both) => TiledMode::Both,
        };
        let (off_x, off_y) = doc.cel(layer, frame).map_or((0, 0), |c| (c.x, c.y));
        let reach = i64::from(brush.size);
        let full = (-COORD_LIMIT, COORD_LIMIT);
        let (x_lo, x_hi, y_lo, y_hi) = if symmetry.diagonal {
            (full.0, full.1, full.0, full.1)
        } else {
            let (x_lo, x_hi) = axis_clip(doc.width(), off_x, tiled.wraps_x(), symmetry.horizontal.then_some(symmetry.x_axis), reach);
            let (y_lo, y_hi) = axis_clip(doc.height(), off_y, tiled.wraps_y(), symmetry.vertical.then_some(symmetry.y_axis), reach);
            (x_lo, x_hi, y_lo, y_hi)
        };
        Ok(Stroke {
            layer,
            frame,
            symmetry,
            tiled,
            clip: (x_lo, y_lo, x_hi, y_hi),
            work_per_point: (params.brush.footprint_offsets().len() as u64)
                << (u32::from(symmetry.horizontal) + u32::from(symmetry.vertical) + u32::from(symmetry.diagonal)),
            params,
        })
    }

    fn clipped(&self, pts: Vec<(i32, i32)>) -> Vec<(i32, i32)> {
        pts.into_iter().filter(|&p| in_clip(self.clip, p)).collect()
    }

    /// Rectangle points inside the clip. On a wrapped axis a span at least as long as the
    /// canvas already covers every column (or row), so it shrinks to exactly one canvas length.
    fn rect(&self, doc: &Document, a: (i32, i32), b: (i32, i32), filled: bool) -> Result<Vec<(i32, i32)>, EngineError> {
        let (mut x0, mut x1) = (a.0.min(b.0), a.0.max(b.0));
        let (mut y0, mut y1) = (a.1.min(b.1), a.1.max(b.1));
        if !filled {
            return Ok(self.clipped(rect_points(x0, y0, x1, y1, false)));
        }
        let (w, h) = (doc.width() as i32, doc.height() as i32);
        if self.tiled.wraps_x() && x1 - x0 + 1 >= w {
            (x0, x1) = (0, w - 1);
        }
        if self.tiled.wraps_y() && y1 - y0 + 1 >= h {
            (y0, y1) = (0, h - 1);
        }
        let area = intersect((x0, y0, x1, y1), self.clip);
        check_area("rect", area)?;
        Ok(rect_points(area.0, area.1, area.2, area.3, true))
    }

    /// The closed outline through `vertices`, inside the clip. The total edge length is
    /// capped first. Points on wrapped axes are wrapped into the canvas as they are generated
    /// (exact, because wrapping commutes with half-pixel mirrors, the brush footprint, and the
    /// cel offset) and de-duplicated in a bitmap over the window, so memory stays window sized.
    fn outline(&self, doc: &Document, vertices: &[(i32, i32)]) -> Result<Vec<(i32, i32)>, EngineError> {
        let edges = match vertices.len() {
            1 => 0,
            2 => 1,
            n => n,
        };
        let edge = |i: usize| (vertices[i], vertices[(i + 1) % vertices.len()]);
        let total: u64 = (0..edges)
            .map(|i| {
                let (a, b) = edge(i);
                u64::from((a.0 - b.0).unsigned_abs().max((a.1 - b.1).unsigned_abs())) + 1
            })
            .sum();
        if total > MAX_SHAPE_PIXELS {
            return Err(limit_error("polygon outline pixels", MAX_SHAPE_PIXELS, total));
        }
        let (w, h) = (doc.width() as i32, doc.height() as i32);
        let (wrap_x, wrap_y) = (self.tiled.wraps_x(), self.tiled.wraps_y());
        let (x_lo, x_hi) = if wrap_x { (0, w - 1) } else { (self.clip.0, self.clip.2) };
        let (y_lo, y_hi) = if wrap_y { (0, h - 1) } else { (self.clip.1, self.clip.3) };
        let window = (x_lo, y_lo, x_hi, y_hi);
        let wrap = |(x, y): (i32, i32)| {
            (if wrap_x { x.rem_euclid(w) } else { x }, if wrap_y { y.rem_euclid(h) } else { y })
        };
        let all = std::iter::once(vertices[0])
            .filter(|_| edges == 0)
            .chain((0..edges).flat_map(|i| {
                let (a, b) = edge(i);
                bresenham_line(a.0, a.1, b.0, b.1)
            }))
            .map(wrap)
            .filter(|&p| in_clip(window, p));
        let ww = (i64::from(x_hi) - i64::from(x_lo) + 1).max(0) as u64;
        let wh = (i64::from(y_hi) - i64::from(y_lo) + 1).max(0) as u64;
        if ww * wh > MAX_OUTLINE_BITMAP {
            let mut pts: Vec<(i32, i32)> = all.collect();
            pts.sort_unstable();
            pts.dedup();
            return Ok(pts);
        }
        let (ww, wh) = (ww as usize, wh as usize);
        let mut seen = vec![false; ww * wh];
        for (x, y) in all {
            seen[(y - y_lo) as usize * ww + (x - x_lo) as usize] = true;
        }
        Ok((0..wh)
            .flat_map(|row| (0..ww).map(move |col| (row, col)))
            .filter(|&(row, col)| seen[row * ww + col])
            .map(|(row, col)| (x_lo + col as i32, y_lo + row as i32))
            .collect())
    }

    /// Rejects drawing `points` points when the pixel writes (points x brush footprint x
    /// symmetry images) would exceed `MAX_DAB_WORK`.
    fn check_work(&self, points: usize) -> Result<(), EngineError> {
        let work = (points as u64).saturating_mul(self.work_per_point);
        if work > MAX_DAB_WORK {
            return Err(EngineError::new(
                ErrorCode::LimitExceeded,
                format!(
                    "This drawing needs {work} pixel writes (points x brush footprint x symmetry copies), over the limit of {MAX_DAB_WORK}; use a smaller brush or split the shape into smaller operations"
                ),
            )
            .with_details(serde_json::json!({ "what": "brush pixel writes", "limit": MAX_DAB_WORK, "requested": work })));
        }
        Ok(())
    }

    /// Stamps the brush at every point with this stroke's symmetry and tiling.
    fn draw(&self, doc: &mut Document, pts: &[(i32, i32)], selection: Option<&SelectionMask>) -> Result<(), EngineError> {
        self.check_work(pts.len())?;
        let saved = (doc.symmetry, doc.tiled_mode);
        doc.symmetry = self.symmetry;
        doc.tiled_mode = self.tiled;
        let result = apply_dabs(doc, self.layer, self.frame, pts, &self.params, selection);
        (doc.symmetry, doc.tiled_mode) = saved;
        Ok(result?)
    }
}

/// The range of shape coordinates on one axis that can reach the cel buffer: the buffer's
/// canvas span, joined with its mirror image, widened by the brush reach. Wrapped axes keep the
/// whole coordinate range.
fn axis_clip(size: u32, offset: i32, wraps: bool, mirror_axis: Option<f32>, reach: i64) -> (i32, i32) {
    if wraps {
        return (-COORD_LIMIT, COORD_LIMIT);
    }
    let mut lo = i64::from(offset);
    let mut hi = lo + i64::from(size) - 1;
    if let Some(axis) = mirror_axis {
        // mirror(v) = 2 * axis - 1 - v; widen with floor and ceil for axes that are not on a
        // half pixel (possible only for document-level symmetry).
        let twice = 2.0 * f64::from(axis) - 1.0;
        let m_lo = (twice - hi as f64).floor() as i64;
        let m_hi = (twice - lo as f64).ceil() as i64;
        lo = lo.min(m_lo);
        hi = hi.max(m_hi);
    }
    let limit = i64::from(COORD_LIMIT);
    ((lo - reach).clamp(-limit, limit) as i32, (hi + reach).clamp(-limit, limit) as i32)
}
