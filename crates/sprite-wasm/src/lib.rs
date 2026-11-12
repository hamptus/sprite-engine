//! WebAssembly bindings and interactive session controller for SpriteStudio.

use std::collections::HashSet;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sprite_core::{
    blend::{blend_pixel, BlendMode},
    canvas::CanvasBuffer,
    codecs::{
        aseprite::encode_aseprite,
        gif_codec::{encode_gif, GifExportOptions},
        import_any_document,
        png_atlas::{
            decode_png_canvas, encode_png_canvas, export_spritesheet, import_spritesheet_grid,
            AtlasJsonFormat, AtlasLayout, SpritesheetExportOptions, SpritesheetImportOptions,
        },
        project::{load_project_bytes, save_project_bytes},
        svg_codec::export_svg,
    },
    color::Rgba,
    document::{
        CelData, ColorMode, Document, LayerId, LayerKind, PlaybackDirection, ReferenceImage, Slice,
        SliceKey, TiledMode, TintMode,
    },
    error::SpriteError,
    fx::{apply_fx, ConvolutionPreset, OutlineMatrix, PixelFx},
    history::HistoryStack,
    palette::{Palette, PaletteFormat, PaletteSortBy},
    selection::{SelectionMask, SelectionMode},
    tilemap::TileRef,
    tools::{
        apply_flood_fill, apply_gradient, apply_jumble_or_blur, apply_shape_points,
        apply_stroke_points, bresenham_line, contour_polygon_points, ellipse_points,
        quadratic_bezier_points, rect_points, snap_line_endpoint, spray_points, Brush, BrushShape,
        CustomStamp, DitherMatrix, FloodFillOptions, GradientKind, GradientOptions, InkMode,
        StrokeParams,
    },
    transform::{FloatingSelection, RotationAlgorithm},
};
use wasm_bindgen::prelude::*;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PointerConfig {
    tool: String,
    #[serde(default = "default_one")]
    brush_size: u32,
    #[serde(default)]
    brush_shape: BrushShape,
    #[serde(default)]
    pixel_perfect: bool,
    #[serde(default)]
    ink: InkMode,
    #[serde(default = "default_black_hex")]
    primary: String,
    #[serde(default = "default_transparent_hex")]
    secondary: String,
    #[serde(default)]
    use_secondary: bool,
    #[serde(default)]
    shading_ramp: Vec<String>,
    #[serde(default)]
    tolerance: u8,
    #[serde(default = "default_true")]
    contiguous: bool,
    #[serde(default)]
    eight_connected: bool,
    #[serde(default)]
    sample_all_layers: bool,
    #[serde(default)]
    stop_at_grid: bool,
    #[serde(default)]
    gradient_kind: GradientKind,
    #[serde(default)]
    dither: DitherMatrix,
    #[serde(default)]
    selection_mode: SelectionMode,
    #[serde(default = "default_spray_density")]
    spray_density: u32,
    #[serde(default = "default_one")]
    tile_index: u32,
    #[serde(default)]
    tile_flip_x: bool,
    #[serde(default)]
    tile_flip_y: bool,
    #[serde(default)]
    tile_flip_diag: bool,
}

fn default_one() -> u32 {
    1
}
fn default_spray_density() -> u32 {
    12
}
fn default_true() -> bool {
    true
}
fn default_black_hex() -> String {
    "#000000FF".into()
}
fn default_transparent_hex() -> String {
    "#00000000".into()
}

