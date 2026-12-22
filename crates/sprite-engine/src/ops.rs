//! The operations an agent sends to the engine. Each `Op` is one JSON object with an `"op"` field
//! naming the operation; unknown fields are rejected so typos fail loudly.

use crate::{
    refs::{CelRef, ColorRef, FrameSel, LayerRef, Target},
    session::ColorModeSpec,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sprite_core::{blend::BlendMode, document::PlaybackDirection};
use std::collections::BTreeMap;

/// A canvas pixel position `[x, y]`. (0, 0) is the top-left pixel. Values are clamped to
/// -4096..=4096; anything off the canvas is skipped unless `tiled` wraps it.
pub type Point = [i32; 2];

/// The kind of a new layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayerKindSpec {
    /// A layer of pixels (the default).
    #[default]
    Image,
    /// A folder that holds other layers.
    Group,
    /// A grid of tiles drawn from a new tileset.
    Tilemap {
        /// Tile width in pixels (1..=1024).
        #[schemars(range(min = 1, max = 1024))]
        tile_width: u32,
        /// Tile height in pixels (1..=1024).
        #[schemars(range(min = 1, max = 1024))]
        tile_height: u32,
    },
}

/// How a layer's pixels combine with the layers below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlendModeSpec {
    /// Plain alpha compositing (the default).
    #[default]
    Normal,
    /// Multiplies colors; always darker.
    Multiply,
    /// Inverse multiply; always lighter.
    Screen,
    /// Multiply on dark areas below, screen on light ones.
    Overlay,
    /// Keeps the darker of the two colors per channel.
    Darken,
    /// Keeps the lighter of the two colors per channel.
    Lighten,
    /// Brightens the color below to reflect this layer.
    ColorDodge,
    /// Darkens the color below to reflect this layer.
    ColorBurn,
    /// Multiply or screen, chosen by this layer's color.
    HardLight,
    /// A gentler hard light.
    SoftLight,
    /// Absolute difference of the two colors.
    Difference,
    /// Like difference, with lower contrast.
    Exclusion,
    /// Hue of this layer, saturation and luminosity of the color below.
    Hue,
    /// Saturation of this layer, hue and luminosity of the color below.
    Saturation,
    /// Hue and saturation of this layer, luminosity of the color below.
    Color,
    /// Luminosity of this layer, hue and saturation of the color below.
    Luminosity,
    /// Adds the colors, clipped to white.
    Addition,
    /// Subtracts this layer's color from the color below, clipped to black.
    Subtract,
    /// Divides the color below by this layer's color.
    Divide,
}

impl From<BlendModeSpec> for BlendMode {
    fn from(spec: BlendModeSpec) -> Self {
        match spec {
            BlendModeSpec::Normal => Self::Normal,
            BlendModeSpec::Multiply => Self::Multiply,
            BlendModeSpec::Screen => Self::Screen,
            BlendModeSpec::Overlay => Self::Overlay,
            BlendModeSpec::Darken => Self::Darken,
            BlendModeSpec::Lighten => Self::Lighten,
            BlendModeSpec::ColorDodge => Self::ColorDodge,
            BlendModeSpec::ColorBurn => Self::ColorBurn,
            BlendModeSpec::HardLight => Self::HardLight,
            BlendModeSpec::SoftLight => Self::SoftLight,
            BlendModeSpec::Difference => Self::Difference,
            BlendModeSpec::Exclusion => Self::Exclusion,
            BlendModeSpec::Hue => Self::Hue,
            BlendModeSpec::Saturation => Self::Saturation,
            BlendModeSpec::Color => Self::Color,
            BlendModeSpec::Luminosity => Self::Luminosity,
            BlendModeSpec::Addition => Self::Addition,
            BlendModeSpec::Subtract => Self::Subtract,
            BlendModeSpec::Divide => Self::Divide,
        }
    }
}

impl From<BlendMode> for BlendModeSpec {
    fn from(mode: BlendMode) -> Self {
        match mode {
            BlendMode::Normal => Self::Normal,
            BlendMode::Multiply => Self::Multiply,
            BlendMode::Screen => Self::Screen,
            BlendMode::Overlay => Self::Overlay,
            BlendMode::Darken => Self::Darken,
            BlendMode::Lighten => Self::Lighten,
            BlendMode::ColorDodge => Self::ColorDodge,
            BlendMode::ColorBurn => Self::ColorBurn,
            BlendMode::HardLight => Self::HardLight,
            BlendMode::SoftLight => Self::SoftLight,
            BlendMode::Difference => Self::Difference,
            BlendMode::Exclusion => Self::Exclusion,
            BlendMode::Hue => Self::Hue,
            BlendMode::Saturation => Self::Saturation,
            BlendMode::Color => Self::Color,
            BlendMode::Luminosity => Self::Luminosity,
            BlendMode::Addition => Self::Addition,
            BlendMode::Subtract => Self::Subtract,
            BlendMode::Divide => Self::Divide,
        }
    }
}

/// Animation direction of a tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DirectionSpec {
    /// First frame to last (the default).
    #[default]
    Forward,
    /// Last frame to first.
    Reverse,
    /// Forward, then back.
    PingPong,
    /// Backward, then forward.
    PingPongReverse,
}

impl From<DirectionSpec> for PlaybackDirection {
    fn from(spec: DirectionSpec) -> Self {
        match spec {
            DirectionSpec::Forward => Self::Forward,
            DirectionSpec::Reverse => Self::Reverse,
            DirectionSpec::PingPong => Self::PingPong,
            DirectionSpec::PingPongReverse => Self::PingPongReverse,
        }
    }
}

impl From<PlaybackDirection> for DirectionSpec {
    fn from(dir: PlaybackDirection) -> Self {
        match dir {
            PlaybackDirection::Forward => Self::Forward,
            PlaybackDirection::Reverse => Self::Reverse,
            PlaybackDirection::PingPong => Self::PingPong,
            PlaybackDirection::PingPongReverse => Self::PingPongReverse,
        }
    }
}

/// An object that can carry user data, named by `"kind"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ObjectRef {
    /// The sprite itself.
    Sprite,
    /// A layer.
    Layer {
        /// Layer id or exact name.
        layer: LayerRef,
    },
    /// One cel.
    Cel {
        /// Layer id or exact name.
        layer: LayerRef,
        /// Frame index, starting at 0. Defaults to 0.
        #[serde(default)]
        frame: usize,
    },
    /// A tag, by name.
    Tag {
        /// Tag name.
        name: String,
    },
    /// A slice, by name.
    Slice {
        /// Slice name.
        name: String,
    },
    /// A tileset, by id.
    Tileset {
        /// Tileset id, as returned when its tilemap layer was created.
        id: u32,
    },
}

fn default_brush_size() -> u8 {
    1
}

fn default_true() -> bool {
    true
}

/// The tip stamped at every pixel of a drawing operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BrushSpec {
    /// Brush diameter in pixels, 1..=64. Defaults to 1.
    #[serde(default = "default_brush_size")]
    #[schemars(range(min = 1, max = 64))]
    pub size: u8,
    /// `"square"` (default) or `"circle"`.
    #[serde(default)]
    pub shape: BrushShapeSpec,
}

/// Brush tip shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BrushShapeSpec {
    /// A filled square (the default).
    #[default]
    Square,
    /// A filled circle.
    Circle,
}

