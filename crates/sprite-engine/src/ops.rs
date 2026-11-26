//! The operations an agent sends to the engine. Each `Op` is one JSON object with an `"op"` field
//! naming the operation; unknown fields are rejected so typos fail loudly.

use crate::refs::{ColorRef, FrameSel, LayerRef, Target};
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
        tile_width: u32,
        /// Tile height in pixels (1..=1024).
        tile_height: u32,
    },
}

/// How a layer's pixels combine with the layers below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlendModeSpec {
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
pub struct RectArea {
    /// One corner `[x, y]`.
    pub from: Point,
    /// The opposite corner `[x, y]` (inclusive).
    pub to: Point,
}

/// One edit to the sprite. A batch of operations applies atomically: if any fails, none apply.
/// Frame indexes start at 0 and refer to the frames as they are when the operation runs, after
/// earlier operations in the same batch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// Adds a layer. It becomes the topmost layer of its parent unless `index` is given.
    AddLayer {
        /// Name of the new layer.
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
        /// New name.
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
        /// Show or hide the layer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        visible: Option<bool>,
        /// Layer opacity, 0..=255.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opacity: Option<u8>,
        /// Blend mode, such as `"normal"`, `"multiply"`, or `"screen"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        blend_mode: Option<BlendModeSpec>,
        /// Lock the layer against edits.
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
        /// Tag name.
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
        /// Text. An empty string clears it.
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
    /// of each row is at `x`. `.` and space are skipped; every other character must be a key of
    /// `legend`.
    PixelsGrid {
        /// The image cel to draw on.
        target: Target,
        /// Canvas x of the first character of each row.
        x: i32,
        /// Canvas y of the first row.
        y: i32,
        /// Rows of characters, top to bottom. At most 2048 rows of 2048 characters.
        rows: Vec<String>,
        /// Color of each character, such as `{ "#": "#000000", "s": { "index": 3 } }`.
        legend: BTreeMap<char, ColorRef>,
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
    /// Fills the whole cel with a two-color gradient from `from` (first color) to `to` (second
    /// color).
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
        /// Only fill the current selection. Fails with `no_selection` when nothing is selected.
        #[serde(default)]
        selection_only: bool,
    },
    /// Erases pixels to transparent: individual `points`, or a filled `rect`. Give exactly one.
    Erase {
        /// The image cel to erase on.
        target: Target,
        /// Pixels to erase, as `[x, y]`. At most 65536.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        points: Option<Vec<Point>>,
        /// A filled rectangle to erase.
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
            Op::Fill { .. } => "fill",
            Op::Gradient { .. } => "gradient",
            Op::Erase { .. } => "erase",
        }
    }
}