#[derive(Debug, Clone)]
struct ActivePointerOp {
    cfg: PointerConfig,
    layer_id: LayerId,
    frame: usize,
    base_cel: Option<CanvasBuffer>,
    base_selection: SelectionMask,
    points: Vec<(i32, i32)>,
    move_origin: (i32, i32),
    move_initial_cel_xy: (i32, i32),
    move_initial_float_xy: (i32, i32),
    mutated_doc: bool,
    step_seed: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FxRequest {
    BrightnessContrast {
        brightness: i32,
        contrast: i32,
    },
    Hsv {
        hue_delta: f32,
        sat_delta: f32,
        val_delta: f32,
    },
    ColorCurve {
        gamma: f32,
    },
    Invert,
    ReplaceColor {
        from: String,
        to: String,
        tolerance: u8,
    },
    Outline {
        color: String,
        matrix: OutlineMatrix,
    },
    Convolution {
        preset: ConvolutionPreset,
    },
    Despeckle,
}

impl FxRequest {
    fn to_pixel_fx(&self) -> Result<PixelFx, SpriteError> {
        Ok(match self {
            Self::BrightnessContrast {
                brightness,
                contrast,
            } => PixelFx::BrightnessContrast {
                brightness: *brightness,
                contrast: *contrast,
            },
            Self::Hsv {
                hue_delta,
                sat_delta,
                val_delta,
            } => PixelFx::HsvAdjust {
                hue_delta: *hue_delta,
                sat_delta: *sat_delta,
                val_delta: *val_delta,
            },
            Self::ColorCurve { gamma } => PixelFx::ColorCurve { gamma: *gamma },
            Self::Invert => PixelFx::Invert,
            Self::ReplaceColor {
                from,
                to,
                tolerance,
            } => PixelFx::ReplaceColor {
                from: Rgba::from_hex(from)?,
                to: Rgba::from_hex(to)?,
                tolerance: *tolerance,
            },
            Self::Outline { color, matrix } => PixelFx::Outline {
                color: Rgba::from_hex(color)?,
                matrix: *matrix,
            },
            Self::Convolution { preset } => PixelFx::Convolution { preset: *preset },
            Self::Despeckle => PixelFx::Despeckle,
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct JsSpritesheetOptions {
    pub layout: String,
    #[serde(default = "default_four")]
    pub columns_or_rows: u32,
    #[serde(default)]
    pub json_format: AtlasJsonFormat,
    #[serde(default)]
    pub trim: bool,
    #[serde(default)]
    pub border_padding: u32,
    #[serde(default)]
    pub shape_padding: u32,
    #[serde(default)]
    pub extrude: bool,
    #[serde(default = "default_one")]
    pub scale: u32,
    #[serde(default)]
    pub tag_id: Option<u32>,
}

fn default_four() -> u32 {
    4
}

pub struct EngineSession {
    doc: Document,
    history: HistoryStack,
    selection: SelectionMask,
    floating: Option<FloatingSelection>,
    floating_cancel_doc: Option<Document>,
    clipboard: Option<CanvasBuffer>,
    custom_stamp: Option<CustomStamp>,
    active_op: Option<ActivePointerOp>,
}

impl EngineSession {
    pub fn new(name: &str, width: u32, height: u32, color_mode_str: &str) -> Result<Self, SpriteError> {
        let mode = parse_color_mode(color_mode_str);
        let doc = Document::new(name, width, height, mode)?;
        Ok(Self::from_document(doc))
    }

    pub fn from_document(doc: Document) -> Self {
        let mut history = HistoryStack::new(80);
        history.reset("Open Document", &doc);
        let selection = SelectionMask::new(doc.width(), doc.height());
        Self {
            doc,
            history,
            selection,
            floating: None,
            floating_cancel_doc: None,
            clipboard: None,
            custom_stamp: None,
            active_op: None,
        }
    }

    pub fn from_file_bytes(filename: &str, bytes: &[u8]) -> Result<Self, SpriteError> {
        let doc = import_any_document(filename, bytes)?;
        Ok(Self::from_document(doc))
    }

    pub fn from_project_bytes(bytes: &[u8]) -> Result<Self, SpriteError> {
        let doc = load_project_bytes(bytes)?;
        Ok(Self::from_document(doc))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn import_spritesheet_bytes(
        name: &str,
        png_bytes: &[u8],
        tile_w: u32,
        tile_h: u32,
        offset_x: u32,
        offset_y: u32,
        spacing_x: u32,
        spacing_y: u32,
        duration_ms: u16,
        skip_empty: bool,
    ) -> Result<Self, SpriteError> {
        let doc = import_spritesheet_grid(
            name,
            png_bytes,
            &SpritesheetImportOptions {
                tile_width: tile_w,
                tile_height: tile_h,
                offset_x,
                offset_y,
                spacing_x,
                spacing_y,
                frame_duration_ms: duration_ms,
                skip_empty_tiles: skip_empty,
            },
        )?;
        Ok(Self::from_document(doc))
    }

    pub fn width(&self) -> u32 {
        self.doc.width()
    }

    pub fn height(&self) -> u32 {
        self.doc.height()
    }

    pub fn frame_count(&self) -> usize {
        self.doc.frame_count()
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.doc
    }

    pub fn sync_selection_dimensions(&mut self) {
        if self.selection.width() != self.doc.width() || self.selection.height() != self.doc.height() {
            self.selection = SelectionMask::new(self.doc.width(), self.doc.height());
        }
    }

    pub fn render_viewport_rgba(&self, include_overlays: bool) -> Vec<u8> {
        let mut comp = self.doc.composite_frame(self.doc.active_frame, include_overlays);
        if let Some(fl) = &self.floating {
            let rendered = fl.rendered_buffer();
            let pad_x = ((rendered.width() as i32) - (fl.source.width() as f32 * fl.scale_x).round() as i32) / 2;
            let pad_y = ((rendered.height() as i32) - (fl.source.height() as f32 * fl.scale_y).round() as i32) / 2;
            let bx = fl.x - pad_x;
            let by = fl.y - pad_y;
            for ly in 0..rendered.height() as i32 {
                for lx in 0..rendered.width() as i32 {
                    let spx = rendered.get_pixel(lx, ly);
                    if spx.a == 0 {
                        continue;
                    }
                    let gx = bx + lx;
                    let gy = by + ly;
                    if comp.in_bounds(gx, gy) {
                        let cur = comp.get_pixel(gx, gy);
                        comp.set_pixel(gx, gy, blend_pixel(cur, spx, BlendMode::Normal, 255));
                    }
                }
            }
        }
        comp.raw_rgba().to_vec()
    }

    pub fn render_frame_rgba(&self, frame: usize) -> Vec<u8> {
        self.doc.composite_frame(frame, false).raw_rgba().to_vec()
    }

    pub fn sample_color(&self, x: i32, y: i32, merged: bool) -> String {
        let px = if merged {
            self.doc.composite_frame(self.doc.active_frame, false).get_pixel(x, y)
        } else {
            self.doc
                .cel_image_buffer(self.doc.active_layer_id, self.doc.active_frame)
                .ok()
                .flatten()
                .map(|b| b.get_pixel(x, y))
                .unwrap_or(Rgba::TRANSPARENT)
        };
        px.to_hex(true)
    }

    fn build_stroke_params(&self, cfg: &PointerConfig, force_ink: Option<InkMode>) -> Result<StrokeParams, SpriteError> {
        let primary = Rgba::from_hex(&cfg.primary)?;
        let secondary = Rgba::from_hex(&cfg.secondary)?;
        let mut ramp = Vec::with_capacity(cfg.shading_ramp.len());
        for hex in &cfg.shading_ramp {
            if let Ok(c) = Rgba::from_hex(hex) {
                ramp.push(c);
            }
        }
        Ok(StrokeParams {
            brush: Brush {
                size: cfg.brush_size.clamp(1, 64),
                shape: cfg.brush_shape,
                stamp: self.custom_stamp.clone(),
            },
            ink: force_ink.unwrap_or(cfg.ink),
            primary,
            secondary,
            use_secondary: cfg.use_secondary,
            shading_ramp: ramp,
            pixel_perfect: cfg.pixel_perfect,
        })
    }

    fn snap_endpoints_to_grid(
        &self,
        tool: &str,
        raw_start: (i32, i32),
        raw_end: (i32, i32),
    ) -> ((i32, i32), (i32, i32)) {
        if !self.doc.grid.snap_to_grid
            || !matches!(
                tool,
                "rect"
                    | "filled_rect"
                    | "ellipse"
                    | "filled_ellipse"
                    | "line"
                    | "slice"
                    | "select_rect"
            )
        {
            return (raw_start, raw_end);
        }
        let gw = self.doc.grid.grid_width.max(1) as i32;
        let gh = self.doc.grid.grid_height.max(1) as i32;
        let ox = self.doc.grid.offset_x;
        let oy = self.doc.grid.offset_y;

        let scx = (raw_start.0.saturating_sub(ox)).div_euclid(gw);
        let scy = (raw_start.1.saturating_sub(oy)).div_euclid(gh);
        let ecx = (raw_end.0.saturating_sub(ox)).div_euclid(gw);
        let ecy = (raw_end.1.saturating_sub(oy)).div_euclid(gh);

        if tool == "line" {
            let sx = ox.saturating_add(scx.saturating_mul(gw));
            let sy = oy.saturating_add(scy.saturating_mul(gh));
            let ex = ox.saturating_add(ecx.saturating_mul(gw));
            let ey = oy.saturating_add(ecy.saturating_mul(gh));
            return ((sx, sy), (ex, ey));
        }

        let min_cx = scx.min(ecx);
        let max_cx = scx.max(ecx);
        let min_cy = scy.min(ecy);
        let max_cy = scy.max(ecy);

        let min_px = ox.saturating_add(min_cx.saturating_mul(gw));
        let max_px = ox.saturating_add((max_cx.saturating_add(1)).saturating_mul(gw).saturating_sub(1));
        let min_py = oy.saturating_add(min_cy.saturating_mul(gh));
        let max_py = oy.saturating_add((max_cy.saturating_add(1)).saturating_mul(gh).saturating_sub(1));

        let (sx, ex) = if raw_end.0 >= raw_start.0 {
            (min_px, max_px)
        } else {
            (max_px, min_px)
        };
        let (sy, ey) = if raw_end.1 >= raw_start.1 {
            (min_py, max_py)
        } else {
            (max_py, min_py)
        };
        ((sx, sy), (ex, ey))
    }

    pub fn begin_pointer(
        &mut self,
        x: i32,
        y: i32,
        config_json: &str,
        shift_held: bool,
    ) -> Result<(), SpriteError> {
        let mut cfg: PointerConfig = serde_json::from_str(config_json).map_err(|e| {
            SpriteError::InvalidArgument {
                message: format!("Invalid pointer config JSON: {e}"),
            }
        })?;

        // Auto-commit floating selection if switching away from move/transform tools
        if self.floating.is_some() && cfg.tool != "move" {
            self.commit_floating()?;
        }

        let layer_id = self.doc.active_layer_id;
        let frame = self.doc.active_frame;

        // Instant single-click tools: bucket, magic_wand
        match cfg.tool.as_str() {
            "bucket" => {
                let fill_col = if cfg.use_secondary {
                    Rgba::from_hex(&cfg.secondary)?
                } else {
                    Rgba::from_hex(&cfg.primary)?
                };
                apply_flood_fill(
                    &mut self.doc,
                    layer_id,
                    frame,
                    x,
                    y,
                    fill_col,
                    &FloodFillOptions {
                        tolerance: cfg.tolerance,
                        contiguous: cfg.contiguous,
                        eight_connected: cfg.eight_connected,
                        sample_all_layers: cfg.sample_all_layers,
                        stop_at_grid: cfg.stop_at_grid,
                    },
                    Some(&self.selection),
                )?;
                self.history.record("Paint Bucket", &self.doc);
                return Ok(());
            }
            "magic_wand" => {
                let sample = if cfg.sample_all_layers {
                    self.doc.composite_frame(frame, false)
                } else {
                    self.doc
                        .cel_image_buffer(layer_id, frame)?
                        .cloned()
                        .unwrap_or_else(|| CanvasBuffer::new(self.doc.width(), self.doc.height()).unwrap())
                };
                self.selection.select_magic_wand(
                    &sample,
                    x,
                    y,
                    cfg.tolerance,
                    cfg.contiguous,
                    cfg.selection_mode,
                );
                return Ok(());
            }
            "move" if self.floating.is_none() && !self.selection.is_empty() => {
                self.lift_selection_to_floating()?;
            }
            "eraser" => {
                cfg.ink = InkMode::Eraser;
            }
            "color_replacer" => {
                cfg.ink = InkMode::ColorReplacer;
            }
            "shading" => {
                cfg.ink = InkMode::Shading;
            }
            _ => {}
        }

        let base_cel = self
            .doc
            .cel_image_buffer(layer_id, frame)
            .ok()
            .flatten()
            .cloned();
        let cel_xy = self
            .doc
            .cel(layer_id, frame)
            .map(|c| (c.x, c.y))
            .unwrap_or((0, 0));
        let float_xy = self.floating.as_ref().map(|f| (f.x, f.y)).unwrap_or((0, 0));

        self.active_op = Some(ActivePointerOp {
            cfg,
            layer_id,
            frame,
            base_cel,
            base_selection: self.selection.clone(),
            points: vec![(x, y)],
            move_origin: (x, y),
            move_initial_cel_xy: cel_xy,
            move_initial_float_xy: float_xy,
            mutated_doc: false,
            step_seed: ((x.unsigned_abs() as u64) << 16) ^ (y.unsigned_abs() as u64) ^ 0xA5E0,
        });

        self.apply_active_pointer_step(x, y, shift_held)
    }

    pub fn continue_pointer(&mut self, x: i32, y: i32, shift_held: bool) -> Result<(), SpriteError> {
        if self.active_op.is_none() {
            return Ok(());
        }
        if let Some(op) = &mut self.active_op {
            if op.points.last().copied() != Some((x, y)) {
                op.points.push((x, y));
            }
            op.step_seed = op.step_seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        }
        self.apply_active_pointer_step(x, y, shift_held)
    }

    fn apply_active_pointer_step(&mut self, x: i32, y: i32, shift_held: bool) -> Result<(), SpriteError> {
        let Some(op) = self.active_op.clone() else {
            return Ok(());
        };
        let start = op.points[0];

        match op.cfg.tool.as_str() {
            "pencil" | "eraser" | "color_replacer" | "shading" => {
                if let Some(base) = &op.base_cel {
                    let dst = self.doc.ensure_editable_cel_buffer(op.layer_id, op.frame)?;
                    *dst = base.clone();
                }
                let params = self.build_stroke_params(&op.cfg, None)?;
                apply_stroke_points(
                    &mut self.doc,
                    op.layer_id,
                    op.frame,
                    &op.points,
                    &params,
                    Some(&self.selection),
                )?;
                if let Some(active) = &mut self.active_op {
                    active.mutated_doc = true;
                }
            }
            "spray" => {
                let params = self.build_stroke_params(&op.cfg, None)?;
                let mut droplet_params = params.clone();
                droplet_params.brush = Brush::single_pixel();
                droplet_params.pixel_perfect = false;
                let droplets = spray_points(
                    (x, y),
                    op.cfg.brush_size.max(2),
                    op.cfg.spray_density,
                    op.step_seed,
                );
                for pt in droplets {
                    apply_stroke_points(
                        &mut self.doc,
                        op.layer_id,
                        op.frame,
                        &[pt],
                        &droplet_params,
                        Some(&self.selection),
                    )?;
                }
                if let Some(active) = &mut self.active_op {
                    active.mutated_doc = true;
                }
            }
            "jumble" | "blur" => {
                apply_jumble_or_blur(
                    &mut self.doc,
                    op.layer_id,
                    op.frame,
                    &[(x, y)],
                    op.cfg.brush_size.max(3),
                    op.cfg.tool == "jumble",
                    op.step_seed,
                    Some(&self.selection),
                )?;
                if let Some(active) = &mut self.active_op {
                    active.mutated_doc = true;
                }
            }
            "line" | "curve" | "rect" | "filled_rect" | "ellipse" | "filled_ellipse" | "contour" => {
                if let Some(base) = &op.base_cel {
                    let dst = self.doc.ensure_editable_cel_buffer(op.layer_id, op.frame)?;
                    *dst = base.clone();
                }
                let (snapped_start, snapped_end) =
                    self.snap_endpoints_to_grid(&op.cfg.tool, start, (x, y));
                let shape_start = snapped_start;
                let end = if shift_held && op.cfg.tool == "line" {
                    snap_line_endpoint(shape_start.0, shape_start.1, snapped_end.0, snapped_end.1)
                } else if shift_held && matches!(op.cfg.tool.as_str(), "rect" | "filled_rect" | "ellipse" | "filled_ellipse") {
                    let dx = (snapped_end.0 as i64) - (shape_start.0 as i64);
                    let dy = (snapped_end.1 as i64) - (shape_start.1 as i64);
                    let side = dx.abs().max(dy.abs());
                    let ex = ((shape_start.0 as i64) + dx.signum() * side)
                        .clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                    let ey = ((shape_start.1 as i64) + dy.signum() * side)
                        .clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                    (ex, ey)
                } else {
                    snapped_end
                };

                let shape_pts = match op.cfg.tool.as_str() {
                    "line" => bresenham_line(shape_start.0, shape_start.1, end.0, end.1),
                    "curve" => {
                        // Control point bowed perpendicular or midpoint of drag path
                        let mid = op.points[op.points.len() / 2];
                        let ctrl = if op.points.len() > 2 && mid != shape_start && mid != end {
                            mid
                        } else {
                            let mx = ((shape_start.0 as i64 + end.0 as i64) / 2
                                - (end.1 as i64 - shape_start.1 as i64) / 3)
                                .clamp(i32::MIN as i64, i32::MAX as i64)
                                as i32;
                            let my = ((shape_start.1 as i64 + end.1 as i64) / 2
                                + (end.0 as i64 - shape_start.0 as i64) / 3)
                                .clamp(i32::MIN as i64, i32::MAX as i64)
                                as i32;
                            (mx, my)
                        };
                        quadratic_bezier_points(shape_start, ctrl, end)
                    }
                    "rect" => rect_points(shape_start.0, shape_start.1, end.0, end.1, false),
                    "filled_rect" => rect_points(shape_start.0, shape_start.1, end.0, end.1, true),
                    "ellipse" => ellipse_points(shape_start.0, shape_start.1, end.0, end.1, false),
                    "filled_ellipse" => ellipse_points(shape_start.0, shape_start.1, end.0, end.1, true),
                    "contour" => contour_polygon_points(&op.points),
                    _ => Vec::new(),
                };

                if op.cfg.brush_size <= 1 && self.custom_stamp.is_none() {
                    let draw_col = if op.cfg.use_secondary {
                        Rgba::from_hex(&op.cfg.secondary)?
                    } else {
                        Rgba::from_hex(&op.cfg.primary)?
                    };
                    apply_shape_points(
                        &mut self.doc,
                        op.layer_id,
                        op.frame,
                        &shape_pts,
                        draw_col,
                        Some(&self.selection),
                    )?;
                } else {
                    let mut params = self.build_stroke_params(&op.cfg, Some(InkMode::Simple))?;
                    params.pixel_perfect = false;
                    for pt in shape_pts {
                        apply_stroke_points(
                            &mut self.doc,
                            op.layer_id,
                            op.frame,
                            &[pt],
                            &params,
                            Some(&self.selection),
                        )?;
                    }
                }
                if let Some(active) = &mut self.active_op {
                    active.mutated_doc = true;
                }
            }
            "gradient" => {
                if let Some(base) = &op.base_cel {
                    let dst = self.doc.ensure_editable_cel_buffer(op.layer_id, op.frame)?;
                    *dst = base.clone();
                }
                apply_gradient(
                    &mut self.doc,
                    op.layer_id,
                    op.frame,
                    &GradientOptions {
                        kind: op.cfg.gradient_kind,
                        dither: op.cfg.dither,
                        start,
                        end: (x, y),
                        primary: Rgba::from_hex(&op.cfg.primary)?,
                        secondary: Rgba::from_hex(&op.cfg.secondary)?,
                    },
                    Some(&self.selection),
                )?;
                if let Some(active) = &mut self.active_op {
                    active.mutated_doc = true;
                }
            }
            "select_rect" => {
                self.selection = op.base_selection.clone();
                let (s_start, s_end) = self.snap_endpoints_to_grid("select_rect", start, (x, y));
                let rx = s_start.0.min(s_end.0);
                let ry = s_start.1.min(s_end.1);
                let rw = ((s_end.0 as i64 - s_start.0 as i64).abs() + 1)
                    .min(i32::MAX as i64) as i32;
                let rh = ((s_end.1 as i64 - s_start.1 as i64).abs() + 1)
                    .min(i32::MAX as i64) as i32;
                self.selection.select_rect(rx, ry, rw, rh, op.cfg.selection_mode);
            }
            "select_ellipse" => {
                self.selection = op.base_selection.clone();
                let rx = start.0.min(x);
                let ry = start.1.min(y);
                let rw = ((x as i64 - start.0 as i64).abs() + 1)
                    .min(i32::MAX as i64) as i32;
                let rh = ((y as i64 - start.1 as i64).abs() + 1)
                    .min(i32::MAX as i64) as i32;
                self.selection
                    .select_ellipse(rx, ry, rw, rh, op.cfg.selection_mode);
            }
            "select_lasso" if op.points.len() >= 3 => {
                self.selection = op.base_selection.clone();
                self.selection.select_lasso(&op.points, op.cfg.selection_mode);
            }
            "select_lasso" => {}
            "move" => {
                let dx = x.saturating_sub(op.move_origin.0);
                let dy = y.saturating_sub(op.move_origin.1);
                if let Some(fl) = &mut self.floating {
                    fl.x = op.move_initial_float_xy.0.saturating_add(dx);
                    fl.y = op.move_initial_float_xy.1.saturating_add(dy);
                } else if let Some(base) = &op.base_cel {
                    let _ = op.move_initial_cel_xy;
                    let shifted = base.resize_canvas(self.doc.width(), self.doc.height(), dx, dy)?;
                    let dst = self.doc.ensure_editable_cel_buffer(op.layer_id, op.frame)?;
                    *dst = shifted;
                    if let Some(active) = &mut self.active_op {
                        active.mutated_doc = true;
                    }
                } else {
                    let _ = self.doc.ensure_editable_cel_buffer(op.layer_id, op.frame)?;
                }
            }
            "tile_paint" => {
                if let Some(layer) = self.doc.layer(op.layer_id) {
                    if let LayerKind::Tilemap { tileset_id } = layer.kind {
                        if let Some(ts) = self.doc.tileset(tileset_id) {
                            let tw = ts.tile_width.max(1) as i32;
                            let th = ts.tile_height.max(1) as i32;
                            if x >= 0 && y >= 0 {
                                let col = (x / tw) as u32;
                                let row = (y / th) as u32;
                                let idx = if op.cfg.use_secondary { 0 } else { op.cfg.tile_index };
                                self.doc.set_tilemap_cell(
                                    op.layer_id,
                                    op.frame,
                                    col,
                                    row,
                                    TileRef {
                                        index: idx,
                                        flip_x: op.cfg.tile_flip_x,
                                        flip_y: op.cfg.tile_flip_y,
                                        flip_diag: op.cfg.tile_flip_diag,
                                    },
                                )?;
                                if let Some(active) = &mut self.active_op {
                                    active.mutated_doc = true;
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn end_pointer(&mut self) -> Result<(), SpriteError> {
        let Some(op) = self.active_op.take() else {
            return Ok(());
        };
        if op.cfg.tool == "slice" {
            let raw_start = op.points[0];
            let raw_end = *op.points.last().unwrap_or(&raw_start);
            let (start, end) = self.snap_endpoints_to_grid("slice", raw_start, raw_end);
            let sx = start.0.min(end.0);
            let sy = start.1.min(end.1);
            let sw = (((end.0 as i64 - start.0 as i64).abs() + 1).clamp(1, 4096)) as u32;
            let sh = (((end.1 as i64 - start.1 as i64).abs() + 1).clamp(1, 4096)) as u32;
            let count = self.doc.slices().len() + 1;
            self.doc.add_slice(Slice {
                id: 0,
                name: format!("Slice {count}"),
                color: Rgba::new(56, 189, 248, 255),
                key: SliceKey {
                    x: sx,
                    y: sy,
                    width: sw,
                    height: sh,
                    center: if sw >= 6 && sh >= 6 {
                        Some((2, 2, sw - 4, sh - 4))
                    } else {
                        None
                    },
                    pivot: Some((sw as i32 / 2, sh as i32 / 2)),
                },
            });
            self.history.record("Create Slice", &self.doc);
            return Ok(());
        }

        if op.mutated_doc {
            let label = match op.cfg.tool.as_str() {
                "pencil" => "Pencil Stroke",
                "eraser" => "Eraser Stroke",
                "color_replacer" => "Color Replacer",
                "shading" => "Shading Stroke",
                "spray" => "Spray Brush",
                "jumble" => "Jumble Pixels",
                "blur" => "Blur Brush",
                "line" => "Line",
                "curve" => "Bezier Curve",
                "rect" => "Rectangle",
                "filled_rect" => "Filled Rectangle",
                "ellipse" => "Ellipse",
                "filled_ellipse" => "Filled Ellipse",
                "contour" => "Contour Fill",
                "gradient" => "Gradient",
                "move" => "Move Cel",
                "tile_paint" => "Paint Tile",
                _ => "Edit Canvas",
            };
            self.history.record(label, &self.doc);
        }
        Ok(())
    }

    // --- Undo / Redo ---

    pub fn undo(&mut self) -> bool {
        self.floating = None;
        self.floating_cancel_doc = None;
        if let Some(snap) = self.history.undo() {
            self.doc = snap.clone();
            self.sync_selection_dimensions();
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        self.floating = None;
        self.floating_cancel_doc = None;
        if let Some(snap) = self.history.redo() {
            self.doc = snap.clone();
            self.sync_selection_dimensions();
            true
        } else {
            false
        }
    }

    pub fn jump_history(&mut self, index: usize) -> bool {
        self.floating = None;
        self.floating_cancel_doc = None;
        if let Some(snap) = self.history.jump_to(index) {
            self.doc = snap.clone();
            self.sync_selection_dimensions();
            true
        } else {
            false
        }
    }

    // --- Selection, Clipboard, Floating Transform & Custom Brush ---

    pub fn select_all(&mut self) {
        self.selection.select_all();
    }

    pub fn deselect(&mut self) -> Result<(), SpriteError> {
        if self.floating.is_some() {
            self.commit_floating()?;
        }
        self.selection.deselect();
        Ok(())
    }

    pub fn invert_selection(&mut self) {
        self.selection.invert();
    }

    pub fn modify_selection(&mut self, op: &str, amount: u32) {
        let px = amount.clamp(1, 64);
        match op {
            "expand" => self.selection.expand(px),
            "contract" => self.selection.contract(px),
            "border" => self.selection.outline_border(px),
            _ => {}
        }
    }

    pub fn copy_selection(&mut self, merged: bool) -> Result<(), SpriteError> {
        if self.selection.is_empty() {
            return Err(SpriteError::InvalidArgument {
                message: "No active selection to copy".into(),
            });
        }
        let fl = if merged {
            FloatingSelection::copy_merged_from_document(
                &self.doc,
                self.doc.active_frame,
                &self.selection,
            )?
        } else {
            FloatingSelection::copy_from_document(
                &self.doc,
                self.doc.active_layer_id,
                self.doc.active_frame,
                &self.selection,
            )?
        };
        self.clipboard = Some(fl.source);
        Ok(())
    }

    pub fn cut_selection(&mut self) -> Result<(), SpriteError> {
        if self.floating.is_some() {
            self.commit_floating()?;
        }
        if self.selection.is_empty() {
            return Err(SpriteError::InvalidArgument {
                message: "No active selection to cut".into(),
            });
        }
        let lid = self.doc.active_layer_id;
        let frame = self.doc.active_frame;
        let fl = FloatingSelection::cut_from_document(&mut self.doc, lid, frame, &self.selection)?;
        self.clipboard = Some(fl.source.clone());
        self.floating = Some(fl);
        self.floating_cancel_doc = None;
        self.selection.deselect();
        self.history.record("Cut Selection", &self.doc);
        Ok(())
    }

    pub fn paste_clipboard(&mut self) -> Result<(), SpriteError> {
        if self.floating.is_some() {
            self.commit_floating()?;
        }
        let Some(clip) = self.clipboard.clone() else {
            return Err(SpriteError::InvalidArgument {
                message: "Clipboard is empty".into(),
            });
        };
        let cx = ((self.doc.width() as i32 - clip.width() as i32) / 2).max(0);
        let cy = ((self.doc.height() as i32 - clip.height() as i32) / 2).max(0);
        self.floating = Some(FloatingSelection::from_buffer(cx, cy, clip));
        self.floating_cancel_doc = None;
        self.selection.deselect();
        Ok(())
    }

    pub fn lift_selection_to_floating(&mut self) -> Result<(), SpriteError> {
        if self.floating.is_some() || self.selection.is_empty() {
            return Ok(());
        }
        let pre_lift = self.doc.clone();
        let lid = self.doc.active_layer_id;
        let frame = self.doc.active_frame;
        let fl = FloatingSelection::cut_from_document(&mut self.doc, lid, frame, &self.selection)?;
        self.floating = Some(fl);
        self.floating_cancel_doc = Some(pre_lift);
        self.selection.deselect();
        Ok(())
    }

    pub fn delete_selection_pixels(&mut self) -> Result<(), SpriteError> {
        if self.floating.is_some() {
            self.floating = None;
            if self.floating_cancel_doc.take().is_some() {
                self.history.record("Delete Selection", &self.doc);
            }
            return Ok(());
        }
        let lid = self.doc.active_layer_id;
        let frame = self.doc.active_frame;
        if self.selection.is_empty() {
            self.doc.clear_cel(lid, frame)?;
            self.history.record("Clear Cel", &self.doc);
            return Ok(());
        }
        let buf = self.doc.ensure_editable_cel_buffer(lid, frame)?;
        for y in 0..buf.height() as i32 {
            for x in 0..buf.width() as i32 {
                if self.selection.contains(x, y) {
                    buf.set_pixel(x, y, Rgba::TRANSPARENT);
                }
            }
        }
        self.history.record("Delete Selection", &self.doc);
        Ok(())
    }

    pub fn update_floating_transform(
        &mut self,
        x: i32,
        y: i32,
        scale_x: f32,
        scale_y: f32,
        angle_deg: f32,
        algorithm: &str,
    ) -> Result<(), SpriteError> {
        if self.floating.is_none() && !self.selection.is_empty() {
            self.lift_selection_to_floating()?;
        }
        let Some(fl) = &mut self.floating else {
            return Err(SpriteError::InvalidArgument {
                message: "No active floating selection".into(),
            });
        };
        fl.x = x;
        fl.y = y;
        fl.scale(scale_x, scale_y);
        let alg = if algorithm.eq_ignore_ascii_case("nearest")
            || algorithm.eq_ignore_ascii_case("nearestneighbor")
        {
            RotationAlgorithm::NearestNeighbor
        } else {
            RotationAlgorithm::RotSprite
        };
        fl.rotate(angle_deg, alg);
        Ok(())
    }

    pub fn commit_floating(&mut self) -> Result<(), SpriteError> {
        let Some(fl) = self.floating.clone() else {
            return Ok(());
        };
        let lid = self.doc.active_layer_id;
        let frame = self.doc.active_frame;
        fl.commit_onto_document(&mut self.doc, lid, frame)?;
        self.floating = None;
        self.floating_cancel_doc = None;
        self.history.record("Transform Selection", &self.doc);
        Ok(())
    }

    pub fn cancel_floating(&mut self) {
        if let Some(prev_doc) = self.floating_cancel_doc.take() {
            self.doc = prev_doc;
            self.sync_selection_dimensions();
        }
        self.floating = None;
    }

    pub fn capture_brush_from_selection(&mut self) -> Result<(), SpriteError> {
        if self.selection.is_empty() {
            return Err(SpriteError::InvalidArgument {
                message: "Select an area first to capture a custom stamp brush".into(),
            });
        }
        let fl = FloatingSelection::copy_merged_from_document(
            &self.doc,
            self.doc.active_frame,
            &self.selection,
        )?;
        self.custom_stamp = Some(CustomStamp { buffer: fl.source });
        Ok(())
    }

    pub fn clear_custom_brush(&mut self) {
        self.custom_stamp = None;
    }

    // --- FX & Adjustments ---

    fn apply_fx_with_scope(
        doc: &mut Document,
        pfx: &PixelFx,
        scope: &str,
        selection: Option<&SelectionMask>,
    ) -> Result<(), SpriteError> {
        let active_layer = doc.active_layer_id;
        let active_frame = doc.active_frame;

        match scope {
            "frame" => {
                let ids: Vec<LayerId> = doc
                    .layers()
                    .iter()
                    .filter(|l| {
                        l.kind == LayerKind::Image
                            && !doc.is_layer_effectively_locked(l.id)
                            && doc.is_layer_effectively_visible(l.id)
                    })
                    .map(|l| l.id)
                    .collect();
                if ids.is_empty() {
                    return Err(SpriteError::InvalidArgument {
                        message: "No unlocked visible image layers on current frame".into(),
                    });
                }
                let mut seen: HashSet<(LayerId, usize)> = HashSet::new();
                for lid in ids {
                    let src = doc.resolve_cel_source_frame(lid, active_frame)?;
                    if !seen.insert((lid, src)) {
                        continue;
                    }
                    {
                        let buf = doc.ensure_editable_cel_buffer(lid, src)?;
                        apply_fx(buf, pfx, selection);
                    }
                    doc.coerce_cel(lid, src);
                }
            }
            "all_frames" => {
                // Validate active layer is an unlocked visible image layer before iterating
                let _ = doc.ensure_editable_cel_buffer(active_layer, active_frame)?;
                let mut seen_frames: HashSet<usize> = HashSet::new();
                for f in 0..doc.frame_count() {
                    let src = doc.resolve_cel_source_frame(active_layer, f)?;
                    if !seen_frames.insert(src) {
                        continue;
                    }
                    {
                        let buf = doc.ensure_editable_cel_buffer(active_layer, src)?;
                        apply_fx(buf, pfx, selection);
                    }
                    doc.coerce_cel(active_layer, src);
                }
            }
            "sprite" => {
                let ids: Vec<LayerId> = doc
                    .layers()
                    .iter()
                    .filter(|l| {
                        l.kind == LayerKind::Image
                            && !doc.is_layer_effectively_locked(l.id)
                            && doc.is_layer_effectively_visible(l.id)
                    })
                    .map(|l| l.id)
                    .collect();
                if ids.is_empty() {
                    return Err(SpriteError::InvalidArgument {
                        message: "No unlocked visible image layers in sprite".into(),
                    });
                }
                let mut seen: HashSet<(LayerId, usize)> = HashSet::new();
                for lid in ids {
                    for f in 0..doc.frame_count() {
                        let src = doc.resolve_cel_source_frame(lid, f)?;
                        if !seen.insert((lid, src)) {
                            continue;
                        }
                        {
                            let buf = doc.ensure_editable_cel_buffer(lid, src)?;
                            apply_fx(buf, pfx, selection);
                        }
                        doc.coerce_cel(lid, src);
                    }
                }
            }
            _ => {
                {
                    let buf = doc.ensure_editable_cel_buffer(active_layer, active_frame)?;
                    apply_fx(buf, pfx, selection);
                }
                doc.coerce_cel(active_layer, active_frame);
            }
        }
        Ok(())
    }

    pub fn preview_fx_rgba(&self, fx_json: &str, scope: &str) -> Result<Vec<u8>, SpriteError> {
        let req: FxRequest = serde_json::from_str(fx_json).map_err(|e| SpriteError::InvalidArgument {
            message: format!("Invalid FX JSON: {e}"),
        })?;
        let pfx = req.to_pixel_fx()?;
        let mut preview_doc = self.doc.clone();
        let _ = Self::apply_fx_with_scope(&mut preview_doc, &pfx, scope, Some(&self.selection));
        Ok(preview_doc
            .composite_frame(self.doc.active_frame, false)
            .raw_rgba()
            .to_vec())
    }

    pub fn apply_fx(&mut self, fx_json: &str, scope: &str) -> Result<(), SpriteError> {
        let req: FxRequest = serde_json::from_str(fx_json).map_err(|e| SpriteError::InvalidArgument {
            message: format!("Invalid FX JSON: {e}"),
        })?;
        let pfx = req.to_pixel_fx()?;
        Self::apply_fx_with_scope(&mut self.doc, &pfx, scope, Some(&self.selection))?;
        self.history.record("Apply PixelFX", &self.doc);
        Ok(())
    }

    // --- Sprite / Layer / Frame / Palette Mutations ---

    pub fn flip(&mut self, horizontal: bool, scope: &str) -> Result<(), SpriteError> {
        if let Some(fl) = &mut self.floating {
            if horizontal {
                fl.flip_horizontal();
            } else {
                fl.flip_vertical();
            }
            return Ok(());
        }
        if scope == "sprite" {
            let ids: Vec<LayerId> = self
                .doc
                .layers()
                .iter()
                .filter(|l| {
                    l.kind == LayerKind::Image
                        && !self.doc.is_layer_effectively_locked(l.id)
                        && self.doc.is_layer_effectively_visible(l.id)
                })
                .map(|l| l.id)
                .collect();
            let mut seen: HashSet<(LayerId, usize)> = HashSet::new();
            for lid in ids {
                for f in 0..self.doc.frame_count() {
                    let src = self.doc.resolve_cel_source_frame(lid, f)?;
                    if !seen.insert((lid, src)) {
                        continue;
                    }
                    if let Ok(buf) = self.doc.ensure_editable_cel_buffer(lid, src) {
                        if horizontal {
                            buf.flip_horizontal();
                        } else {
                            buf.flip_vertical();
                        }
                    }
                }
            }
        } else {
            let buf = self
                .doc
                .ensure_editable_cel_buffer(self.doc.active_layer_id, self.doc.active_frame)?;
            if horizontal {
                buf.flip_horizontal();
            } else {
                buf.flip_vertical();
            }
        }
        self.history.record(
            if horizontal { "Flip Horizontal" } else { "Flip Vertical" },
            &self.doc,
        );
        Ok(())
    }

    pub fn rotate_90(&mut self, clockwise: bool, scope: &str) -> Result<(), SpriteError> {
        if scope == "cel" && self.doc.width() == self.doc.height() {
            let buf = self
                .doc
                .ensure_editable_cel_buffer(self.doc.active_layer_id, self.doc.active_frame)?;
            if clockwise {
                buf.rotate_90_cw();
            } else {
                buf.rotate_90_ccw();
            }
        } else {
            let old_w = self.doc.width();
            let old_h = self.doc.height();
            let new_w = old_h;
            let new_h = old_w;
            let prev_active_layer = self.doc.active_layer_id;
            let prev_active_frame = self.doc.active_frame;
            let prev_symmetry = self.doc.symmetry;
            let prev_tiled = self.doc.tiled_mode;
            let prev_onion = self.doc.onion_skin;

            let mut rotated_layers = self.doc.layers().to_vec();
            for layer in &mut rotated_layers {
                for cel in &mut layer.cels {
                    match &mut cel.data {
                        CelData::Image(buf) => {
                            if clockwise {
                                buf.rotate_90_cw();
                            } else {
                                buf.rotate_90_ccw();
                            }
                        }
                        CelData::Tilemap(grid) => {
                            *grid = grid.rotate_90(clockwise);
                        }
                        CelData::Empty | CelData::Linked { .. } => {}
                    }
                }
                if let Some(ref_img) = &mut layer.reference {
                    if clockwise {
                        ref_img.buffer.rotate_90_cw();
                    } else {
                        ref_img.buffer.rotate_90_ccw();
                    }
                }
            }

            let mut rotated_tilesets = self.doc.tilesets().to_vec();
            for ts in &mut rotated_tilesets {
                std::mem::swap(&mut ts.tile_width, &mut ts.tile_height);
                for tb in &mut ts.tiles {
                    if clockwise {
                        tb.rotate_90_cw();
                    } else {
                        tb.rotate_90_ccw();
                    }
                }
            }

            let mut rotated_slices = self.doc.slices().to_vec();
            for s in &mut rotated_slices {
                let sx = s.key.x;
                let sy = s.key.y;
                let sw = s.key.width;
                let sh = s.key.height;
                if clockwise {
                    s.key.x = (old_h as i32).saturating_sub(sy.saturating_add(sh as i32));
                    s.key.y = sx;
                } else {
                    s.key.x = sy;
                    s.key.y = (old_w as i32).saturating_sub(sx.saturating_add(sw as i32));
                }
                s.key.width = sh;
                s.key.height = sw;
                if let Some((cx, cy, cw, ch)) = s.key.center {
                    if clockwise {
                        s.key.center = Some((
                            (sh as i32).saturating_sub(cy.saturating_add(ch as i32)),
                            cx,
                            ch,
                            cw,
                        ));
                    } else {
                        s.key.center = Some((
                            cy,
                            (sw as i32).saturating_sub(cx.saturating_add(cw as i32)),
                            ch,
                            cw,
                        ));
                    }
                }
                if let Some((px, py)) = s.key.pivot {
                    if clockwise {
                        s.key.pivot = Some(((sh as i32).saturating_sub(py), px));
                    } else {
                        s.key.pivot = Some((py, (sw as i32).saturating_sub(px)));
                    }
                }
            }

            self.doc = Document::from_decoded_parts(
                self.doc.name.clone(),
                new_w,
                new_h,
                (self.doc.pixel_aspect.1, self.doc.pixel_aspect.0),
                self.doc.color_mode,
                self.doc.palette.clone(),
                rotated_layers,
                self.doc.frames().to_vec(),
                self.doc.tags().to_vec(),
                rotated_slices,
                rotated_tilesets,
                self.doc.grid,
            )?;
            if self.doc.layer(prev_active_layer).is_some() {
                self.doc.active_layer_id = prev_active_layer;
            }
            if prev_active_frame < self.doc.frame_count() {
                self.doc.active_frame = prev_active_frame;
            }
            self.doc.symmetry.horizontal = prev_symmetry.vertical;
            self.doc.symmetry.vertical = prev_symmetry.horizontal;
            self.doc.symmetry.diagonal = prev_symmetry.diagonal;
            self.doc.tiled_mode = match prev_tiled {
                TiledMode::X => TiledMode::Y,
                TiledMode::Y => TiledMode::X,
                other => other,
            };
            self.doc.onion_skin = prev_onion;
            self.sync_selection_dimensions();
        }
        self.history.record(
            if clockwise { "Rotate 90° CW" } else { "Rotate 90° CCW" },
            &self.doc,
        );
        Ok(())
    }

    pub fn resize_canvas(&mut self, width: u32, height: u32, offset_x: i32, offset_y: i32) -> Result<(), SpriteError> {
        self.doc.resize_canvas(width, height, offset_x, offset_y)?;
        self.sync_selection_dimensions();
        self.history.record("Canvas Size", &self.doc);
        Ok(())
    }

    pub fn resize_sprite(&mut self, width: u32, height: u32) -> Result<(), SpriteError> {
        self.doc.resize_sprite_nearest(width, height)?;
        self.sync_selection_dimensions();
        self.history.record("Resize Sprite", &self.doc);
        Ok(())
    }

    pub fn trim_sprite(&mut self) -> Result<(), SpriteError> {
        let mut min_x = self.doc.width();
        let mut min_y = self.doc.height();
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        let mut any = false;
        for f in 0..self.doc.frame_count() {
            if let Some((bx, by, bw, bh)) = self.doc.composite_frame(f, false).trim_bounds() {
                any = true;
                min_x = min_x.min(bx);
                min_y = min_y.min(by);
                max_x = max_x.max(bx + bw - 1);
                max_y = max_y.max(by + bh - 1);
            }
        }
        if any {
            let nw = (max_x - min_x + 1).max(1);
            let nh = (max_y - min_y + 1).max(1);
            self.doc.resize_canvas(nw, nh, -(min_x as i32), -(min_y as i32))?;
            self.sync_selection_dimensions();
            self.history.record("Trim Sprite", &self.doc);
        }
        Ok(())
    }

    pub fn set_color_mode(&mut self, mode_str: &str) {
        self.doc.set_color_mode(parse_color_mode(mode_str));
        self.history.record("Change Color Mode", &self.doc);
    }

    // --- Export Helpers ---

    pub fn export_aseprite(&self) -> Result<Vec<u8>, SpriteError> {
        encode_aseprite(&self.doc)
    }

    pub fn save_project(&self) -> Result<Vec<u8>, SpriteError> {
        save_project_bytes(&self.doc)
    }

    pub fn export_png(&self, frame: usize, scale: u32) -> Result<Vec<u8>, SpriteError> {
        let comp = self.doc.composite_frame(frame, false);
        encode_png_canvas(&comp, scale.clamp(1, 32))
    }

    pub fn export_gif(&self, scale: u32, repeat_infinite: bool, tag_id: Option<u32>) -> Result<Vec<u8>, SpriteError> {
        encode_gif(
            &self.doc,
            &GifExportOptions {
                scale: scale.clamp(1, 16),
                repeat_infinite,
                tag_id,
            },
        )
    }

    pub fn export_svg(&self, frame: usize, scale: u32) -> String {
        export_svg(&self.doc.composite_frame(frame, false), scale.clamp(1, 32))
    }

    pub fn get_state_json(&self) -> String {
        let color_mode_str = match self.doc.color_mode {
            ColorMode::Rgba => "rgba",
            ColorMode::Grayscale => "grayscale",
            ColorMode::Indexed { .. } => "indexed",
        };
        let tiled_str = match self.doc.tiled_mode {
            TiledMode::None => "none",
            TiledMode::X => "x",
            TiledMode::Y => "y",
            TiledMode::Both => "both",
        };

        let layers_json: Vec<_> = self
            .doc
            .layers()
            .iter()
            .map(|l| {
                let (kind_str, ts_id) = match l.kind {
                    LayerKind::Image => ("image", None),
                    LayerKind::Group => ("group", None),
                    LayerKind::Tilemap { tileset_id } => ("tilemap", Some(tileset_id)),
                    LayerKind::Reference => ("reference", None),
                };
                let cels_json: Vec<_> = l
                    .cels
                    .iter()
                    .enumerate()
                    .map(|(f_idx, c)| {
                        let (ckind, src_frame, non_empty) = match &c.data {
                            CelData::Empty => ("empty", None, false),
                            CelData::Image(buf) => ("image", None, !buf.is_empty()),
                            CelData::Linked { source_frame } => ("linked", Some(*source_frame), true),
                            CelData::Tilemap(grid) => (
                                "tilemap",
                                None,
                                grid.cells.iter().any(|cell| cell.index != 0),
                            ),
                        };
                        json!({
                            "frame": f_idx,
                            "kind": ckind,
                            "sourceFrame": src_frame,
                            "opacity": c.opacity,
                            "zIndex": c.z_index,
                            "x": c.x,
                            "y": c.y,
                            "nonEmpty": non_empty
                        })
                    })
                    .collect();

                json!({
                    "id": l.id,
                    "name": l.name,
                    "kind": kind_str,
                    "parentId": l.parent_id,
                    "visible": l.visible,
                    "locked": l.locked,
                    "continuous": l.continuous,
                    "collapsed": l.collapsed,
                    "opacity": l.opacity,
                    "blendMode": format!("{:?}", l.blend_mode),
                    "tilesetId": ts_id,
                    "cels": cels_json
                })
            })
            .collect();

        let frames_json: Vec<_> = self
            .doc
            .frames()
            .iter()
            .enumerate()
            .map(|(i, f)| json!({ "index": i, "durationMs": f.duration_ms }))
            .collect();

        let tags_json: Vec<_> = self
            .doc
            .tags()
            .iter()
            .map(|t| {
                json!({
                    "id": t.id,
                    "name": t.name,
                    "from": t.from,
                    "to": t.to,
                    "direction": format!("{:?}", t.direction),
                    "color": t.color.to_hex(false),
                    "repeat": t.repeat
                })
            })
            .collect();

        let slices_json: Vec<_> = self
            .doc
            .slices()
            .iter()
            .map(|s| {
                json!({
                    "id": s.id,
                    "name": s.name,
                    "color": s.color.to_hex(false),
                    "x": s.key.x,
                    "y": s.key.y,
                    "width": s.key.width,
                    "height": s.key.height,
                    "center": s.key.center,
                    "pivot": s.key.pivot
                })
            })
            .collect();

        let tilesets_json: Vec<_> = self
            .doc
            .tilesets()
            .iter()
            .map(|ts| {
                json!({
                    "id": ts.id,
                    "name": ts.name,
                    "tileWidth": ts.tile_width,
                    "tileHeight": ts.tile_height,
                    "tileCount": ts.tiles.len()
                })
            })
            .collect();

        let sel_active = !self.selection.is_empty();
        let sel_bounds = self.selection.bounds();
        let sel_segments = if sel_active {
            self.selection.marching_ants_segments()
        } else {
            Vec::new()
        };

        let floating_json = self.floating.as_ref().map(|fl| {
            let alg_str = match fl.algorithm {
                RotationAlgorithm::RotSprite => "RotSprite",
                RotationAlgorithm::NearestNeighbor => "Nearest",
            };
            json!({
                "x": fl.x,
                "y": fl.y,
                "width": fl.source.width(),
                "height": fl.source.height(),
                "scaleX": fl.scale_x,
                "scaleY": fl.scale_y,
                "angleDeg": fl.angle_deg,
                "algorithm": alg_str
            })
        });

        let palette_colors: Vec<String> = self
            .doc
            .palette
            .colors()
            .iter()
            .map(|c| c.to_hex(true))
            .collect();

        json!({
            "name": self.doc.name,
            "width": self.doc.width(),
            "height": self.doc.height(),
            "colorMode": color_mode_str,
            "pixelAspect": [self.doc.pixel_aspect.0, self.doc.pixel_aspect.1],
            "activeLayerId": self.doc.active_layer_id,
            "activeFrame": self.doc.active_frame,
            "symmetry": {
                "horizontal": self.doc.symmetry.horizontal,
                "vertical": self.doc.symmetry.vertical,
                "diagonal": self.doc.symmetry.diagonal,
                "xAxis": self.doc.symmetry.x_axis,
                "yAxis": self.doc.symmetry.y_axis
            },
            "tiledMode": tiled_str,
            "grid": {
                "pixelGridVisible": self.doc.grid.pixel_grid_visible,
                "tileGridVisible": self.doc.grid.tile_grid_visible,
                "snapToGrid": self.doc.grid.snap_to_grid,
                "gridWidth": self.doc.grid.grid_width,
                "gridHeight": self.doc.grid.grid_height,
                "offsetX": self.doc.grid.offset_x,
                "offsetY": self.doc.grid.offset_y
            },
            "onionSkin": {
                "enabled": self.doc.onion_skin.enabled,
                "prevFrames": self.doc.onion_skin.prev_frames,
                "nextFrames": self.doc.onion_skin.next_frames,
                "baseOpacity": self.doc.onion_skin.base_opacity,
                "tintMode": format!("{:?}", self.doc.onion_skin.tint_mode),
                "inFront": self.doc.onion_skin.in_front
            },
            "palette": {
                "name": self.doc.palette.name,
                "colors": palette_colors
            },
            "layers": layers_json,
            "frames": frames_json,
            "tags": tags_json,
            "slices": slices_json,
            "tilesets": tilesets_json,
            "selection": {
                "active": sel_active,
                "bounds": sel_bounds,
                "segments": sel_segments
            },
            "floating": floating_json,
            "hasCustomStamp": self.custom_stamp.is_some(),
            "canUndo": self.history.can_undo(),
            "canRedo": self.history.can_redo(),
            "historyIndex": self.history.current_index(),
            "history": self.history.entries_meta()
        })
        .to_string()
    }
}

fn parse_color_mode(s: &str) -> ColorMode {
    match s.to_ascii_lowercase().as_str() {
        "grayscale" | "gray" => ColorMode::Grayscale,
        "indexed" => ColorMode::Indexed {
            transparent_index: 0,
        },
        _ => ColorMode::Rgba,
    }
}

fn parse_blend_mode(s: &str) -> BlendMode {
    for mode in BlendMode::ALL {
        if format!("{mode:?}").eq_ignore_ascii_case(s) {
            return mode;
        }
    }
    BlendMode::Normal
}

fn js_err(err: SpriteError) -> JsValue {
    JsValue::from_str(&err.to_string())
}

// ============================================================================
// #[wasm_bindgen] Public Exports
// ============================================================================

#[wasm_bindgen]
pub fn engine_version() -> String {
    sprite_core::ENGINE_VERSION.to_string()
}

#[wasm_bindgen]
pub fn generate_shading_ramp_json(base_hex: &str, steps: usize) -> Result<String, JsValue> {
    let base = Rgba::from_hex(base_hex).map_err(js_err)?;
    let ramp: Vec<String> = base
        .pixel_art_shading_ramp(steps)
        .into_iter()
        .map(|c| c.to_hex(true))
        .collect();
    serde_json::to_string(&ramp).map_err(|e| JsValue::from_str(&e.to_string()))
}

#[wasm_bindgen]
pub fn color_harmonies_json(base_hex: &str) -> Result<String, JsValue> {
    let base = Rgba::from_hex(base_hex).map_err(js_err)?;
    let comp = base.complementary().to_hex(true);
    let tri = base.triadic();
    let ana = base.analogous();
    let split = base.split_complementary();
    Ok(json!({
        "complementary": [comp],
        "triadic": [tri[0].to_hex(true), tri[1].to_hex(true)],
        "analogous": [ana[0].to_hex(true), ana[1].to_hex(true)],
        "splitComplementary": [split[0].to_hex(true), split[1].to_hex(true)]
    })
    .to_string())
}

#[wasm_bindgen]
pub struct WasmSpritesheetOutput {
    png_bytes: Vec<u8>,
    metadata_json: String,
    width: u32,
    height: u32,
}

#[wasm_bindgen]
impl WasmSpritesheetOutput {
    pub fn png_bytes(&self) -> Vec<u8> {
        self.png_bytes.clone()
    }

    pub fn metadata_json(&self) -> String {
        self.metadata_json.clone()
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }
}

#[wasm_bindgen]
pub struct WasmSpriteEngine {
    inner: EngineSession,
}

#[wasm_bindgen]
impl WasmSpriteEngine {
    #[wasm_bindgen(constructor)]
    pub fn new(name: &str, width: u32, height: u32, color_mode: &str) -> Result<Self, JsValue> {
        let inner = EngineSession::new(name, width, height, color_mode).map_err(js_err)?;
        Ok(Self { inner })
    }

    pub fn from_file_bytes(filename: &str, bytes: &[u8]) -> Result<Self, JsValue> {
        let inner = EngineSession::from_file_bytes(filename, bytes).map_err(js_err)?;
        Ok(Self { inner })
    }

    pub fn from_project_bytes(bytes: &[u8]) -> Result<Self, JsValue> {
        let inner = EngineSession::from_project_bytes(bytes).map_err(js_err)?;
        Ok(Self { inner })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_spritesheet_png(
        name: &str,
        png_bytes: &[u8],
        tile_w: u32,
        tile_h: u32,
        offset_x: u32,
        offset_y: u32,
        spacing_x: u32,
        spacing_y: u32,
        duration_ms: u16,
        skip_empty: bool,
    ) -> Result<Self, JsValue> {
        let inner = EngineSession::import_spritesheet_bytes(
            name,
            png_bytes,
            tile_w,
            tile_h,
            offset_x,
            offset_y,
            spacing_x,
            spacing_y,
            duration_ms,
            skip_empty,
        )
        .map_err(js_err)?;
        Ok(Self { inner })
    }

    pub fn width(&self) -> u32 {
        self.inner.width()
    }

    pub fn height(&self) -> u32 {
        self.inner.height()
    }

    pub fn frame_count(&self) -> usize {
        self.inner.frame_count()
    }

    pub fn get_state_json(&self) -> String {
        self.inner.get_state_json()
    }

    pub fn set_document_name(&mut self, name: &str) {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            self.inner.doc.name = trimmed.to_string();
        }
    }

    pub fn render_viewport_rgba(&self, include_overlays: bool) -> Vec<u8> {
        self.inner.render_viewport_rgba(include_overlays)
    }

    pub fn render_frame_rgba(&self, frame: usize) -> Vec<u8> {
        self.inner.render_frame_rgba(frame)
    }

    pub fn sample_color(&self, x: i32, y: i32, merged: bool) -> String {
        self.inner.sample_color(x, y, merged)
    }

    // --- Pointer Lifecycle ---

    pub fn begin_pointer(
        &mut self,
        x: i32,
        y: i32,
        config_json: &str,
        shift_held: bool,
    ) -> Result<(), JsValue> {
        self.inner
            .begin_pointer(x, y, config_json, shift_held)
            .map_err(js_err)
    }

    pub fn continue_pointer(&mut self, x: i32, y: i32, shift_held: bool) -> Result<(), JsValue> {
        self.inner.continue_pointer(x, y, shift_held).map_err(js_err)
    }

    pub fn end_pointer(&mut self) -> Result<(), JsValue> {
        self.inner.end_pointer().map_err(js_err)
    }

    // --- History ---

    pub fn undo(&mut self) -> bool {
        self.inner.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.inner.redo()
    }

    pub fn jump_history(&mut self, index: usize) -> bool {
        self.inner.jump_history(index)
    }

    // --- Selection & Transform ---

    pub fn select_all(&mut self) {
        self.inner.select_all();
    }

    pub fn deselect(&mut self) -> Result<(), JsValue> {
        self.inner.deselect().map_err(js_err)
    }

    pub fn invert_selection(&mut self) {
        self.inner.invert_selection();
    }

    pub fn modify_selection(&mut self, op: &str, amount: u32) {
        self.inner.modify_selection(op, amount);
    }

    pub fn copy_selection(&mut self, merged: bool) -> Result<(), JsValue> {
        self.inner.copy_selection(merged).map_err(js_err)
    }

    pub fn cut_selection(&mut self) -> Result<(), JsValue> {
        self.inner.cut_selection().map_err(js_err)
    }

    pub fn paste_clipboard(&mut self) -> Result<(), JsValue> {
        self.inner.paste_clipboard().map_err(js_err)
    }

    pub fn delete_selection_pixels(&mut self) -> Result<(), JsValue> {
        self.inner.delete_selection_pixels().map_err(js_err)
    }

    pub fn update_floating_transform(
        &mut self,
        x: i32,
        y: i32,
        scale_x: f32,
        scale_y: f32,
        angle_deg: f32,
        algorithm: &str,
    ) -> Result<(), JsValue> {
        self.inner
            .update_floating_transform(x, y, scale_x, scale_y, angle_deg, algorithm)
            .map_err(js_err)
    }

    pub fn commit_floating(&mut self) -> Result<(), JsValue> {
        self.inner.commit_floating().map_err(js_err)
    }

    pub fn cancel_floating(&mut self) {
        self.inner.cancel_floating();
    }

    pub fn capture_brush_from_selection(&mut self) -> Result<(), JsValue> {
        self.inner.capture_brush_from_selection().map_err(js_err)
    }

    pub fn clear_custom_brush(&mut self) {
        self.inner.clear_custom_brush();
    }

    // --- Layers ---

    pub fn set_active_layer(&mut self, layer_id: u32) -> Result<(), JsValue> {
        if self.inner.doc.layer(layer_id).is_none() {
            return Err(js_err(SpriteError::LayerNotFound { layer_id }));
        }
        self.inner.doc.active_layer_id = layer_id;
        Ok(())
    }

    pub fn add_image_layer(&mut self, name: &str, parent_id: Option<u32>) -> Result<u32, JsValue> {
        let id = self.inner.doc.add_image_layer(name, parent_id).map_err(js_err)?;
        self.inner.history.record("New Layer", &self.inner.doc);
        Ok(id)
    }

    pub fn add_group_layer(&mut self, name: &str, parent_id: Option<u32>) -> Result<u32, JsValue> {
        let id = self.inner.doc.add_group_layer(name, parent_id).map_err(js_err)?;
        self.inner.history.record("New Group", &self.inner.doc);
        Ok(id)
    }

    pub fn add_tilemap_layer(&mut self, name: &str, tile_w: u32, tile_h: u32) -> Result<u32, JsValue> {
        let (lid, ts_id) = self
            .inner
            .doc
            .add_tilemap_layer(name, tile_w, tile_h, None)
            .map_err(js_err)?;
        // Seed one solid starter tile so the user can paint immediately
        let mut starter = CanvasBuffer::new(tile_w, tile_h).map_err(js_err)?;
        for y in 0..tile_h as i32 {
            for x in 0..tile_w as i32 {
                let border = x == 0 || y == 0 || x == tile_w as i32 - 1 || y == tile_h as i32 - 1;
                starter.set_pixel(
                    x,
                    y,
                    if border {
                        Rgba::new(99, 102, 241, 255)
                    } else {
                        Rgba::new(55, 48, 163, 255)
                    },
                );
            }
        }
        let _ = self.inner.doc.add_tile_to_tileset(ts_id, starter);
        self.inner.history.record("New Tilemap Layer", &self.inner.doc);
        Ok(lid)
    }

    pub fn capture_selection_to_tileset(&mut self, tileset_id: u32) -> Result<u32, JsValue> {
        let ts = self
            .inner
            .doc
            .tileset(tileset_id)
            .ok_or_else(|| js_err(SpriteError::TilesetNotFound { tileset_id }))?;
        let (tw, th) = (ts.tile_width, ts.tile_height);
        let (bx, by) = self
            .inner
            .selection
            .bounds()
            .map(|(x, y, _, _)| (x, y))
            .unwrap_or((0, 0));
        let comp = self.inner.doc.composite_frame(self.inner.doc.active_frame, false);
        let cropped = comp.crop(bx, by, tw, th).map_err(js_err)?;
        let idx = self
            .inner
            .doc
            .add_tile_to_tileset(tileset_id, cropped)
            .map_err(js_err)?;
        self.inner.history.record("Add Tile to Tileset", &self.inner.doc);
        Ok(idx)
    }

    pub fn render_tile_rgba(&self, tileset_id: u32, tile_index: usize) -> Result<Vec<u8>, JsValue> {
        let ts = self
            .inner
            .doc
            .tileset(tileset_id)
            .ok_or_else(|| js_err(SpriteError::TilesetNotFound { tileset_id }))?;
        let tile = ts.tiles.get(tile_index).ok_or_else(|| {
            JsValue::from_str(&format!("Tile index {tile_index} out of bounds"))
        })?;
        Ok(tile.raw_rgba().to_vec())
    }

    pub fn add_reference_png(&mut self, name: &str, png_bytes: &[u8]) -> Result<u32, JsValue> {
        let buffer = decode_png_canvas(png_bytes).map_err(js_err)?;
        let id = self
            .inner
            .doc
            .add_reference_layer(name, ReferenceImage { buffer })
            .map_err(js_err)?;
        self.inner.history.record("Add Reference Layer", &self.inner.doc);
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_layer_props(
        &mut self,
        layer_id: u32,
        name: Option<String>,
        visible: Option<bool>,
        locked: Option<bool>,
        continuous: Option<bool>,
        collapsed: Option<bool>,
        opacity: Option<u8>,
        blend_mode: Option<String>,
    ) -> Result<(), JsValue> {
        let layer = self
            .inner
            .doc
            .layer_mut(layer_id)
            .ok_or_else(|| js_err(SpriteError::LayerNotFound { layer_id }))?;
        if let Some(n) = name {
            layer.name = n;
        }
        if let Some(v) = visible {
            layer.visible = v;
        }
        if let Some(lk) = locked {
            layer.locked = lk;
        }
        if let Some(ct) = continuous {
            layer.continuous = ct;
        }
        if let Some(col) = collapsed {
            layer.collapsed = col;
        }
        if let Some(op) = opacity {
            layer.opacity = op;
        }
        if let Some(bm) = blend_mode {
            layer.blend_mode = parse_blend_mode(&bm);
        }
        self.inner.history.record("Layer Properties", &self.inner.doc);
        Ok(())
    }

    pub fn duplicate_layer(&mut self, layer_id: u32) -> Result<u32, JsValue> {
        let id = self.inner.doc.duplicate_layer(layer_id).map_err(js_err)?;
        self.inner.history.record("Duplicate Layer", &self.inner.doc);
        Ok(id)
    }

    pub fn delete_layer(&mut self, layer_id: u32) -> Result<(), JsValue> {
        self.inner.doc.delete_layer(layer_id).map_err(js_err)?;
        self.inner.history.record("Delete Layer", &self.inner.doc);
        Ok(())
    }

    pub fn move_layer(&mut self, layer_id: u32, new_index: usize) -> Result<(), JsValue> {
        self.inner.doc.move_layer(layer_id, new_index).map_err(js_err)?;
        self.inner.history.record("Reorder Layer", &self.inner.doc);
        Ok(())
    }

    pub fn merge_layer_down(&mut self, layer_id: u32) -> Result<u32, JsValue> {
        let id = self.inner.doc.merge_layer_down(layer_id).map_err(js_err)?;
        self.inner.history.record("Merge Down", &self.inner.doc);
        Ok(id)
    }

    pub fn flatten_layers(&mut self) -> Result<u32, JsValue> {
        let id = self.inner.doc.flatten_visible_layers().map_err(js_err)?;
        self.inner.history.record("Flatten Visible", &self.inner.doc);
        Ok(id)
    }

    // --- Frames, Cels, Tags & Slices ---

    pub fn set_active_frame(&mut self, frame: usize) -> Result<(), JsValue> {
        if frame >= self.inner.doc.frame_count() {
            return Err(js_err(SpriteError::FrameOutOfRange {
                frame,
                total: self.inner.doc.frame_count(),
            }));
        }
        self.inner.doc.active_frame = frame;
        Ok(())
    }

    pub fn add_frame(&mut self, duration_ms: u16) -> Result<usize, JsValue> {
        let idx = self.inner.doc.add_frame(duration_ms).map_err(js_err)?;
        self.inner.history.record("Add Frame", &self.inner.doc);
        Ok(idx)
    }

    pub fn duplicate_frame(&mut self, frame: usize) -> Result<usize, JsValue> {
        let idx = self.inner.doc.duplicate_frame(frame).map_err(js_err)?;
        self.inner.history.record("Duplicate Frame", &self.inner.doc);
        Ok(idx)
    }

    pub fn delete_frame(&mut self, frame: usize) -> Result<(), JsValue> {
        self.inner.doc.delete_frame(frame).map_err(js_err)?;
        self.inner.history.record("Delete Frame", &self.inner.doc);
        Ok(())
    }

    pub fn set_frame_duration(&mut self, frame: usize, duration_ms: u16) -> Result<(), JsValue> {
        self.inner
            .doc
            .set_frame_duration(frame, duration_ms)
            .map_err(js_err)?;
        self.inner.history.record("Frame Duration", &self.inner.doc);
        Ok(())
    }

    pub fn link_cels(&mut self, layer_id: u32, frames: &[usize]) -> Result<(), JsValue> {
        self.inner.doc.link_cels(layer_id, frames).map_err(js_err)?;
        self.inner.history.record("Link Cels", &self.inner.doc);
        Ok(())
    }

    pub fn unlink_cel(&mut self, layer_id: u32, frame: usize) -> Result<(), JsValue> {
        self.inner.doc.unlink_cel(layer_id, frame).map_err(js_err)?;
        self.inner.history.record("Unlink Cel", &self.inner.doc);
        Ok(())
    }

    pub fn clear_cel(&mut self, layer_id: u32, frame: usize) -> Result<(), JsValue> {
        self.inner.doc.clear_cel(layer_id, frame).map_err(js_err)?;
        self.inner.history.record("Clear Cel", &self.inner.doc);
        Ok(())
    }

    pub fn set_cel_props(
        &mut self,
        layer_id: u32,
        frame: usize,
        opacity: Option<u8>,
        z_index: Option<i16>,
    ) -> Result<(), JsValue> {
        self.inner
            .doc
            .set_cel_properties(layer_id, frame, opacity, z_index, None)
            .map_err(js_err)?;
        self.inner.history.record("Cel Properties", &self.inner.doc);
        Ok(())
    }

    pub fn add_frame_tag(
        &mut self,
        name: &str,
        from: usize,
        to: usize,
        direction: &str,
        color_hex: &str,
    ) -> Result<u32, JsValue> {
        let dir = match direction.to_ascii_lowercase().as_str() {
            "reverse" => PlaybackDirection::Reverse,
            "pingpong" => PlaybackDirection::PingPong,
            "pingpongreverse" | "pingpong_reverse" => PlaybackDirection::PingPongReverse,
            _ => PlaybackDirection::Forward,
        };
        let color = Rgba::from_hex(color_hex).unwrap_or(Rgba::new(99, 102, 241, 255));
        let id = self
            .inner
            .doc
            .add_frame_tag(name, from, to, dir, color)
            .map_err(js_err)?;
        self.inner.history.record("Add Frame Tag", &self.inner.doc);
        Ok(id)
    }

    pub fn remove_frame_tag(&mut self, tag_id: u32) {
        self.inner.doc.remove_frame_tag(tag_id);
        self.inner.history.record("Remove Frame Tag", &self.inner.doc);
    }

    pub fn playback_sequence(&self, tag_id: Option<u32>) -> Result<Vec<usize>, JsValue> {
        self.inner.doc.playback_sequence(tag_id).map_err(js_err)
    }

    pub fn remove_slice(&mut self, slice_id: u32) {
        self.inner.doc.remove_slice(slice_id);
        self.inner.history.record("Delete Slice", &self.inner.doc);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_slice(
        &mut self,
        id: u32,
        name: &str,
        color_hex: &str,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        has_9slice: bool,
        cx: i32,
        cy: i32,
        cw: u32,
        ch: u32,
        px: i32,
        py: i32,
    ) -> Result<(), JsValue> {
        let color = Rgba::from_hex(color_hex).unwrap_or(Rgba::new(56, 189, 248, 255));
        self.inner
            .doc
            .update_slice(Slice {
                id,
                name: name.to_string(),
                color,
                key: SliceKey {
                    x,
                    y,
                    width: w.max(1),
                    height: h.max(1),
                    center: if has_9slice {
                        Some((cx, cy, cw.max(1), ch.max(1)))
                    } else {
                        None
                    },
                    pivot: Some((px, py)),
                },
            })
            .map_err(js_err)?;
        self.inner.history.record("Edit Slice", &self.inner.doc);
        Ok(())
    }

    // --- Guides, Symmetry, Tiled Mode, Onion Skin & Palette ---

    pub fn set_symmetry(&mut self, horizontal: bool, vertical: bool, diagonal: bool, x_axis: f32, y_axis: f32) {
        self.inner.doc.symmetry.horizontal = horizontal;
        self.inner.doc.symmetry.vertical = vertical;
        self.inner.doc.symmetry.diagonal = diagonal;
        self.inner.doc.symmetry.x_axis = x_axis.clamp(0.5, self.inner.width() as f32 - 0.5);
        self.inner.doc.symmetry.y_axis = y_axis.clamp(0.5, self.inner.height() as f32 - 0.5);
    }

    pub fn set_tiled_mode(&mut self, mode: &str) {
        self.inner.doc.tiled_mode = match mode.to_ascii_lowercase().as_str() {
            "x" => TiledMode::X,
            "y" => TiledMode::Y,
            "both" => TiledMode::Both,
            _ => TiledMode::None,
        };
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_grid(
        &mut self,
        pixel_grid: bool,
        tile_grid: bool,
        snap: bool,
        grid_w: u32,
        grid_h: u32,
        off_x: i32,
        off_y: i32,
    ) {
        self.inner.doc.grid.pixel_grid_visible = pixel_grid;
        self.inner.doc.grid.tile_grid_visible = tile_grid;
        self.inner.doc.grid.snap_to_grid = snap;
        self.inner.doc.grid.grid_width = grid_w.clamp(1, 512);
        self.inner.doc.grid.grid_height = grid_h.clamp(1, 512);
        self.inner.doc.grid.offset_x = off_x;
        self.inner.doc.grid.offset_y = off_y;
    }

    pub fn set_onion_skin(
        &mut self,
        enabled: bool,
        prev_frames: usize,
        next_frames: usize,
        opacity: u8,
        red_blue_tint: bool,
        in_front: bool,
    ) {
        self.inner.doc.set_onion_skin(
            enabled,
            prev_frames.min(8),
            next_frames.min(8),
            opacity,
            if red_blue_tint {
                TintMode::RedBlue
            } else {
                TintMode::Ghost
            },
            in_front,
        );
    }

    pub fn load_palette_preset(&mut self, preset_id: &str) -> Result<(), JsValue> {
        let pal = Palette::preset(preset_id).ok_or_else(|| {
            JsValue::from_str(&format!("Unknown palette preset '{preset_id}'"))
        })?;
        self.inner.doc.palette = pal;
        self.inner.history.record("Load Palette Preset", &self.inner.doc);
        Ok(())
    }

    pub fn set_palette_color(&mut self, index: usize, hex: &str) -> Result<(), JsValue> {
        let color = Rgba::from_hex(hex).map_err(js_err)?;
        self.inner.doc.palette.set(index, color).map_err(js_err)?;
        self.inner.history.record("Edit Palette Color", &self.inner.doc);
        Ok(())
    }

    pub fn add_palette_color(&mut self, hex: &str) -> Result<usize, JsValue> {
        let color = Rgba::from_hex(hex).map_err(js_err)?;
        let idx = self.inner.doc.palette.push(color);
        self.inner.history.record("Add Palette Color", &self.inner.doc);
        Ok(idx)
    }

    pub fn remove_palette_color(&mut self, index: usize) -> Result<(), JsValue> {
        self.inner.doc.palette.remove(index).map_err(js_err)?;
        self.inner.history.record("Remove Palette Color", &self.inner.doc);
        Ok(())
    }

    pub fn sort_palette(&mut self, by: &str) {
        let mode = match by.to_ascii_lowercase().as_str() {
            "hue" => PaletteSortBy::Hue,
            "saturation" => PaletteSortBy::Saturation,
            _ => PaletteSortBy::Luminance,
        };
        self.inner.doc.palette.sort(mode);
        self.inner.history.record("Sort Palette", &self.inner.doc);
    }

    pub fn palette_ramp(&mut self, from_idx: usize, to_idx: usize) -> Result<(), JsValue> {
        self.inner
            .doc
            .palette
            .generate_ramp(from_idx, to_idx)
            .map_err(js_err)?;
        self.inner.history.record("Palette Ramp", &self.inner.doc);
        Ok(())
    }

    pub fn quantize_palette_from_sprite(&mut self, max_colors: usize) {
        let comp = self.inner.doc.composite_frame(self.inner.doc.active_frame, false);
        self.inner.doc.palette = Palette::quantize_from_canvas(&comp, max_colors.clamp(2, 256));
        self.inner.history.record("Quantize Palette", &self.inner.doc);
    }

    pub fn export_palette_text(&self, format: &str) -> String {
        let fmt = match format.to_ascii_lowercase().as_str() {
            "pal" | "jasc" => PaletteFormat::JascPal,
            "hex" => PaletteFormat::Hex,
            _ => PaletteFormat::Gpl,
        };
        self.inner.doc.palette.export_text(fmt)
    }

    pub fn import_palette_text(&mut self, text: &str, format: &str) -> Result<(), JsValue> {
        let fmt = match format.to_ascii_lowercase().as_str() {
            "pal" | "jasc" => PaletteFormat::JascPal,
            "hex" => PaletteFormat::Hex,
            _ => PaletteFormat::Gpl,
        };
        self.inner.doc.palette = Palette::import_text(text, fmt).map_err(js_err)?;
        self.inner.history.record("Import Palette", &self.inner.doc);
        Ok(())
    }

    // --- FX, Transforms & Exporters ---

    pub fn preview_fx_rgba(&self, fx_json: &str, scope: &str) -> Result<Vec<u8>, JsValue> {
        self.inner.preview_fx_rgba(fx_json, scope).map_err(js_err)
    }

    pub fn apply_fx(&mut self, fx_json: &str, scope: &str) -> Result<(), JsValue> {
        self.inner.apply_fx(fx_json, scope).map_err(js_err)
    }

    pub fn flip(&mut self, horizontal: bool, scope: &str) -> Result<(), JsValue> {
        self.inner.flip(horizontal, scope).map_err(js_err)
    }

    pub fn rotate_90(&mut self, clockwise: bool, scope: &str) -> Result<(), JsValue> {
        self.inner.rotate_90(clockwise, scope).map_err(js_err)
    }

    pub fn resize_canvas(
        &mut self,
        width: u32,
        height: u32,
        offset_x: i32,
        offset_y: i32,
    ) -> Result<(), JsValue> {
        self.inner
            .resize_canvas(width, height, offset_x, offset_y)
            .map_err(js_err)
    }

    pub fn resize_sprite(&mut self, width: u32, height: u32) -> Result<(), JsValue> {
        self.inner.resize_sprite(width, height).map_err(js_err)
    }

    pub fn trim_sprite(&mut self) -> Result<(), JsValue> {
        self.inner.trim_sprite().map_err(js_err)
    }

    pub fn set_color_mode(&mut self, mode: &str) {
        self.inner.set_color_mode(mode);
    }

    pub fn save_project_bytes(&self) -> Result<Vec<u8>, JsValue> {
        self.inner.save_project().map_err(js_err)
    }

    pub fn export_aseprite(&self) -> Result<Vec<u8>, JsValue> {
        self.inner.export_aseprite().map_err(js_err)
    }

    pub fn export_png(&self, frame: usize, scale: u32) -> Result<Vec<u8>, JsValue> {
        self.inner.export_png(frame, scale).map_err(js_err)
    }

    pub fn export_gif(
        &self,
        scale: u32,
        repeat_infinite: bool,
        tag_id: Option<u32>,
    ) -> Result<Vec<u8>, JsValue> {
        self.inner
            .export_gif(scale, repeat_infinite, tag_id)
            .map_err(js_err)
    }

    pub fn export_svg(&self, frame: usize, scale: u32) -> String {
        self.inner.export_svg(frame, scale)
    }

    pub fn export_spritesheet(&self, opts_json: &str) -> Result<WasmSpritesheetOutput, JsValue> {
        let parsed: JsSpritesheetOptions = serde_json::from_str(opts_json)
            .map_err(|e| JsValue::from_str(&format!("Invalid spritesheet options: {e}")))?;
        let layout = match parsed.layout.to_ascii_lowercase().as_str() {
            "vertical" => AtlasLayout::VerticalStrip,
            "rows" | "grid" => AtlasLayout::Rows {
                columns: parsed.columns_or_rows.max(1),
            },
            "columns" => AtlasLayout::Columns {
                rows: parsed.columns_or_rows.max(1),
            },
            "packed" => AtlasLayout::Packed,
            _ => AtlasLayout::HorizontalStrip,
        };
        let art = export_spritesheet(
            &self.inner.doc,
            &SpritesheetExportOptions {
                layout,
                json_format: parsed.json_format,
                trim: parsed.trim,
                border_padding: parsed.border_padding,
                shape_padding: parsed.shape_padding,
                extrude: parsed.extrude,
                scale: parsed.scale.max(1),
                tag_id: parsed.tag_id,
            },
        )
        .map_err(js_err)?;

        Ok(WasmSpritesheetOutput {
            png_bytes: art.png_bytes,
            metadata_json: art.metadata_json,
            width: art.width,
            height: art.height,
        })
    }
}