/// How drawn pixels combine with the pixels already on the cel.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InkSpec {
    /// Replace pixels with the color, alpha included (the default).
    #[default]
    Simple,
    /// Recolor only pixels that are not transparent, keeping their alpha.
    LockAlpha,
    /// Move pixels whose color is in `ramp` one step along it; other pixels stay. The op's
    /// `color` is ignored. Each pixel steps at most once per operation.
    Shading {
        /// At least two colors, ordered dark to light.
        ramp: Vec<ColorRef>,
        /// `"lighten"` steps toward the end of the ramp, `"darken"` toward the start.
        direction: ShadeDirection,
    },
}

/// Direction a shading ink steps along its ramp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShadeDirection {
    /// One step toward the last (lightest) ramp color.
    Lighten,
    /// One step toward the first (darkest) ramp color.
    Darken,
}

/// Mirror drawing across vertical and/or horizontal axes.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SymmetrySpec {
    /// Mirror left and right across the vertical axis at `axis_x`.
    #[serde(default)]
    pub horizontal: bool,
    /// Mirror top and bottom across the horizontal axis at `axis_y`.
    #[serde(default)]
    pub vertical: bool,
    /// X of the vertical axis, measured on pixel edges: on a sprite 8 wide the default 4.0
    /// mirrors x 0 to x 7. A multiple of 0.5 from 0 to the width. Defaults to width / 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis_x: Option<f32>,
    /// Y of the horizontal axis, measured on pixel edges. A multiple of 0.5 from 0 to the
    /// height. Defaults to height / 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis_y: Option<f32>,
}

/// Wrap drawing around the canvas edges, for seamless tiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TiledSpec {
    /// No wrapping: pixels off the canvas are skipped.
    #[default]
    None,
    /// Wrap left and right edges.
    X,
    /// Wrap top and bottom edges.
    Y,
    /// Wrap both.
    Both,
}

/// Which pixels a fill compares against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FillSample {
    /// Only the target cel (the default).
    #[default]
    Layer,
    /// The visible image of the whole frame, all layers merged.
    Composite,
}

/// Gradient shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradientKindSpec {
    /// Changes along the line from `from` to `to` (the default).
    #[default]
    Linear,
    /// Rings around `from`, reaching the second color at the distance to `to`.
    Radial,
}

/// How a gradient is reduced to two colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DitherSpec {
    /// Smooth blend between the two colors (the default). In indexed mode each pixel snaps to
    /// the nearest palette color.
    #[default]
    None,
    /// Only the two colors, ordered 2x2 Bayer pattern.
    Bayer2,
    /// Only the two colors, ordered 4x4 Bayer pattern.
    Bayer4,
    /// Only the two colors, ordered 8x8 Bayer pattern.
    Bayer8,
    /// Only the two colors, checkerboard in the middle of the ramp.
    Checker,
}

/// An inclusive rectangle between two corners.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CornerRect {
    /// One corner `[x, y]`.
    pub from: Point,
    /// The opposite corner `[x, y]` (inclusive).
    pub to: Point,
}

/// A rectangle given either as `{ "x", "y", "w", "h" }` (top-left corner and size, the same
/// shape as `read_sprite` regions and `select` rectangles) or as `{ "from": [x, y], "to": [x, y] }`
/// (two inclusive corners).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, try_from = "RectAreaWire")]
pub enum RectArea {
    /// Top-left corner and size.
    Bounds(Bounds),
    /// Two inclusive corners.
    Corners(CornerRect),
}

impl RectArea {
    /// The two inclusive corners. `w` and `h` must be at least 1; coordinates are computed in
    /// 64-bit and saturate, so huge sizes cannot overflow.
    pub fn corners(&self) -> (Point, Point) {
        match *self {
            RectArea::Corners(CornerRect { from, to }) => (from, to),
            RectArea::Bounds(Bounds { x, y, w, h }) => {
                let far = |start: i32, len: u32| (start as i64 + len as i64 - 1).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                ([x, y], [far(x, w), far(y, h)])
            }
        }
    }
}

/// Every field either rectangle form may use, so a mix or a typo gets a clear message
/// instead of serde's generic "did not match any variant".
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RectAreaWire {
    x: Option<i32>,
    y: Option<i32>,
    w: Option<u32>,
    h: Option<u32>,
    from: Option<Point>,
    to: Option<Point>,
}

impl TryFrom<RectAreaWire> for RectArea {
    type Error = String;

    fn try_from(r: RectAreaWire) -> Result<Self, String> {
        let any_bounds = r.x.is_some() || r.y.is_some() || r.w.is_some() || r.h.is_some();
        let any_corners = r.from.is_some() || r.to.is_some();
        match (r.x, r.y, r.w, r.h, r.from, r.to) {
            _ if any_bounds && any_corners => {
                Err("a rectangle is either {x, y, w, h} or {from, to}, not both".to_string())
            }
            (Some(x), Some(y), Some(w), Some(h), None, None) => {
                if w == 0 || h == 0 {
                    Err(format!("a rectangle needs w and h of at least 1, got {w}x{h}"))
                } else {
                    Ok(RectArea::Bounds(Bounds { x, y, w, h }))
                }
            }
            (None, None, None, None, Some(from), Some(to)) => Ok(RectArea::Corners(CornerRect { from, to })),
            _ if any_corners => Err("a {from, to} rectangle needs both `from` and `to`".to_string()),
            _ if any_bounds => Err("an {x, y, w, h} rectangle needs all of `x`, `y`, `w`, and `h`".to_string()),
            _ => Err("a rectangle needs {x, y, w, h} or {from: [x, y], to: [x, y]}".to_string()),
        }
    }
}

/// A rectangle by its top-left corner and size, in canvas pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Bounds {
    /// Left edge (x of the first column).
    pub x: i32,
    /// Top edge (y of the first row).
    pub y: i32,
    /// Width in pixels, at least 1.
    pub w: u32,
    /// Height in pixels, at least 1.
    pub h: u32,
}

/// The area a `select` operation picks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SelectShape {
    /// A rectangle: `{ "rect": { "x", "y", "w", "h" } }`.
    Rect(Bounds),
    /// The ellipse inscribed in a rectangle: pixels whose centers are inside it.
    Ellipse(Bounds),
    /// A closed polygon through 3..=1024 points `[x, y]` (on pixel centers, even-odd rule).
    Polygon {
        /// Vertices `[x, y]`.
        points: Vec<Point>,
    },
    /// Pixels of one cel that match the color at `at` (magic wand).
    Color {
        /// The image cel to sample.
        target: CelRef,
        /// Pixel whose color is matched `[x, y]`. Must be on the canvas.
        at: Point,
        /// Largest per-channel difference (alpha included) that still matches, 0..=255.
        /// Defaults to 0 (exact).
        #[serde(default)]
        tolerance: u8,
        /// `true` (default) selects only the connected area (4-way); `false` selects every
        /// matching pixel of the cel.
        #[serde(default = "default_true")]
        contiguous: bool,
    },
    /// The whole canvas.
    All,
}

/// How a new selection combines with the current one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SelectModeSpec {
    /// Replace the current selection (the default).
    #[default]
    Replace,
    /// Add to it.
    Add,
    /// Remove from it.
    Subtract,
    /// Keep only pixels in both.
    Intersect,
}

/// Mirror direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FlipAxis {
    /// Mirror left and right.
    Horizontal,
    /// Mirror top and bottom.
    Vertical,
}

/// How pixels are resampled when rotating by an angle that is not a multiple of 90 degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RotationSpec {
    /// RotSprite (the default): smooth edges for pixel art, no new colors.
    #[default]
    Rotsprite,
    /// Plain nearest neighbor sampling.
    Nearest,
}

/// Which neighbors make a pixel part of an outline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutlineMatrixSpec {
    /// The 4 side neighbors (the default): no diagonal corners.
    #[default]
    Cross,
    /// All 8 neighbors, diagonals included.
    Square,
}

/// Where an outline is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutlinePlace {
    /// On transparent pixels next to the shape (the default).
    #[default]
    Outside,
    /// On the shape's own edge pixels (those next to a transparent pixel or the canvas edge).
    Inside,
}

/// How an outline chooses its pixel colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutlineStyleSpec {
    /// Use the explicit `color` everywhere (the default).
    #[default]
    Solid,
    /// Choose a deep, hue-shifted shade of each neighboring opaque pixel (falls back to the darkest palette color).
    Color,
    /// Use the darkest opaque color in the palette.
    Dark,
}

/// Where the light comes from, for `shade`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LightSpec {
    /// From the upper left (the default).
    #[default]
    TopLeft,
    /// From straight above.
    Top,
    /// From the upper right.
    TopRight,
    /// From the left.
    Left,
    /// From the right.
    Right,
}

/// The outline `finish` draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FinishOutline {
    /// Each outline pixel is a deep shade of the color it borders (the default), as in
    /// hand-made "selective" outlines.
    #[default]
    Color,
    /// The darkest palette color all around.
    Dark,
    /// No outline.
    None,
}

/// What `shade` treats as one form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShadeBy {
    /// Each area of one flat color is its own form (the default): draw each part in its own
    /// base color and every part gets its own light and shadow.
    #[default]
    Parts,
    /// The layer's whole silhouette is one form.
    Whole,
}

/// A 3x3 convolution filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConvolvePreset {
    /// Soft blur (alpha aware, transparent pixels can become partly opaque).
    Blur,
    /// Sharpen edges.
    Sharpen,
    /// Raised relief.
    Emboss,
    /// Edge detection.
    Edge,
}

/// Palette sort key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaletteSortSpec {
    /// Hue, then brightness.
    Hue,
    /// Perceived brightness, dark to light.
    Luminance,
    /// Saturation, then brightness.
    Saturation,
}

/// Where the old image sits on a resized canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnchorSpec {
    /// Keep the top-left corner in place.
    TopLeft,
    /// Centered horizontally, top edge in place.
    Top,
    /// Keep the top-right corner in place.
    TopRight,
    /// Left edge in place, centered vertically.
    Left,
    /// Centered (the default). An odd difference puts the extra pixel on the right or bottom.
    #[default]
    Center,
    /// Right edge in place, centered vertically.
    Right,
    /// Keep the bottom-left corner in place.
    BottomLeft,
    /// Centered horizontally, bottom edge in place.
    Bottom,
    /// Keep the bottom-right corner in place.
    BottomRight,
}

/// How colors are reduced when converting to indexed mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ColorDitherSpec {
    /// Each pixel becomes the nearest palette color (the default).
    #[default]
    None,
    /// Ordered 8x8 Bayer pattern between nearby palette colors.
    Ordered,
    /// Floyd-Steinberg error diffusion.
    FloydSteinberg,
}

/// How a `pixels_grid` treats its `.` and space cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GridMode {
    /// `.` and space leave the pixel below unchanged (the default).
    #[default]
    Overlay,
    /// `.` and space erase the pixel, so the grid replaces its whole rectangle.
    Replace,
    /// Clears the target cel (or active selection) first, then draws the grid's non-blank cells.
    ReplaceCel,
}

/// A built-in pixel font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub enum FontSpec {
    /// 5 px wide, 7 px tall capitals (lower case descenders reach 1 px lower). Every printable
    /// ASCII character. The default.
    #[default]
    #[serde(rename = "5x7")]
    Standard,
    /// 3 px wide, 5 px tall. Capitals, digits, and `. , ! ? : - + ' " / ( ) = % # * _ < >`; lower
    /// case letters are drawn as capitals.
    #[serde(rename = "3x5")]
    Tiny,
}

/// How a sprite is resampled when it is scaled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScaleMethod {
    /// Nearest neighbor (the default): exact for whole-number enlargements.
    #[default]
    Nearest,
    /// For shrinking: each new pixel takes the most common color of the block it replaces, which
    /// keeps flat areas and outlines clean. Use it to turn a large image into pixel art, then
    /// `quantize_palette` or `snap_to_palette`. Enlarging behaves like `"nearest"`.
    Dominant,
}

/// One edit to the sprite. A batch of operations applies atomically: if any fails, none apply.
/// Frame indexes start at 0 and refer to the frames as they are when the operation runs, after
/// earlier operations in the same batch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// Adds a layer. It becomes the topmost layer of its parent unless `index` is given.
    AddLayer {
        /// Name of the new layer, at most 256 characters.
        name: String,
        /// `"image"` (default), `"group"`, or `{ "tilemap": { "tile_width", "tile_height" } }`.
        #[serde(default)]
        kind: LayerKindSpec,
        /// Group layer to put the new layer in. Omit for the top level.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<LayerRef>,
        /// Position among the parent's children, 0 = bottom. Omit to put it on top.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
    },
    /// Renames a layer.
    RenameLayer {
        /// Layer id or exact name.
        layer: LayerRef,
        /// New name, at most 256 characters.
        name: String,
    },
    /// Deletes a layer. Deleting a group deletes everything in it. The last image or tilemap
    /// layer cannot be deleted.
    DeleteLayer {
        /// Layer id or exact name.
        layer: LayerRef,
    },
    /// Moves a layer to a new position, optionally into another group.
    MoveLayer {
        /// Layer id or exact name.
        layer: LayerRef,
        /// Position among the destination's children, 0 = bottom. Past the end means top.
        index: usize,
        /// Group to move into. Omit to stay in the current parent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<LayerRef>,
        /// Move to the top level, out of any group. Cannot be combined with `parent`.
        #[serde(default)]
        to_root: bool,
    },
    /// Changes layer properties. Omitted fields stay as they are. Group layers keep opacity 255
    /// and blend mode `normal`, because Aseprite ignores both on groups.
    SetLayer {
        /// Layer id or exact name.
        layer: LayerRef,
        /// Show or hide the layer. Drawing on a hidden layer fails with `invalid_input`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        visible: Option<bool>,
        /// Layer opacity, 0..=255.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opacity: Option<u8>,
        /// Blend mode, such as `"normal"`, `"multiply"`, or `"screen"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        blend_mode: Option<BlendModeSpec>,
        /// Lock the layer against edits. Drawing on a locked layer fails with `invalid_input`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locked: Option<bool>,
    },
    /// Copies an image or tilemap layer, placed just above it and named `"<name> Copy"`.
    DuplicateLayer {
        /// Layer id or exact name.
        layer: LayerRef,
    },
    /// Merges an image layer into the image layer directly below it in the same group.
    MergeDown {
        /// The upper layer, by id or exact name.
        layer: LayerRef,
    },
    /// Replaces every layer with one image layer holding the visible composite of each frame.
    Flatten {},
    /// Adds a frame after `after` (default: after the last frame).
    AddFrame {
        /// Insert after this frame. Omit to append at the end.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<usize>,
        /// Frame duration in milliseconds. Defaults to the duration of frame `after`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(range(min = 1, max = 65535))]
        duration_ms: Option<u16>,
        /// Copy the cels of frame `after` (shared until edited) instead of adding empty cels.
        /// A copied frame inside or at the end of a tag extends the tag; an empty frame extends
        /// it only when inserted inside it.
        #[serde(default)]
        copy: bool,
    },
    /// Deletes frames. At least one frame must remain.
    DeleteFrame {
        /// Frames to delete: an index, a list, `{ "from", "to" }`, `{ "tag" }`, or `"all"`.
        frames: FrameSel,
    },
    /// Sets how long frames show, in milliseconds.
    SetFrameDuration {
        /// Frames to change: an index, a list, `{ "from", "to" }`, `{ "tag" }`, or `"all"`.
        frames: FrameSel,
        /// Duration in milliseconds, 1..=65535.
        #[schemars(range(min = 1, max = 65535))]
        duration_ms: u16,
    },
    /// Links the cels of a layer across frames so they share one image. The earliest frame's
    /// image is kept.
    LinkCels {
        /// Layer id or exact name.
        layer: LayerRef,
        /// At least two frames.
        frames: FrameSel,
    },
    /// Gives a linked cel its own copy of the image.
    UnlinkCel {
        /// The cel to unlink.
        target: Target,
    },
    /// Changes cel properties. Omitted fields stay as they are.
    SetCel {
        /// The cel to change.
        target: Target,
        /// Cel opacity, 0..=255.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opacity: Option<u8>,
        /// Horizontal offset of the cel in pixels.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<i32>,
        /// Vertical offset of the cel in pixels.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        y: Option<i32>,
        /// Draw order within the frame relative to other layers (Aseprite z-index).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        z_index: Option<i16>,
    },
    /// Erases a cel to empty. On a linked cel this clears every frame it is linked with.
    ClearCel {
        /// The cel to clear.
        target: Target,
    },
    /// Adds an animation tag over an inclusive frame range. Tag names must be unique.
    AddTag {
        /// Tag name, at most 256 characters.
        name: String,
        /// First frame of the tag.
        from: usize,
        /// Last frame of the tag (inclusive).
        to: usize,
        /// `"forward"` (default), `"reverse"`, `"ping_pong"`, or `"ping_pong_reverse"`.
        #[serde(default)]
        direction: DirectionSpec,
        /// Times to play the tag, 0 = loop forever (default).
        #[serde(default)]
        repeat: u16,
        /// Tag color shown in Aseprite's timeline. Defaults to black.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<ColorRef>,
    },
    /// Removes a tag by name. The frames stay.
    RemoveTag {
        /// Tag name.
        name: String,
    },
    /// Sets user data (text, color, properties) that Aseprite stores with an object. Omitted
    /// fields stay as they are.
    SetUserData {
        /// The object: `{ "kind": "sprite" }`, `{ "kind": "layer", "layer" }`,
        /// `{ "kind": "cel", "layer", "frame" }`, `{ "kind": "tag", "name" }`,
        /// `{ "kind": "slice", "name" }`, or `{ "kind": "tileset", "id" }`.
        object: ObjectRef,
        /// Text, at most 256 characters. An empty string clears it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// Color. `"transparent"` clears it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<ColorRef>,
        /// Replaces the user properties with this object. Values may be booleans, numbers,
        /// strings, arrays, or objects (not null). An empty object clears them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        properties: Option<serde_json::Map<String, serde_json::Value>>,
    },
    /// Sets individual pixels. Points are not joined; use `line` for that.
    Pixels {
        /// The image cel to draw on.
        target: Target,
        /// Pixels to set, as `[x, y]`. At most 65536.
        points: Vec<Point>,
        /// Color to draw. `"transparent"` erases.
        color: ColorRef,
        /// Brush tip. Defaults to a 1 px square.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brush: Option<BrushSpec>,
        /// `"simple"` (default), `"lock_alpha"`, or `{ "shading": { "ramp", "direction" } }`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ink: Option<InkSpec>,
        /// Mirror the drawing. Omit for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symmetry: Option<SymmetrySpec>,
        /// Wrap across canvas edges: `"none"` (default), `"x"`, `"y"`, or `"both"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tiled: Option<TiledSpec>,
    },
    /// Draws a block of pixels from text rows, like a tiny image: row 0 is at `y`, character 0
    /// of each row is at `x` (or horizontally centered at `center_x` when given). Every character
    /// other than `.` and space must be a key of `legend`. By default `.` and space leave the
    /// pixel below unchanged; with `mode: "replace"` they erase it, and with `mode: "replace_cel"`
    /// the cel (or active selection) is cleared first.
    PixelsGrid {
        /// The image cel to draw on.
        target: Target,
        /// Canvas x of the first character of each row. Ignored when `center_x` is set (defaults to 0).
        #[serde(default)]
        x: i32,
        /// Canvas y of the first row.
        y: i32,
        /// Optional horizontal center coordinate in canvas pixels; when set, overrides `x` by
        /// placing the grid so its horizontal midpoint lands at `center_x` (rounded to the nearest integer).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        center_x: Option<f32>,
        /// Rows of characters, top to bottom. At most 2048 rows of 2048 characters.
        rows: Vec<String>,
        /// Color of each character, such as `{ "#": "#000000", "s": { "index": 3 } }`.
        legend: BTreeMap<char, ColorRef>,
        /// `"overlay"` (default: `.` and space leave pixels unchanged), `"replace"` (`.` and
        /// space erase, so the grid replaces its whole rectangle), or `"replace_cel"` (clears the
        /// cel or selection first, then draws non-blank cells).
        #[serde(default)]
        mode: GridMode,
        /// Mirror rows horizontally within the grid width. Defaults to false.
        #[serde(default)]
        flip_x: bool,
        /// Brush tip. Defaults to a 1 px square.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brush: Option<BrushSpec>,
        /// `"simple"` (default), `"lock_alpha"`, or `{ "shading": { "ramp", "direction" } }`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ink: Option<InkSpec>,
        /// Mirror the drawing. Omit for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symmetry: Option<SymmetrySpec>,
        /// Wrap across canvas edges: `"none"` (default), `"x"`, `"y"`, or `"both"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tiled: Option<TiledSpec>,
    },
    /// Draws a straight line (Bresenham), both ends included. At most 8192 pixels long.
    Line {
        /// The image cel to draw on.
        target: Target,
        /// Start `[x, y]`.
        from: Point,
        /// End `[x, y]`.
        to: Point,
        /// Color to draw.
        color: ColorRef,
        /// Brush tip. Defaults to a 1 px square.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brush: Option<BrushSpec>,
        /// `"simple"` (default), `"lock_alpha"`, or `{ "shading": { "ramp", "direction" } }`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ink: Option<InkSpec>,
        /// Mirror the drawing. Omit for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symmetry: Option<SymmetrySpec>,
        /// Wrap across canvas edges: `"none"` (default), `"x"`, `"y"`, or `"both"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tiled: Option<TiledSpec>,
    },
    /// Draws a rectangle between two corners, both included.
    Rect {
        /// The image cel to draw on.
        target: Target,
        /// One corner `[x, y]`.
        from: Point,
        /// The opposite corner `[x, y]`.
        to: Point,
        /// Color to draw.
        color: ColorRef,
        /// Fill the inside instead of drawing the outline.
        #[serde(default)]
        filled: bool,
        /// Brush tip. Defaults to a 1 px square.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brush: Option<BrushSpec>,
        /// `"simple"` (default), `"lock_alpha"`, or `{ "shading": { "ramp", "direction" } }`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ink: Option<InkSpec>,
        /// Mirror the drawing. Omit for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symmetry: Option<SymmetrySpec>,
        /// Wrap across canvas edges: `"none"` (default), `"x"`, `"y"`, or `"both"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tiled: Option<TiledSpec>,
    },
    /// Draws the ellipse that fits the rectangle between two corners.
    Ellipse {
        /// The image cel to draw on.
        target: Target,
        /// One corner of the bounding box `[x, y]`.
        from: Point,
        /// The opposite corner `[x, y]`.
        to: Point,
        /// Color to draw.
        color: ColorRef,
        /// Fill the inside instead of drawing the outline.
        #[serde(default)]
        filled: bool,
        /// Brush tip. Defaults to a 1 px square.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brush: Option<BrushSpec>,
        /// `"simple"` (default), `"lock_alpha"`, or `{ "shading": { "ramp", "direction" } }`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ink: Option<InkSpec>,
        /// Mirror the drawing. Omit for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symmetry: Option<SymmetrySpec>,
        /// Wrap across canvas edges: `"none"` (default), `"x"`, `"y"`, or `"both"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tiled: Option<TiledSpec>,
    },
    /// Draws a closed polygon through the points (the last joins back to the first).
    Polygon {
        /// The image cel to draw on.
        target: Target,
        /// Vertices `[x, y]`, 1..=1024 of them.
        points: Vec<Point>,
        /// Color to draw.
        color: ColorRef,
        /// Fill the inside (even-odd rule) instead of drawing the outline.
        #[serde(default)]
        filled: bool,
        /// Brush tip. Defaults to a 1 px square.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brush: Option<BrushSpec>,
        /// `"simple"` (default), `"lock_alpha"`, or `{ "shading": { "ramp", "direction" } }`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ink: Option<InkSpec>,
        /// Mirror the drawing. Omit for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symmetry: Option<SymmetrySpec>,
        /// Wrap across canvas edges: `"none"` (default), `"x"`, `"y"`, or `"both"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tiled: Option<TiledSpec>,
    },
    /// Draws a bezier curve from `from` to `to`, bent toward one control point (quadratic) or
    /// two (cubic). At most 8192 pixels long.
    Curve {
        /// The image cel to draw on.
        target: Target,
        /// Start `[x, y]`.
        from: Point,
        /// End `[x, y]`.
        to: Point,
        /// One or two control points `[x, y]`.
        control: Vec<Point>,
        /// Color to draw.
        color: ColorRef,
        /// Brush tip. Defaults to a 1 px square.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brush: Option<BrushSpec>,
        /// `"simple"` (default), `"lock_alpha"`, or `{ "shading": { "ramp", "direction" } }`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ink: Option<InkSpec>,
        /// Mirror the drawing. Omit for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symmetry: Option<SymmetrySpec>,
        /// Wrap across canvas edges: `"none"` (default), `"x"`, `"y"`, or `"both"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tiled: Option<TiledSpec>,
    },
    /// Draws a smooth tapered stroke through `[x, y, radius]` control nodes (each segment tapers
    /// linearly from one node's radius to the next, filling rounded caps with no gaps). Useful for
    /// curved, tapered, or pointed pixel shapes.
    Ribbon {
        /// The image cel to draw on.
        target: Target,
        /// At least two nodes `[x, y, radius]` (`radius` 0.0..=32.0, measured in pixels; 0.5 draws a 1 px line).
        nodes: Vec<[f32; 3]>,
        /// Color to draw.
        color: ColorRef,
        /// `"simple"` (default), `"lock_alpha"`, or `{ "shading": { "ramp", "direction" } }`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ink: Option<InkSpec>,
        /// Mirror the drawing. Omit for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symmetry: Option<SymmetrySpec>,
        /// Wrap across canvas edges: `"none"` (default), `"x"`, `"y"`, or `"both"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tiled: Option<TiledSpec>,
    },
    /// Flood fills from a pixel, like the paint bucket.
    Fill {
        /// The image cel to draw on.
        target: Target,
        /// Seed pixel `[x, y]`. A seed off the canvas fills nothing.
        at: Point,
        /// Fill color.
        color: ColorRef,
        /// `true` (default) fills the connected area (4-way); `false` replaces every matching
        /// pixel on the cel.
        #[serde(default = "default_true")]
        contiguous: bool,
        /// Largest per-channel difference from the seed color that still counts as a match,
        /// 0..=255. Defaults to 0 (exact).
        #[serde(default)]
        tolerance: u8,
        /// Match against `"layer"` (default, the target cel) or `"composite"` (all visible
        /// layers merged).
        #[serde(default)]
        sample: FillSample,
    },
    /// Fills the cel with a two-color gradient from `from` (first color) to `to` (second color).
    /// While something is selected only the selection is filled. Without a selection the gradient
    /// covers the whole cel, so on a cel that already has pixels it fails unless `overwrite` is
    /// true: put gradients on their own layer, or `select` the area first. `dither: "none"` blends
    /// smoothly and so adds many in-between colors; the dithered kinds use only the two colors.
    Gradient {
        /// The image cel to draw on.
        target: Target,
        /// Where the first color is at full strength `[x, y]`.
        from: Point,
        /// Where the second color is at full strength `[x, y]`.
        to: Point,
        /// The two colors.
        colors: [ColorRef; 2],
        /// `"linear"` (default) or `"radial"`.
        #[serde(default)]
        kind: GradientKindSpec,
        /// `"none"` (default, smooth), `"bayer2"`, `"bayer4"`, `"bayer8"`, or `"checker"`.
        #[serde(default)]
        dither: DitherSpec,
        /// Require a selection: fails with `no_selection` when nothing is selected. (An active
        /// selection always limits the gradient, with or without this.)
        #[serde(default)]
        selection_only: bool,
        /// Allow the gradient to replace every pixel of a cel that already has some, when
        /// nothing is selected. Defaults to false.
        #[serde(default)]
        overwrite: bool,
    },
    /// Writes text in a built-in pixel font. `x`, `y` is the top-left corner of the first
    /// character; `\n` starts a new line.
    Text {
        /// The image cel to draw on.
        target: Target,
        /// Canvas x of the left edge of the text.
        x: i32,
        /// Canvas y of the top edge of the text.
        y: i32,
        /// The text, at most 512 characters. Printable ASCII and `\n`.
        text: String,
        /// Text color.
        color: ColorRef,
        /// `"5x7"` (default, full ASCII) or `"3x5"` (capitals, digits, common punctuation).
        #[serde(default)]
        font: FontSpec,
        /// Empty pixels between characters, 0..=16. Defaults to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(range(min = 0, max = 16))]
        spacing: Option<u8>,
    },
    /// Erases pixels to transparent: individual `points`, or a filled `rect`. Give exactly one.
    Erase {
        /// The image cel to erase on.
        target: Target,
        /// Pixels to erase, as `[x, y]`. At most 65536.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        points: Option<Vec<Point>>,
        /// A filled rectangle to erase: `{ "x", "y", "w", "h" }` or `{ "from": [x, y], "to": [x, y] }`
        /// (inclusive corners).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<RectArea>,
        /// Brush tip. Defaults to a 1 px square.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brush: Option<BrushSpec>,
        /// Mirror the erasing. Omit for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symmetry: Option<SymmetrySpec>,
        /// Wrap across canvas edges: `"none"` (default), `"x"`, `"y"`, or `"both"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tiled: Option<TiledSpec>,
    },
    /// Selects pixels. While something is selected, every drawing operation, effect, and
    /// transform only touches selected pixels. The selection is saved with the sprite and is
    /// part of undo; changing the canvas size clears it.
    Select {
        /// `{ "rect": {x, y, w, h} }`, `{ "ellipse": {x, y, w, h} }`, `{ "polygon": { "points" } }`,
        /// `{ "color": { "target", "at", "tolerance", "contiguous" } }`, or `"all"`.
        shape: SelectShape,
        /// `"replace"` (default), `"add"`, `"subtract"`, or `"intersect"`.
        #[serde(default)]
        mode: SelectModeSpec,
    },
    /// Clears the selection, so operations affect whole cels again.
    Deselect {},
    /// Selects everything that was not selected (everything, when nothing was).
    InvertSelection {},
    /// Grows the selection by `px` pixels in each of the four side directions (a diamond).
    /// Fails with `no_selection` when nothing is selected.
    GrowSelection {
        /// Pixels to grow by.
        px: u16,
    },
    /// Shrinks the selection by `px` pixels from every unselected pixel and from the canvas
    /// edge. Fails with `no_selection` when nothing is selected.
    ShrinkSelection {
        /// Pixels to shrink by.
        px: u16,
    },
    /// Moves the selected pixels (or the whole cel when nothing is selected) by `dx`, `dy`. The
    /// source is cleared, moved pixels are drawn over what is below them, and the selection
    /// moves too. Pixels moved off the canvas are lost.
    Move {
        /// The image cel to edit.
        target: Target,
        /// Pixels to move right (negative is left).
        dx: i32,
        /// Pixels to move down (negative is up).
        dy: i32,
        /// Optional sub-rectangle in canvas pixels to move instead of the whole cel (intersected
        /// with any active selection; leaves the active selection unchanged).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        region: Option<Bounds>,
    },
    /// Copies the selected pixels (or the whole cel) of `target` onto the cel `to`, shifted by
    /// `dx`, `dy`, drawn over what is there. The source and the selection stay.
    CopyTo {
        /// The cel to copy from (any image layer).
        target: Target,
        /// The image cel to paste onto. May be the same cel. When `target.frames` is given, each
        /// frame is pasted onto the same frame of `to.layer` and `to.frame` is not used.
        to: CelRef,
        /// Pixels to shift right. Defaults to 0.
        #[serde(default)]
        dx: i32,
        /// Pixels to shift down. Defaults to 0.
        #[serde(default)]
        dy: i32,
    },
    /// Mirrors the selected pixels within the selection's bounding box (or the whole cel).
    Flip {
        /// The image cel to edit.
        target: Target,
        /// `"horizontal"` (left and right swap) or `"vertical"` (top and bottom swap).
        axis: FlipAxis,
    },
    /// Rotates the selected pixels (or the whole cel) clockwise around the center of the
    /// selection's bounding box (or the canvas). Multiples of 90 degrees are exact; other angles
    /// are resampled. The selection rotates with the pixels.
    Rotate {
        /// The image cel to edit.
        target: Target,
        /// Clockwise angle in degrees; negative turns counterclockwise.
        degrees: f32,
        /// `"rotsprite"` (default) or `"nearest"`. Ignored for multiples of 90 degrees.
        #[serde(default)]
        algorithm: RotationSpec,
    },
    /// Scales the selected pixels (or the whole cel) by `sx`, `sy` with nearest neighbor
    /// sampling, keeping the top-left corner of the selection's bounding box (or the canvas) in
    /// place. The scaled block may be at most 2048 pixels on each side.
    Scale {
        /// The image cel to edit.
        target: Target,
        /// Horizontal factor, such as 2 or 0.5. Must be more than 0.
        sx: f32,
        /// Vertical factor. Must be more than 0.
        sy: f32,
    },
    /// Erases the selected pixels, or empties the whole cel when nothing is selected.
    Clear {
        /// The image cel to edit.
        target: Target,
    },
    /// Draws an outline around the opaque shapes of a cel (or every visible, unlocked image layer
    /// when `target` is omitted). With `style: "solid"` (default), `color` is required; with
    /// `style: "color"` (selective tinted outline per neighbor) or `style: "dark"` (darkest
    /// palette color), `color` is optional.
    Outline {
        /// The image cel to edit. Omit (along with `targets`) to outline every visible, unlocked image layer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<Target>,
        /// Multiple image cels to outline in one op. Mutually exclusive with `target`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        targets: Option<Vec<Target>>,
        /// Outline color (required when `style` is `"solid"`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<ColorRef>,
        /// `"solid"` (default), `"color"` (selective shade of neighboring pixels), or `"dark"` (darkest palette color).
        #[serde(default)]
        style: OutlineStyleSpec,
        /// `"cross"` (default, 4 side neighbors) or `"square"` (8 neighbors).
        #[serde(default)]
        matrix: OutlineMatrixSpec,
        /// `"outside"` (default) or `"inside"`.
        #[serde(default)]
        place: OutlinePlace,
        /// When true with `place: "outside"`, ignore neighbor pixels that are already the outline
        /// color (solid/dark) or dark outline tones (color, Oklab L <= 0.30) so re-running
        /// `outline` stays 1 px instead of thickening existing outlines. Defaults to false.
        #[serde(default)]
        skip_existing: bool,
        /// Frames to apply to: an index, a list, `{ "from", "to" }`, `{ "tag" }`, or `"all"`.
        /// Defaults to the target frame (or `"all"` when both `target` and `targets` are omitted).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<FrameSel>,
    },
    /// Adjusts brightness and contrast of opaque pixels.
    BrightnessContrast {
        /// The image cel to edit.
        target: Target,
        /// -100..=100. Defaults to 0.
        #[serde(default)]
        #[schemars(range(min = -100, max = 100))]
        brightness: i16,
        /// -100..=100. Defaults to 0.
        #[serde(default)]
        #[schemars(range(min = -100, max = 100))]
        contrast: i16,
        /// Frames to apply to: an index, a list, `{ "from", "to" }`, `{ "tag" }`, or `"all"`.
        /// Defaults to the target frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<FrameSel>,
    },
    /// Shifts hue, saturation, and value of opaque pixels.
    Hsv {
        /// The image cel to edit.
        target: Target,
        /// Hue shift in degrees, -180..=180. Defaults to 0.
        #[serde(default)]
        #[schemars(range(min = -180, max = 180))]
        hue: f32,
        /// Saturation change, -1..=1 (added to the 0..1 saturation). Defaults to 0.
        #[serde(default)]
        #[schemars(range(min = -1, max = 1))]
        saturation: f32,
        /// Value (brightness) change, -1..=1. Defaults to 0.
        #[serde(default)]
        #[schemars(range(min = -1, max = 1))]
        value: f32,
        /// Frames to apply to: an index, a list, `{ "from", "to" }`, `{ "tag" }`, or `"all"`.
        /// Defaults to the target frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<FrameSel>,
    },
    /// Inverts the colors of opaque pixels (alpha stays).
    Invert {
        /// The image cel to edit.
        target: Target,
        /// Frames to apply to: an index, a list, `{ "from", "to" }`, `{ "tag" }`, or `"all"`.
        /// Defaults to the target frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<FrameSel>,
    },
    /// Replaces one color with another. Matching pixels (alpha included) become exactly `to`.
    ReplaceColor {
        /// The image cel to edit.
        target: Target,
        /// Color to find. `"transparent"` matches empty pixels.
        from: ColorRef,
        /// Replacement color.
        to: ColorRef,
        /// Largest per-channel difference (alpha included) that still matches, 0..=255.
        /// Defaults to 0 (exact).
        #[serde(default)]
        tolerance: u8,
        /// Frames to apply to: an index, a list, `{ "from", "to" }`, `{ "tag" }`, or `"all"`.
        /// Defaults to the target frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<FrameSel>,
    },
    /// Applies a 3x3 filter.
    Convolve {
        /// The image cel to edit.
        target: Target,
        /// `"blur"`, `"sharpen"`, `"emboss"`, or `"edge"`.
        preset: ConvolvePreset,
        /// Frames to apply to: an index, a list, `{ "from", "to" }`, `{ "tag" }`, or `"all"`.
        /// Defaults to the target frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<FrameSel>,
    },
    /// Shades flat colors into rounded forms: across each form the side facing the light gets
    /// lighter tones and the far side darker ones (up to two steps each way on forms 6 px or wider).
    /// When `ramps` is given, pixels belonging to a ramp step strictly within that ramp (dark to
    /// light); otherwise tones come from the palette when close or are hue-shifted in OKLab.
    /// Near-black pixels are left alone unless matched by an explicit ramp.
    Shade {
        /// The image cel to edit.
        target: Target,
        /// `"top_left"` (default), `"top"`, `"top_right"`, `"left"`, or `"right"`.
        #[serde(default)]
        light: LightSpec,
        /// `"parts"` (default, each flat color area) or `"whole"` (the layer's silhouette).
        #[serde(default)]
        by: ShadeBy,
        /// Optional explicit color ramps, each ordered dark to light (at least 2 colors per ramp).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ramps: Option<Vec<Vec<ColorRef>>>,
        /// Frames to apply to: an index, a list, `{ "from", "to" }`, `{ "tag" }`, or `"all"`.
        /// Defaults to the target frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<FrameSel>,
    },
    /// Finishes flat-colored art in one step, on every frame: shades each flat color area into
    /// a rounded form (as `shade`), then outlines each layer with deep shades of the colors it
    /// borders. Run it once, after the shapes are drawn and before small details like eyes.
    Finish {
        /// Layer id or name. Defaults to every visible image layer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<LayerRef>,
        /// `"top_left"` (default), `"top"`, `"top_right"`, `"left"`, or `"right"`.
        #[serde(default)]
        light: LightSpec,
        /// `"color"` (default), `"dark"`, or `"none"`.
        #[serde(default)]
        outline: FinishOutline,
    },
    /// Removes stray pixels with a 3x3 median filter over opaque pixels.
    Despeckle {
        /// The image cel to edit.
        target: Target,
        /// Frames to apply to: an index, a list, `{ "from", "to" }`, `{ "tag" }`, or `"all"`.
        /// Defaults to the target frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<FrameSel>,
    },
    /// Replaces the palette with a list of colors or a preset. Give exactly one. In indexed mode
    /// pixels keep their palette index (so they take the new color at that index), and a
    /// transparent entry is added at index 0 when the first color is opaque.
    SetPalette {
        /// 1 to 256 colors.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        colors: Option<Vec<ColorRef>>,
        /// Preset name: `"endesga-32"`, `"pico-8"`, `"sweetie-16"`, `"db16"`, `"db32"`,
        /// `"gameboy"`, or `"grayscale-16"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preset: Option<String>,
    },
    /// Changes one palette entry. In indexed mode every pixel using that index changes color.
    /// Pixels are matched to indexes by color, so if this color appears twice in the palette,
    /// pixels are treated as using the first of the two.
    SetPaletteColor {
        /// Palette index, starting at 0.
        index: u8,
        /// New color.
        color: ColorRef,
    },
    /// Sorts the palette. In indexed mode the transparent entry stays at index 0. The sprite
    /// looks the same afterwards.
    SortPalette {
        /// `"hue"`, `"luminance"`, or `"saturation"`.
        by: PaletteSortSpec,
    },
    /// Appends `steps` colors blending from `from` to `to`, both included. Colors the palette
    /// already has are not added again, so the result's `created` says how many entries were
    /// added and where. The palette may hold at most 256 colors.
    AddRamp {
        /// First color of the ramp.
        from: ColorRef,
        /// Last color of the ramp.
        to: ColorRef,
        /// Number of colors in the ramp, 2..=256.
        steps: u16,
    },
    /// Replaces the palette with at most `max_colors` colors picked from the sprite's pixels
    /// (median cut). In indexed mode pixels are remapped to the new palette and index 0 stays
    /// transparent (counted in `max_colors`).
    QuantizePalette {
        /// 2..=256 (3..=256 in indexed mode).
        max_colors: u16,
    },
    /// Recolors every opaque pixel to the palette color that looks nearest (alpha stays). Use it
    /// after effects, smooth gradients, rotation, or imports that left colors outside the
    /// palette. With `target`, only that cel (or its `frames`); without, every image cel.
    SnapToPalette {
        /// The cel to recolor. Omit for the whole sprite.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<Target>,
    },
    /// Turns the palette lock on or off. While it is on, every pixel a batch draws or changes is
    /// snapped to the nearest palette color when the batch ends, so the sprite never leaves its
    /// palette (RGBA mode; indexed sprites are always on palette). Pixels already there are not
    /// touched: run `snap_to_palette` for those.
    SetPaletteLock {
        /// `true` to lock, `false` to unlock.
        locked: bool,
    },
    /// Changes the canvas size without scaling. Content is placed by `anchor`; pixels outside
    /// the new canvas are cut off. Clears the selection.
    ResizeCanvas {
        /// New width, 1..=1024.
        #[schemars(range(min = 1, max = 1024))]
        width: u32,
        /// New height, 1..=1024.
        #[schemars(range(min = 1, max = 1024))]
        height: u32,
        /// `"center"` (default), `"top_left"`, `"top"`, `"top_right"`, `"left"`, `"right"`,
        /// `"bottom_left"`, `"bottom"`, or `"bottom_right"`.
        #[serde(default)]
        anchor: AnchorSpec,
    },
    /// Scales the whole sprite (every cel and slice). Clears the selection.
    ScaleSprite {
        /// New width, 1..=1024.
        #[schemars(range(min = 1, max = 1024))]
        width: u32,
        /// New height, 1..=1024.
        #[schemars(range(min = 1, max = 1024))]
        height: u32,
        /// `"nearest"` (default) or `"dominant"` (for shrinking: most common color per block).
        #[serde(default)]
        method: ScaleMethod,
    },
    /// Converts the sprite to another color mode. To indexed, pixels map to the nearest palette
    /// color (optionally dithered) and a transparent entry is added at index 0 when the first
    /// palette color is opaque. Back to RGBA, pixels keep their colors exactly.
    SetColorMode {
        /// `"rgba"`, `"indexed"`, or `"grayscale"`.
        mode: ColorModeSpec,
        /// `"none"` (default), `"ordered"`, or `"floyd_steinberg"`. Only for `"indexed"`.
        #[serde(default)]
        dither: ColorDitherSpec,
    },
    /// Adds a named slice (a marked region, such as a hitbox or 9-slice). If a slice with this
    /// name exists, adds or replaces its key from `frame` on, so slices can animate.
    AddSlice {
        /// Slice name, at most 256 characters.
        name: String,
        /// Slice rectangle in canvas pixels.
        bounds: Bounds,
        /// 9-slice center, relative to the slice's top-left corner; must fit inside it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        center: Option<Bounds>,
        /// Pivot point `[x, y]`, relative to the slice's top-left corner.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pivot: Option<Point>,
        /// First frame this key applies to. Defaults to 0.
        #[serde(default)]
        frame: usize,
        /// Slice color shown in Aseprite. Defaults to blue for a new slice; an existing slice
        /// keeps its color unless this is given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<ColorRef>,
    },
    /// Removes every slice with this name.
    RemoveSlice {
        /// Slice name.
        name: String,
    },
}

impl Op {
    /// The `"op"` name of this operation, such as `"add_layer"`.
    pub fn name(&self) -> &'static str {
        match self {
            Op::AddLayer { .. } => "add_layer",
            Op::RenameLayer { .. } => "rename_layer",
            Op::DeleteLayer { .. } => "delete_layer",
            Op::MoveLayer { .. } => "move_layer",
            Op::SetLayer { .. } => "set_layer",
            Op::DuplicateLayer { .. } => "duplicate_layer",
            Op::MergeDown { .. } => "merge_down",
            Op::Flatten {} => "flatten",
            Op::AddFrame { .. } => "add_frame",
            Op::DeleteFrame { .. } => "delete_frame",
            Op::SetFrameDuration { .. } => "set_frame_duration",
            Op::LinkCels { .. } => "link_cels",
            Op::UnlinkCel { .. } => "unlink_cel",
            Op::SetCel { .. } => "set_cel",
            Op::ClearCel { .. } => "clear_cel",
            Op::AddTag { .. } => "add_tag",
            Op::RemoveTag { .. } => "remove_tag",
            Op::SetUserData { .. } => "set_user_data",
            Op::Pixels { .. } => "pixels",
            Op::PixelsGrid { .. } => "pixels_grid",
            Op::Line { .. } => "line",
            Op::Rect { .. } => "rect",
            Op::Ellipse { .. } => "ellipse",
            Op::Polygon { .. } => "polygon",
            Op::Curve { .. } => "curve",
            Op::Ribbon { .. } => "ribbon",
            Op::Fill { .. } => "fill",
            Op::Gradient { .. } => "gradient",
            Op::Erase { .. } => "erase",
            Op::Text { .. } => "text",
            Op::Select { .. } => "select",
            Op::Deselect {} => "deselect",
            Op::InvertSelection {} => "invert_selection",
            Op::GrowSelection { .. } => "grow_selection",
            Op::ShrinkSelection { .. } => "shrink_selection",
            Op::Move { .. } => "move",
            Op::CopyTo { .. } => "copy_to",
            Op::Flip { .. } => "flip",
            Op::Rotate { .. } => "rotate",
            Op::Scale { .. } => "scale",
            Op::Clear { .. } => "clear",
            Op::Outline { .. } => "outline",
            Op::BrightnessContrast { .. } => "brightness_contrast",
            Op::Hsv { .. } => "hsv",
            Op::Invert { .. } => "invert",
            Op::ReplaceColor { .. } => "replace_color",
            Op::Convolve { .. } => "convolve",
            Op::Despeckle { .. } => "despeckle",
            Op::Shade { .. } => "shade",
            Op::Finish { .. } => "finish",
            Op::SetPalette { .. } => "set_palette",
            Op::SetPaletteColor { .. } => "set_palette_color",
            Op::SortPalette { .. } => "sort_palette",
            Op::AddRamp { .. } => "add_ramp",
            Op::QuantizePalette { .. } => "quantize_palette",
            Op::SnapToPalette { .. } => "snap_to_palette",
            Op::SetPaletteLock { .. } => "set_palette_lock",
            Op::ResizeCanvas { .. } => "resize_canvas",
            Op::ScaleSprite { .. } => "scale_sprite",
            Op::SetColorMode { .. } => "set_color_mode",
            Op::AddSlice { .. } => "add_slice",
            Op::RemoveSlice { .. } => "remove_slice",
        }
    }

    /// The main cel of this operation, when it has one: the `target` that may carry `frames`.
    pub fn target(&self) -> Option<&Target> {
        match self {
            Op::UnlinkCel { target }
            | Op::SetCel { target, .. }
            | Op::ClearCel { target }
            | Op::Pixels { target, .. }
            | Op::PixelsGrid { target, .. }
            | Op::Line { target, .. }
            | Op::Rect { target, .. }
            | Op::Ellipse { target, .. }
            | Op::Polygon { target, .. }
            | Op::Curve { target, .. }
            | Op::Ribbon { target, .. }
            | Op::Fill { target, .. }
            | Op::Gradient { target, .. }
            | Op::Erase { target, .. }
            | Op::Text { target, .. }
            | Op::Move { target, .. }
            | Op::CopyTo { target, .. }
            | Op::Flip { target, .. }
            | Op::Rotate { target, .. }
            | Op::Scale { target, .. }
            | Op::Clear { target }
            | Op::BrightnessContrast { target, .. }
            | Op::Hsv { target, .. }
            | Op::Invert { target, .. }
            | Op::ReplaceColor { target, .. }
            | Op::Convolve { target, .. }
            | Op::Despeckle { target, .. }
            | Op::Shade { target, .. } => Some(target),
            Op::Outline { target, .. } | Op::SnapToPalette { target } => target.as_ref(),
            _ => None,
        }
    }

    /// This operation aimed at one frame: `target.frame` set and `target.frames` cleared. A
    /// `copy_to` pastes onto the same frame of its destination layer.
    pub fn at_frame(&self, frame: usize) -> Op {
        let mut op = self.clone();
        let aim = |t: &mut Target| {
            t.frame = frame;
            t.frames = None;
        };
        match &mut op {
            Op::UnlinkCel { target }
            | Op::SetCel { target, .. }
            | Op::ClearCel { target }
            | Op::Pixels { target, .. }
            | Op::PixelsGrid { target, .. }
            | Op::Line { target, .. }
            | Op::Rect { target, .. }
            | Op::Ellipse { target, .. }
            | Op::Polygon { target, .. }
            | Op::Curve { target, .. }
            | Op::Ribbon { target, .. }
            | Op::Fill { target, .. }
            | Op::Gradient { target, .. }
            | Op::Erase { target, .. }
            | Op::Text { target, .. }
            | Op::Move { target, .. }
            | Op::Flip { target, .. }
            | Op::Rotate { target, .. }
            | Op::Scale { target, .. }
            | Op::Clear { target }
            | Op::BrightnessContrast { target, .. }
            | Op::Hsv { target, .. }
            | Op::Invert { target, .. }
            | Op::ReplaceColor { target, .. }
            | Op::Convolve { target, .. }
            | Op::Despeckle { target, .. }
            | Op::Shade { target, .. } => aim(target),
            Op::Outline { target: Some(target), .. } => aim(target),
            Op::CopyTo { target, to, .. } => {
                aim(target);
                to.frame = frame;
            }
            Op::SnapToPalette { target: Some(target) } => aim(target),
            _ => {}
        }
        op
    }

    /// Whether the operation changes a cel's image, so that cels linked together need it only
    /// once. The cel operations (`unlink_cel`, `set_cel`, `clear_cel`) act on each cel instead.
    pub fn edits_image(&self) -> bool {
        !matches!(self, Op::UnlinkCel { .. } | Op::SetCel { .. } | Op::ClearCel { .. })
    }

    /// The operation's own `frames` field (effects have one), when given.
    pub fn own_frames(&self) -> Option<&FrameSel> {
        match self {
            Op::Outline { frames, .. }
            | Op::BrightnessContrast { frames, .. }
            | Op::Hsv { frames, .. }
            | Op::Invert { frames, .. }
            | Op::ReplaceColor { frames, .. }
            | Op::Convolve { frames, .. }
            | Op::Despeckle { frames, .. }
            | Op::Shade { frames, .. } => frames.as_ref(),
            _ => None,
        }
    }
}
