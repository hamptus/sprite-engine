use crate::{
    blend::{blend_pixel, mul_un8, BlendMode},
    canvas::CanvasBuffer,
    color::Rgba,
    error::{check_cel_bytes, check_frames, check_layers, validate_dimensions, SpriteError},
    palette::Palette,
    selection::SelectionMask,
    tilemap::{TileGrid, TileRef, Tileset},
    userdata::UserData,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub type LayerId = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ColorMode {
    #[default]
    Rgba,
    Indexed { transparent_index: u8 },
    Grayscale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TiledMode {
    #[default]
    None,
    X,
    Y,
    Both,
}

impl TiledMode {
    #[inline]
    pub const fn wraps_x(self) -> bool {
        matches!(self, Self::X | Self::Both)
    }

    #[inline]
    pub const fn wraps_y(self) -> bool {
        matches!(self, Self::Y | Self::Both)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SymmetryConfig {
    pub horizontal: bool,
    pub vertical: bool,
    pub diagonal: bool,
    /// Center X coordinate in pixel space (e.g. `16.0` on a 32px wide sprite).
    pub x_axis: f32,
    /// Center Y coordinate in pixel space.
    pub y_axis: f32,
}

impl SymmetryConfig {
    pub fn for_size(width: u32, height: u32) -> Self {
        Self {
            horizontal: false,
            vertical: false,
            diagonal: false,
            x_axis: width as f32 * 0.5,
            y_axis: height as f32 * 0.5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridConfig {
    pub pixel_grid_visible: bool,
    pub tile_grid_visible: bool,
    pub snap_to_grid: bool,
    pub grid_width: u32,
    pub grid_height: u32,
    pub offset_x: i32,
    pub offset_y: i32,
}

impl Default for GridConfig {
    fn default() -> Self {
        Self {
            pixel_grid_visible: true,
            tile_grid_visible: false,
            snap_to_grid: false,
            grid_width: 16,
            grid_height: 16,
            offset_x: 0,
            offset_y: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TintMode {
    #[default]
    RedBlue,
    Ghost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnionSkinConfig {
    pub enabled: bool,
    pub prev_frames: usize,
    pub next_frames: usize,
    pub base_opacity: u8,
    pub tint_mode: TintMode,
    pub in_front: bool,
    pub loop_tag: bool,
}

impl Default for OnionSkinConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            prev_frames: 1,
            next_frames: 1,
            base_opacity: 96,
            tint_mode: TintMode::RedBlue,
            in_front: false,
            loop_tag: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlaybackDirection {
    #[default]
    Forward,
    Reverse,
    PingPong,
    PingPongReverse,
}

impl PlaybackDirection {
    pub const fn to_aseprite_id(self) -> u8 {
        match self {
            Self::Forward => 0,
            Self::Reverse => 1,
            Self::PingPong => 2,
            Self::PingPongReverse => 3,
        }
    }

    pub const fn from_aseprite_id(id: u8) -> Self {
        match id {
            1 => Self::Reverse,
            2 => Self::PingPong,
            3 => Self::PingPongReverse,
            _ => Self::Forward,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
    pub duration_ms: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameTag {
    pub id: u32,
    pub name: String,
    pub from: usize,
    pub to: usize,
    pub direction: PlaybackDirection,
    pub color: Rgba,
    pub repeat: u16,
    /// User data text and properties. The tag color lives in `color`; on `.aseprite` save it is
    /// written as the user data color, so any color stored here is ignored.
    #[serde(default)]
    pub user_data: UserData,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SliceKey {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Optional 9-slice inner center `(x, y, width, height)` relative to slice origin.
    pub center: Option<(i32, i32, u32, u32)>,
    /// Optional pivot `(x, y)` relative to slice origin.
    pub pivot: Option<(i32, i32)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slice {
    pub id: u32,
    pub name: String,
    pub color: Rgba,
    /// The slice bounds from frame `key_frame` on.
    pub key: SliceKey,
    /// Frame where `key` starts to apply (0 for most slices).
    #[serde(default)]
    pub key_frame: usize,
    /// Later keyframes `(frame, key)`, sorted by frame. Each applies from its frame to the end of
    /// the animation or the next keyframe. A key with zero width or height hides the slice.
    #[serde(default)]
    pub later_keys: Vec<(usize, SliceKey)>,
    /// User data text and properties. The slice color lives in `color`; on `.aseprite` save it is
    /// written as the user data color, so any color stored here is ignored.
    #[serde(default)]
    pub user_data: UserData,
}

impl Slice {
    /// The key in effect at `frame`, or `None` before the first keyframe.
    pub fn key_at(&self, frame: usize) -> Option<&SliceKey> {
        if frame < self.key_frame {
            return None;
        }
        self.later_keys
            .iter()
            .rev()
            .find(|(f, _)| *f <= frame)
            .map(|(_, k)| k)
            .or(Some(&self.key))
    }

    /// Every key mutably, the first one included.
    pub fn keys_mut(&mut self) -> impl Iterator<Item = &mut SliceKey> {
        std::iter::once(&mut self.key).chain(self.later_keys.iter_mut().map(|(_, k)| k))
    }

    /// Checks that every keyframe is inside `frame_count` and that `later_keys` is strictly
    /// increasing by frame and after `key_frame`.
    pub fn validate_keys(&self, frame_count: usize) -> Result<(), SpriteError> {
        let mut prev: Option<usize> = None;
        for frame in std::iter::once(self.key_frame).chain(self.later_keys.iter().map(|(f, _)| *f)) {
            if frame >= frame_count {
                return Err(SpriteError::FrameOutOfRange {
                    frame,
                    total: frame_count,
                });
            }
            if prev.is_some_and(|p| frame <= p) {
                return Err(SpriteError::InvalidArgument {
                    message: format!(
                        "Slice '{}' keyframes must be strictly increasing by frame (frame {frame} follows {})",
                        self.name,
                        prev.unwrap_or(0)
                    ),
                });
            }
            prev = Some(frame);
        }
        Ok(())
    }

    /// Moves every keyframe through `map` (`None` drops the key), then restores the ordering
    /// invariant: keys are sorted by frame and when two land on the same frame the later one (in
    /// the original order) wins. Returns false when no key is left.
    fn retime_keys(&mut self, map: impl Fn(usize) -> Option<usize>) -> bool {
        let mut keys: Vec<(usize, SliceKey)> = std::iter::once((self.key_frame, self.key.clone()))
            .chain(std::mem::take(&mut self.later_keys))
            .filter_map(|(f, k)| map(f).map(|f| (f, k)))
            .collect();
        keys.sort_by_key(|(f, _)| *f);
        let mut deduped: Vec<(usize, SliceKey)> = Vec::with_capacity(keys.len());
        for (f, k) in keys {
            match deduped.last_mut() {
                Some(last) if last.0 == f => *last = (f, k),
                _ => deduped.push((f, k)),
            }
        }
        let mut iter = deduped.into_iter();
        let Some((f, k)) = iter.next() else {
            return false;
        };
        self.key_frame = f;
        self.key = k;
        self.later_keys = iter.collect();
        true
    }
}

/// Scales a slice size, keeping 0 (hidden from that frame) as 0 and other sizes at least 1.
fn scale_slice_size(size: u32, factor: f32) -> u32 {
    if size == 0 {
        0
    } else {
        (((size as f32) * factor).round() as u32).max(1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceImage {
    /// Shared copy-on-write, like cel images.
    pub buffer: Arc<CanvasBuffer>,
}

impl ReferenceImage {
    pub fn new(buffer: CanvasBuffer) -> Self {
        Self { buffer: Arc::new(buffer) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayerKind {
    Image,
    Group,
    Tilemap { tileset_id: u32 },
    Reference,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CelData {
    Empty,
    /// Pixels shared copy-on-write: cloning a cel, layer, or document copies no pixels, and
    /// mutating paths go through `Arc::make_mut`, which copies only a buffer that is shared.
    Image(Arc<CanvasBuffer>),
    Linked { source_frame: usize },
    /// Tile references, shared copy-on-write like `Image`.
    Tilemap(Arc<TileGrid>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cel {
    pub opacity: u8,
    pub z_index: i16,
    pub x: i32,
    pub y: i32,
    pub data: CelData,
    /// Precise bounds from the Aseprite cel extra chunk (0x2006), kept for round-trips.
    #[serde(default)]
    pub extra: Option<CelExtra>,
    #[serde(default)]
    pub user_data: UserData,
}

/// Aseprite cel extra data (chunk 0x2006). Positions and sizes are raw 16.16 fixed point values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CelExtra {
    /// Bit 1 means the precise bounds are set.
    pub flags: u32,
    pub precise_x: i32,
    pub precise_y: i32,
    pub width: i32,
    pub height: i32,
}

/// Color profile of the sprite (Aseprite chunk 0x2007).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorProfile {
    /// 0 = none, 1 = sRGB, 2 = embedded ICC profile.
    pub profile_type: u16,
    /// Bit 1 means `fixed_gamma` is used.
    pub flags: u16,
    /// Gamma as raw 16.16 fixed point (`0x0001_0000` is 1.0, linear).
    pub fixed_gamma: i32,
    /// ICC profile bytes, used when `profile_type` is 2.
    pub icc: Vec<u8>,
}

impl ColorProfile {
    pub fn srgb() -> Self {
        Self {
            profile_type: 1,
            flags: 0,
            fixed_gamma: 0,
            icc: Vec::new(),
        }
    }
}

/// One entry of the Aseprite external files chunk (0x2008).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalFile {
    /// Entry id referenced by tilesets, palettes, or extension properties.
    pub id: u32,
    /// 0 = palette, 1 = tileset, 2 = extension name for properties, 3 = extension for tile management.
    pub kind: u8,
    /// File name or extension id such as `publisher/ExtensionName`.
    pub name: String,
}

/// A chunk the decoder does not interpret, kept byte for byte and written back in its frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawChunk {
    pub frame: usize,
    pub chunk_type: u16,
    /// Chunk payload, without the 6-byte size and type header.
    pub data: Vec<u8>,
}

impl Cel {
    pub fn empty() -> Self {
        Self {
            opacity: 255,
            z_index: 0,
            x: 0,
            y: 0,
            data: CelData::Empty,
            extra: None,
            user_data: UserData::default(),
        }
    }

    pub fn with_image(buf: CanvasBuffer) -> Self {
        Self {
            opacity: 255,
            z_index: 0,
            x: 0,
            y: 0,
            data: CelData::Image(Arc::new(buf)),
            extra: None,
            user_data: UserData::default(),
        }
    }

    pub fn with_tilemap(grid: TileGrid) -> Self {
        Self {
            opacity: 255,
            z_index: 0,
            x: 0,
            y: 0,
            data: CelData::Tilemap(Arc::new(grid)),
            extra: None,
            user_data: UserData::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub kind: LayerKind,
    pub parent_id: Option<LayerId>,
    pub visible: bool,
    pub locked: bool,
    pub continuous: bool,
    pub collapsed: bool,
    pub opacity: u8,
    pub blend_mode: BlendMode,
    pub cels: Vec<Cel>,
    pub reference: Option<ReferenceImage>,
    /// Aseprite layer UUID, present when the file header has flag 4.
    #[serde(default)]
    pub uuid: Option<[u8; 16]>,
    /// Aseprite layer flag 4: the layer cannot be moved.
    #[serde(default)]
    pub lock_movement: bool,
    /// Aseprite layer flag 8: the layer is the sprite background.
    #[serde(default)]
    pub background: bool,
    /// Aseprite layer flag 64: the layer is a reference layer.
    #[serde(default)]
    pub reference_layer: bool,
    #[serde(default)]
    pub user_data: UserData,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub name: String,
    width: u32,
    height: u32,
    pub pixel_aspect: (u8, u8),
    pub color_mode: ColorMode,
    pub palette: Palette,
    layers: Vec<Layer>,
    frames: Vec<Frame>,
    tags: Vec<FrameTag>,
    slices: Vec<Slice>,
    tilesets: Vec<Tileset>,
    pub active_layer_id: LayerId,
    pub active_frame: usize,
    pub symmetry: SymmetryConfig,
    pub tiled_mode: TiledMode,
    pub grid: GridConfig,
    pub onion_skin: OnionSkinConfig,
    next_id: u32,
    /// Sprite-level user data.
    #[serde(default)]
    pub user_data: UserData,
    /// Aseprite header flag 2 ("group layers have a valid blend mode and opacity"), kept for
    /// round-trips. Aseprite 1.3.18 ignores group opacity and blend mode even when it is set, so
    /// the compositor does too.
    #[serde(default)]
    pub group_blend_valid: bool,
    #[serde(default)]
    pub color_profile: Option<ColorProfile>,
    #[serde(default)]
    pub external_files: Vec<ExternalFile>,
    /// Unrecognized `.aseprite` chunks, preserved for pass-through on save.
    #[serde(default)]
    pub unknown_chunks: Vec<RawChunk>,
    /// The active selection in canvas pixels, never empty when present. Saved in projects (so
    /// it survives a save and load and is part of undo) but not in `.aseprite` files. Changing
    /// the canvas size clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selection: Option<Arc<SelectionMask>>,
    /// When set, hosts snap every edited pixel to the nearest palette color. Saved in projects
    /// (so it is part of undo) but not in `.aseprite` files.
    #[serde(default)]
    pub palette_lock: bool,
}

/// Bytes of a tilemap grid of `cols` x `rows` tile references.
pub fn tile_grid_bytes(cols: u32, rows: u32) -> u64 {
    cols as u64 * rows as u64 * std::mem::size_of::<TileRef>() as u64
}

/// Identity and size of the copy-on-write buffer behind a cel, if it holds one.
fn cel_data_buffer(data: &CelData) -> Option<(*const (), u64)> {
    match data {
        CelData::Image(buf) => Some((Arc::as_ptr(buf).cast(), buf.raw_rgba().len() as u64)),
        CelData::Tilemap(grid) => Some((Arc::as_ptr(grid).cast(), tile_grid_bytes(grid.cols, grid.rows))),
        CelData::Empty | CelData::Linked { .. } => None,
    }
}

/// Bytes held by a cel's own data (zero for empty and linked cels).
fn cel_data_bytes(data: &CelData) -> u64 {
    cel_data_buffer(data).map_or(0, |(_, bytes)| bytes)
}

impl Document {
    pub fn new(
        name: impl Into<String>,
        width: u32,
        height: u32,
        color_mode: ColorMode,
    ) -> Result<Self, SpriteError> {
        validate_dimensions(width, height)?;
        let layer_id = 1;
        let layer = Layer {
            id: layer_id,
            name: "Layer 1".into(),
            kind: LayerKind::Image,
            parent_id: None,
            visible: true,
            locked: false,
            continuous: false,
            collapsed: false,
            opacity: 255,
            blend_mode: BlendMode::Normal,
            // Blank cels stay empty and hold no pixels until something is drawn on them.
            cels: vec![Cel::empty()],
            reference: None,
            uuid: None,
            lock_movement: false,
            background: false,
            reference_layer: false,
            user_data: UserData::default(),
        };
        let palette = match color_mode {
            ColorMode::Grayscale => Palette::preset("grayscale-16").unwrap_or_default(),
            _ => Palette::default(),
        };

        Ok(Self {
            name: name.into(),
            width,
            height,
            pixel_aspect: (1, 1),
            color_mode,
            palette,
            layers: vec![layer],
            frames: vec![Frame { duration_ms: 100 }],
            tags: Vec::new(),
            slices: Vec::new(),
            tilesets: Vec::new(),
            active_layer_id: layer_id,
            active_frame: 0,
            symmetry: SymmetryConfig::for_size(width, height),
            tiled_mode: TiledMode::None,
            grid: GridConfig::default(),
            onion_skin: OnionSkinConfig::default(),
            next_id: 2,
            user_data: UserData::default(),
            color_profile: None,
            external_files: Vec::new(),
            unknown_chunks: Vec::new(),
            group_blend_valid: false,
            palette_lock: false,
            selection: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_decoded_parts(
        name: impl Into<String>,
        width: u32,
        height: u32,
        pixel_aspect: (u8, u8),
        color_mode: ColorMode,
        palette: Palette,
        layers: Vec<Layer>,
        frames: Vec<Frame>,
        tags: Vec<FrameTag>,
        slices: Vec<Slice>,
        tilesets: Vec<Tileset>,
        grid: GridConfig,
    ) -> Result<Self, SpriteError> {
        validate_dimensions(width, height)?;
        check_frames(frames.len())?;
        check_layers(layers.len())?;
        let frames = if frames.is_empty() {
            vec![Frame { duration_ms: 100 }]
        } else {
            frames
        };
        let mut layers = layers;
        if layers.is_empty() {
            let cels = (0..frames.len()).map(|_| Cel::empty()).collect();
            layers.push(Layer {
                id: 1,
                name: "Layer 1".into(),
                kind: LayerKind::Image,
                parent_id: None,
                visible: true,
                locked: false,
                continuous: false,
                collapsed: false,
                opacity: 255,
                blend_mode: BlendMode::Normal,
                cels,
                reference: None,
                uuid: None,
                lock_movement: false,
                background: false,
                reference_layer: false,
                user_data: UserData::default(),
            });
        }
        let max_id = layers
            .iter()
            .map(|l| l.id)
            .chain(tags.iter().map(|t| t.id))
            .chain(slices.iter().map(|s| s.id))
            .chain(tilesets.iter().map(|t| t.id))
            .max()
            .unwrap_or(1);
        let active_layer_id = layers
            .iter()
            .rev()
            .find(|l| matches!(l.kind, LayerKind::Image | LayerKind::Tilemap { .. }))
            .or_else(|| layers.last())
            .map(|l| l.id)
            .unwrap_or(1);

        let doc = Self {
            name: name.into(),
            width,
            height,
            pixel_aspect: (pixel_aspect.0.max(1), pixel_aspect.1.max(1)),
            color_mode,
            palette,
            layers,
            frames,
            tags,
            slices,
            tilesets,
            active_layer_id,
            active_frame: 0,
            symmetry: SymmetryConfig::for_size(width, height),
            tiled_mode: TiledMode::None,
            grid,
            onion_skin: OnionSkinConfig::default(),
            next_id: max_id.saturating_add(1),
            user_data: UserData::default(),
            color_profile: None,
            external_files: Vec::new(),
            unknown_chunks: Vec::new(),
            group_blend_valid: false,
            palette_lock: false,
            selection: None,
        };
        doc.validate()?;
        Ok(doc)
    }

    /// Validates all structural invariants of a `Document` (dimensions, buffer byte lengths,
    /// frame counts, acyclic layer parenting, linked cel targets, and tilemap dimensions).
    pub fn validate(&self) -> Result<(), SpriteError> {
        validate_dimensions(self.width, self.height)?;
        check_frames(self.frames.len())?;
        check_layers(self.layers.len())?;
        check_cel_bytes(self.cel_pixel_bytes())?;
        if self.frames.is_empty() {
            return Err(SpriteError::InvalidArgument {
                message: "Document must have at least one frame".into(),
            });
        }
        if self.active_frame >= self.frames.len() {
            return Err(SpriteError::FrameOutOfRange {
                frame: self.active_frame,
                total: self.frames.len(),
            });
        }
        if self.layers.is_empty() {
            return Err(SpriteError::InvalidArgument {
                message: "Document must have at least one layer".into(),
            });
        }
        for slice in &self.slices {
            slice.validate_keys(self.frames.len())?;
        }
        if self.palette.colors().is_empty() {
            return Err(SpriteError::PaletteError {
                message: "Document palette must not be empty".into(),
            });
        }
        if self.layer(self.active_layer_id).is_none() {
            return Err(SpriteError::LayerNotFound {
                layer_id: self.active_layer_id,
            });
        }
        if let Some(sel) = &self.selection {
            if sel.width() != self.width || sel.height() != self.height {
                return Err(SpriteError::InvalidArgument {
                    message: format!(
                        "Selection is {}x{} but the sprite is {}x{}",
                        sel.width(),
                        sel.height(),
                        self.width,
                        self.height
                    ),
                });
            }
        }

        let expected_rgba_len = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or(SpriteError::InvalidDimensions {
                width: self.width,
                height: self.height,
            })?;

        let mut seen_ids = std::collections::HashSet::with_capacity(self.layers.len());
        for l in &self.layers {
            if !seen_ids.insert(l.id) {
                return Err(SpriteError::InvalidArgument {
                    message: format!("Duplicate layer id {}", l.id),
                });
            }
            // Verify parent_id chain is valid and acyclic
            let mut cur_pid = l.parent_id;
            let mut hops = 0usize;
            while let Some(pid) = cur_pid {
                hops += 1;
                if hops > self.layers.len() {
                    return Err(SpriteError::InvalidArgument {
                        message: format!("Cyclic layer parent chain detected at layer {}", l.id),
                    });
                }
                let parent = self.layer(pid).ok_or(SpriteError::LayerNotFound {
                    layer_id: pid,
                })?;
                if parent.kind != LayerKind::Group {
                    return Err(SpriteError::IncompatibleLayerKind { layer_id: pid });
                }
                cur_pid = parent.parent_id;
            }

            if matches!(l.kind, LayerKind::Image | LayerKind::Tilemap { .. })
                && l.cels.len() != self.frames.len()
            {
                return Err(SpriteError::InvalidArgument {
                    message: format!(
                        "Layer '{}' cel count ({}) does not match frame count ({})",
                        l.name,
                        l.cels.len(),
                        self.frames.len()
                    ),
                });
            }

            for (f_idx, cel) in l.cels.iter().enumerate() {
                match &cel.data {
                    CelData::Empty => {}
                    CelData::Image(buf) => {
                        if buf.width() != self.width
                            || buf.height() != self.height
                            || buf.raw_rgba().len() != expected_rgba_len
                        {
                            return Err(SpriteError::InvalidDimensions {
                                width: buf.width(),
                                height: buf.height(),
                            });
                        }
                    }
                    CelData::Linked { source_frame } => {
                        if *source_frame >= self.frames.len() || *source_frame == f_idx {
                            return Err(SpriteError::InvalidArgument {
                                message: format!(
                                    "Invalid linked cel at frame {f_idx} -> {source_frame}"
                                ),
                            });
                        }
                    }
                    CelData::Tilemap(grid) => {
                        validate_dimensions(grid.cols, grid.rows)?;
                        let expected_cells = (grid.cols as usize)
                            .checked_mul(grid.rows as usize)
                            .ok_or(SpriteError::InvalidDimensions {
                                width: grid.cols,
                                height: grid.rows,
                            })?;
                        if grid.cells.len() != expected_cells {
                            return Err(SpriteError::InvalidArgument {
                                message: "TileGrid cells length mismatch".into(),
                            });
                        }
                    }
                }
            }

            if let Some(ref_img) = &l.reference {
                validate_dimensions(ref_img.buffer.width(), ref_img.buffer.height())?;
                let ref_len = (ref_img.buffer.width() as usize)
                    .checked_mul(ref_img.buffer.height() as usize)
                    .and_then(|px| px.checked_mul(4))
                    .ok_or(SpriteError::InvalidDimensions {
                        width: ref_img.buffer.width(),
                        height: ref_img.buffer.height(),
                    })?;
                if ref_img.buffer.raw_rgba().len() != ref_len {
                    return Err(SpriteError::InvalidDimensions {
                        width: ref_img.buffer.width(),
                        height: ref_img.buffer.height(),
                    });
                }
            }
        }

        for ts in &self.tilesets {
            validate_dimensions(ts.tile_width, ts.tile_height)?;
            let ts_len = (ts.tile_width as usize)
                .checked_mul(ts.tile_height as usize)
                .and_then(|px| px.checked_mul(4))
                .ok_or(SpriteError::InvalidDimensions {
                    width: ts.tile_width,
                    height: ts.tile_height,
                })?;
            for tb in &ts.tiles {
                if tb.width() != ts.tile_width
                    || tb.height() != ts.tile_height
                    || tb.raw_rgba().len() != ts_len
                {
                    return Err(SpriteError::InvalidDimensions {
                        width: tb.width(),
                        height: tb.height(),
                    });
                }
            }
        }

        Ok(())
    }

    /// The active selection, shared (cloning the `Arc` copies no mask). `None` when nothing is
    /// selected.
    pub fn selection(&self) -> Option<Arc<SelectionMask>> {
        self.selection.clone()
    }

    /// Replaces the selection. An empty mask clears it. The mask must match the canvas size.
    pub fn set_selection(&mut self, mask: Option<SelectionMask>) -> Result<(), SpriteError> {
        match mask {
            Some(m) if !m.is_empty() => {
                if m.width() != self.width || m.height() != self.height {
                    return Err(SpriteError::InvalidArgument {
                        message: format!(
                            "Selection is {}x{} but the sprite is {}x{}",
                            m.width(),
                            m.height(),
                            self.width,
                            self.height
                        ),
                    });
                }
                self.selection = Some(Arc::new(m));
            }
            _ => self.selection = None,
        }
        Ok(())
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Bytes of one tilemap cel grid for `tileset_id` covering a `width` x `height` canvas.
    fn tilemap_cel_bytes(&self, tileset_id: u32, width: u32, height: u32) -> u64 {
        let (tw, th) = self
            .tileset(tileset_id)
            .map(|t| (t.tile_width.max(1), t.tile_height.max(1)))
            .unwrap_or((16, 16));
        tile_grid_bytes(width.div_ceil(tw), height.div_ceil(th))
    }

    /// Total bytes of cel data the sprite holds: RGBA bytes of every image cel, tileset tile, and
    /// reference image, plus the tile references of every tilemap cel. Empty and linked cels add
    /// nothing, so a linked cel counts once and blank cels count zero. Cels that share one buffer
    /// copy-on-write (after duplicating a frame or a layer) still count once per cel, because an
    /// edit splits them, so this is the most memory the sprite can need without passing another
    /// cap check. Capped at `MAX_CEL_BYTES`.
    pub fn cel_pixel_bytes(&self) -> u64 {
        let mut total = 0u64;
        self.for_each_shared_buffer(|_, bytes| total += bytes);
        total
    }

    /// Visits every copy-on-write buffer the document holds, with its identity (the `Arc` pointer)
    /// and its size in bytes: image cels and tilemap cels in layer then frame order, reference
    /// images, then tileset tiles. Used to measure memory and sharing.
    pub fn for_each_shared_buffer(&self, mut f: impl FnMut(*const (), u64)) {
        for layer in &self.layers {
            for cel in &layer.cels {
                if let Some((ptr, bytes)) = cel_data_buffer(&cel.data) {
                    f(ptr, bytes);
                }
            }
            if let Some(reference) = &layer.reference {
                f(Arc::as_ptr(&reference.buffer).cast(), reference.buffer.raw_rgba().len() as u64);
            }
        }
        for ts in &self.tilesets {
            for tile in &ts.tiles {
                f(Arc::as_ptr(tile).cast(), tile.raw_rgba().len() as u64);
            }
        }
    }

    /// Bytes held by one layer's cels and reference image.
    fn layer_pixel_bytes(layer: &Layer) -> u64 {
        let cels: u64 = layer.cels.iter().map(|c| cel_data_bytes(&c.data)).sum();
        cels + layer.reference.as_ref().map_or(0, |r| r.buffer.raw_rgba().len() as u64)
    }

    /// Fails with `LimitExceeded` when adding `additional` pixel bytes would pass `MAX_CEL_BYTES`.
    fn check_added_pixel_bytes(&self, additional: u64) -> Result<(), SpriteError> {
        check_cel_bytes(self.cel_pixel_bytes().saturating_add(additional))
    }

    #[inline]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[inline]
    pub fn height(&self) -> u32 {
        self.height
    }

    #[inline]
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    #[inline]
    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }

    #[inline]
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    #[inline]
    pub fn tags(&self) -> &[FrameTag] {
        &self.tags
    }

    #[inline]
    pub fn slices(&self) -> &[Slice] {
        &self.slices
    }

    #[inline]
    pub fn tilesets(&self) -> &[Tileset] {
        &self.tilesets
    }

    pub fn tileset(&self, tileset_id: u32) -> Option<&Tileset> {
        self.tilesets.iter().find(|t| t.id == tileset_id)
    }

    pub fn tileset_mut(&mut self, tileset_id: u32) -> Option<&mut Tileset> {
        self.tilesets.iter_mut().find(|t| t.id == tileset_id)
    }

    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    pub fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }

    pub fn is_layer_effectively_visible(&self, layer_id: LayerId) -> bool {
        let mut cur = self.layer(layer_id);
        let mut hops = 0usize;
        while let Some(l) = cur {
            if !l.visible {
                return false;
            }
            hops += 1;
            if hops > self.layers.len() {
                break;
            }
            cur = l.parent_id.and_then(|pid| self.layer(pid));
        }
        true
    }

    pub fn is_layer_effectively_locked(&self, layer_id: LayerId) -> bool {
        let mut cur = self.layer(layer_id);
        let mut hops = 0usize;
        while let Some(l) = cur {
            if l.locked {
                return true;
            }
            hops += 1;
            if hops > self.layers.len() {
                break;
            }
            cur = l.parent_id.and_then(|pid| self.layer(pid));
        }
        false
    }

    pub fn coerce_color(&self, color: Rgba) -> Rgba {
        if color.a == 0 {
            return Rgba::TRANSPARENT;
        }
        match self.color_mode {
            ColorMode::Rgba => color,
            ColorMode::Grayscale => color.to_grayscale(),
            ColorMode::Indexed { transparent_index } => {
                let idx = self
                    .palette
                    .nearest_color_index(Rgba::new(color.r, color.g, color.b, 255), Some(transparent_index as usize));
                let mapped = self.palette.get(idx).unwrap_or(color);
                Rgba::new(mapped.r, mapped.g, mapped.b, color.a)
            }
        }
    }

    pub fn coerce_canvas(&self, canvas: &mut CanvasBuffer) {
        if matches!(self.color_mode, ColorMode::Rgba) {
            return;
        }
        for y in 0..canvas.height() as i32 {
            for x in 0..canvas.width() as i32 {
                let px = canvas.get_pixel(x, y);
                if px.a > 0 {
                    canvas.set_pixel(x, y, self.coerce_color(px));
                }
            }
        }
    }

    pub fn coerce_cel(&mut self, layer_id: LayerId, frame: usize) {
        if matches!(self.color_mode, ColorMode::Rgba) {
            return;
        }
        let Ok(src_frame) = self.resolve_cel_source_frame(layer_id, frame) else {
            return;
        };
        let mode = self.color_mode;
        let palette = self.palette.clone();
        // Pixel art repeats few colors, so each distinct color is looked up once.
        let mut cache: std::collections::HashMap<[u8; 3], [u8; 3]> = std::collections::HashMap::new();
        if let Some(layer) = self.layer_mut(layer_id) {
            if let Some(cel) = layer.cels.get_mut(src_frame) {
                if let CelData::Image(buf) = &mut cel.data {
                    for chunk in Arc::make_mut(buf).raw_rgba_mut().chunks_exact_mut(4) {
                        if chunk[3] == 0 {
                            continue;
                        }
                        let src = Rgba::new(chunk[0], chunk[1], chunk[2], chunk[3]);
                        let coerced = match mode {
                            ColorMode::Rgba => src,
                            ColorMode::Grayscale => src.to_grayscale(),
                            ColorMode::Indexed { transparent_index } => {
                                let c = *cache.entry([src.r, src.g, src.b]).or_insert_with(|| {
                                    let idx = palette.nearest_color_index(
                                        Rgba::new(src.r, src.g, src.b, 255),
                                        Some(transparent_index as usize),
                                    );
                                    let c = palette.get(idx).unwrap_or(src);
                                    [c.r, c.g, c.b]
                                });
                                Rgba::new(c[0], c[1], c[2], src.a)
                            }
                        };
                        chunk[0] = coerced.r;
                        chunk[1] = coerced.g;
                        chunk[2] = coerced.b;
                        chunk[3] = coerced.a;
                    }
                }
            }
        }
    }

    pub fn set_color_mode(&mut self, mode: ColorMode) {
        self.color_mode = mode;
        if matches!(mode, ColorMode::Rgba) {
            return;
        }
        let palette = self.palette.clone();
        // Each distinct color is matched to the palette once.
        let mut matched: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
        for layer in &mut self.layers {
            for cel in &mut layer.cels {
                if let CelData::Image(buf) = &mut cel.data {
                    for chunk in Arc::make_mut(buf).raw_rgba_mut().chunks_exact_mut(4) {
                        if chunk[3] == 0 {
                            continue;
                        }
                        let src = Rgba::new(chunk[0], chunk[1], chunk[2], chunk[3]);
                        let coerced = match mode {
                            ColorMode::Rgba => src,
                            ColorMode::Grayscale => src.to_grayscale(),
                            ColorMode::Indexed { transparent_index } => {
                                let idx = *matched.entry([src.r, src.g, src.b]).or_insert_with(|| {
                                    palette.nearest_color_index(Rgba::new(src.r, src.g, src.b, 255), Some(transparent_index as usize))
                                });
                                let c = palette.get(idx).unwrap_or(src);
                                Rgba::new(c.r, c.g, c.b, src.a)
                            }
                        };
                        chunk[0] = coerced.r;
                        chunk[1] = coerced.g;
                        chunk[2] = coerced.b;
                        chunk[3] = coerced.a;
                    }
                }
            }
        }
    }

    // --- Layer Management ---

    pub fn add_image_layer(
        &mut self,
        name: impl Into<String>,
        parent_id: Option<LayerId>,
    ) -> Result<LayerId, SpriteError> {
        if let Some(pid) = parent_id {
            let parent = self.layer(pid).ok_or(SpriteError::LayerNotFound { layer_id: pid })?;
            if parent.kind != LayerKind::Group {
                return Err(SpriteError::IncompatibleLayerKind { layer_id: pid });
            }
        }
        check_layers(self.layers.len() + 1)?;
        let id = self.alloc_id();
        let cels = (0..self.frames.len()).map(|_| Cel::empty()).collect();
        self.layers.push(Layer {
            id,
            name: name.into(),
            kind: LayerKind::Image,
            parent_id,
            visible: true,
            locked: false,
            continuous: false,
            collapsed: false,
            opacity: 255,
            blend_mode: BlendMode::Normal,
            cels,
            reference: None,
            uuid: None,
            lock_movement: false,
            background: false,
            reference_layer: false,
            user_data: UserData::default(),
        });
        self.active_layer_id = id;
        Ok(id)
    }

    pub fn add_group_layer(
        &mut self,
        name: impl Into<String>,
        parent_id: Option<LayerId>,
    ) -> Result<LayerId, SpriteError> {
        if let Some(pid) = parent_id {
            let parent = self.layer(pid).ok_or(SpriteError::LayerNotFound { layer_id: pid })?;
            if parent.kind != LayerKind::Group {
                return Err(SpriteError::IncompatibleLayerKind { layer_id: pid });
            }
        }
        check_layers(self.layers.len() + 1)?;
        let id = self.alloc_id();
        self.layers.push(Layer {
            id,
            name: name.into(),
            kind: LayerKind::Group,
            parent_id,
            visible: true,
            locked: false,
            continuous: false,
            collapsed: false,
            opacity: 255,
            blend_mode: BlendMode::Normal,
            cels: Vec::new(),
            reference: None,
            uuid: None,
            lock_movement: false,
            background: false,
            reference_layer: false,
            user_data: UserData::default(),
        });
        Ok(id)
    }

    pub fn add_tilemap_layer(
        &mut self,
        name: impl Into<String>,
        tile_width: u32,
        tile_height: u32,
        parent_id: Option<LayerId>,
    ) -> Result<(LayerId, u32), SpriteError> {
        validate_dimensions(tile_width, tile_height)?;
        if let Some(pid) = parent_id {
            let parent = self.layer(pid).ok_or(SpriteError::LayerNotFound { layer_id: pid })?;
            if parent.kind != LayerKind::Group {
                return Err(SpriteError::IncompatibleLayerKind { layer_id: pid });
            }
        }
        check_layers(self.layers.len() + 1)?;
        let grid_bytes = tile_grid_bytes(self.width.div_ceil(tile_width), self.height.div_ceil(tile_height));
        self.check_added_pixel_bytes(
            (tile_width as u64 * tile_height as u64 * 4).saturating_add(grid_bytes * self.frames.len() as u64),
        )?;
        let tileset_id = self.alloc_id();
        let name_str = name.into();
        let tileset = Tileset::new(tileset_id, format!("{name_str} Tileset"), tile_width, tile_height)?;
        self.tilesets.push(tileset);

        let cols = self.width.div_ceil(tile_width);
        let rows = self.height.div_ceil(tile_height);
        let layer_id = self.alloc_id();
        let cels = (0..self.frames.len())
            .map(|_| Cel::with_tilemap(TileGrid::new(cols, rows)))
            .collect();
        self.layers.push(Layer {
            id: layer_id,
            name: name_str,
            kind: LayerKind::Tilemap { tileset_id },
            parent_id,
            visible: true,
            locked: false,
            continuous: false,
            collapsed: false,
            opacity: 255,
            blend_mode: BlendMode::Normal,
            cels,
            reference: None,
            uuid: None,
            lock_movement: false,
            background: false,
            reference_layer: false,
            user_data: UserData::default(),
        });
        self.active_layer_id = layer_id;
        Ok((layer_id, tileset_id))
    }

    pub fn add_reference_layer(
        &mut self,
        name: impl Into<String>,
        reference: ReferenceImage,
    ) -> Result<LayerId, SpriteError> {
        check_layers(self.layers.len() + 1)?;
        self.check_added_pixel_bytes(reference.buffer.raw_rgba().len() as u64)?;
        let id = self.alloc_id();
        self.layers.push(Layer {
            id,
            name: name.into(),
            kind: LayerKind::Reference,
            parent_id: None,
            visible: true,
            locked: false,
            continuous: false,
            collapsed: false,
            opacity: 140,
            blend_mode: BlendMode::Normal,
            cels: Vec::new(),
            reference: Some(reference),
            uuid: None,
            lock_movement: false,
            background: false,
            reference_layer: false,
            user_data: UserData::default(),
        });
        Ok(id)
    }

    pub fn add_tile_to_tileset(&mut self, tileset_id: u32, tile: CanvasBuffer) -> Result<u32, SpriteError> {
        self.check_added_pixel_bytes(tile.raw_rgba().len() as u64)?;
        let ts = self
            .tileset_mut(tileset_id)
            .ok_or(SpriteError::TilesetNotFound { tileset_id })?;
        ts.add_tile(tile)
    }

    pub fn set_tilemap_cell(
        &mut self,
        layer_id: LayerId,
        frame: usize,
        col: u32,
        row: u32,
        tile: TileRef,
    ) -> Result<(), SpriteError> {
        if frame >= self.frames.len() {
            return Err(SpriteError::FrameOutOfRange {
                frame,
                total: self.frames.len(),
            });
        }
        if self.is_layer_effectively_locked(layer_id) {
            let name = self.layer(layer_id).map(|l| l.name.clone()).unwrap_or_default();
            return Err(SpriteError::LayerLocked { name });
        }
        let target_frame = self.resolve_cel_source_frame(layer_id, frame)?;
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        let LayerKind::Tilemap { tileset_id } = layer.kind else {
            return Err(SpriteError::IncompatibleLayerKind { layer_id });
        };
        let _ = tileset_id;
        if let CelData::Tilemap(grid) = &mut layer.cels[target_frame].data {
            Arc::make_mut(grid).set(col, row, tile);
            Ok(())
        } else {
            Err(SpriteError::IncompatibleLayerKind { layer_id })
        }
    }

    pub fn set_layer_visible(&mut self, layer_id: LayerId, visible: bool) -> Result<(), SpriteError> {
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        layer.visible = visible;
        Ok(())
    }

    pub fn set_layer_locked(&mut self, layer_id: LayerId, locked: bool) -> Result<(), SpriteError> {
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        layer.locked = locked;
        Ok(())
    }

    /// Sets a layer's opacity. Group layers only accept 255: Aseprite does not render or save
    /// group opacity, so any other value could not round-trip.
    pub fn set_layer_opacity(&mut self, layer_id: LayerId, opacity: u8) -> Result<(), SpriteError> {
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        if layer.kind == LayerKind::Group && opacity != 255 {
            return Err(SpriteError::IncompatibleLayerKind { layer_id });
        }
        layer.opacity = opacity;
        Ok(())
    }

    /// Sets a layer's blend mode. Group layers only accept `Normal`: Aseprite does not render or
    /// save group blend modes, so any other mode could not round-trip.
    pub fn set_layer_blend_mode(&mut self, layer_id: LayerId, mode: BlendMode) -> Result<(), SpriteError> {
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        if layer.kind == LayerKind::Group && mode != BlendMode::Normal {
            return Err(SpriteError::IncompatibleLayerKind { layer_id });
        }
        layer.blend_mode = mode;
        Ok(())
    }

    pub fn rename_layer(&mut self, layer_id: LayerId, name: impl Into<String>) -> Result<(), SpriteError> {
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        layer.name = name.into();
        Ok(())
    }

    pub fn duplicate_layer(&mut self, layer_id: LayerId) -> Result<LayerId, SpriteError> {
        let idx = self
            .layers
            .iter()
            .position(|l| l.id == layer_id)
            .ok_or(SpriteError::LayerNotFound { layer_id })?;
        check_layers(self.layers.len() + 1)?;
        self.check_added_pixel_bytes(Self::layer_pixel_bytes(&self.layers[idx]))?;
        // Shares the source layer's pixels copy-on-write.
        let mut cloned = self.layers[idx].clone();
        let new_id = self.alloc_id();
        cloned.id = new_id;
        // A UUID identifies one layer, so the copy must not reuse it.
        cloned.uuid = None;
        cloned.name = format!("{} Copy", cloned.name);
        self.layers.insert(idx + 1, cloned);
        self.active_layer_id = new_id;
        Ok(new_id)
    }

    pub fn delete_layer(&mut self, layer_id: LayerId) -> Result<(), SpriteError> {
        let drawables = self
            .layers
            .iter()
            .filter(|l| matches!(l.kind, LayerKind::Image | LayerKind::Tilemap { .. }))
            .count();
        let target = self.layer(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        if drawables <= 1 && matches!(target.kind, LayerKind::Image | LayerKind::Tilemap { .. }) {
            return Err(SpriteError::InvalidArgument {
                message: "Cannot delete the last drawable layer".into(),
            });
        }
        // Collect layer_id and any nested group children
        let mut to_remove = vec![layer_id];
        let mut changed = true;
        while changed {
            changed = false;
            for l in &self.layers {
                if let Some(pid) = l.parent_id {
                    if to_remove.contains(&pid) && !to_remove.contains(&l.id) {
                        to_remove.push(l.id);
                        changed = true;
                    }
                }
            }
        }
        self.layers.retain(|l| !to_remove.contains(&l.id));
        if to_remove.contains(&self.active_layer_id) {
            if let Some(first) = self
                .layers
                .iter()
                .rev()
                .find(|l| matches!(l.kind, LayerKind::Image | LayerKind::Tilemap { .. }))
                .or_else(|| self.layers.last())
            {
                self.active_layer_id = first.id;
            }
        }
        Ok(())
    }

    pub fn move_layer(&mut self, layer_id: LayerId, new_index: usize) -> Result<(), SpriteError> {
        let idx = self
            .layers
            .iter()
            .position(|l| l.id == layer_id)
            .ok_or(SpriteError::LayerNotFound { layer_id })?;
        let layer = self.layers.remove(idx);
        let dest = new_index.min(self.layers.len());
        self.layers.insert(dest, layer);
        Ok(())
    }

    pub fn merge_layer_down(&mut self, layer_id: LayerId) -> Result<LayerId, SpriteError> {
        let idx = self
            .layers
            .iter()
            .position(|l| l.id == layer_id)
            .ok_or(SpriteError::LayerNotFound { layer_id })?;
        if idx == 0 {
            return Err(SpriteError::InvalidArgument {
                message: "Bottom layer has no layer below to merge into".into(),
            });
        }
        let lower_id = self.layers[idx - 1].id;
        if self.layers[idx].kind != LayerKind::Image || self.layers[idx - 1].kind != LayerKind::Image {
            return Err(SpriteError::IncompatibleLayerKind { layer_id });
        }

        let frame_count = self.frames.len();
        let freed = Self::layer_pixel_bytes(&self.layers[idx]) + Self::layer_pixel_bytes(&self.layers[idx - 1]);
        let mut projected = self.cel_pixel_bytes().saturating_sub(freed);
        let mut merged_cels = Vec::with_capacity(frame_count);
        for f in 0..frame_count {
            let mut canvas = CanvasBuffer::new(self.width, self.height)?;
            self.composite_single_layer_cel(&self.layers[idx - 1], f, &mut canvas);
            self.composite_single_layer_cel(&self.layers[idx], f, &mut canvas);
            merged_cels.push(self.cel_from_composite(canvas, &mut projected)?);
        }

        self.layers[idx - 1].cels = merged_cels;
        self.layers.remove(idx);
        self.active_layer_id = lower_id;
        Ok(lower_id)
    }

    /// Wraps a composited frame as a cel, keeping fully transparent results empty, and adds its
    /// bytes to `projected`, failing once that passes `MAX_CEL_BYTES`.
    fn cel_from_composite(&self, canvas: CanvasBuffer, projected: &mut u64) -> Result<Cel, SpriteError> {
        if canvas.is_empty() {
            return Ok(Cel::empty());
        }
        *projected = projected.saturating_add(canvas.raw_rgba().len() as u64);
        check_cel_bytes(*projected)?;
        Ok(Cel::with_image(canvas))
    }

    pub fn flatten_visible_layers(&mut self) -> Result<LayerId, SpriteError> {
        let frame_count = self.frames.len();
        let mut projected = self
            .tilesets
            .iter()
            .flat_map(|ts| ts.tiles.iter())
            .map(|t| t.raw_rgba().len() as u64)
            .sum();
        let mut cels = Vec::with_capacity(frame_count);
        for f in 0..frame_count {
            cels.push(self.cel_from_composite(self.composite_frame(f, false), &mut projected)?);
        }
        let id = self.alloc_id();
        self.layers = vec![Layer {
            id,
            name: "Flattened".into(),
            kind: LayerKind::Image,
            parent_id: None,
            visible: true,
            locked: false,
            continuous: false,
            collapsed: false,
            opacity: 255,
            blend_mode: BlendMode::Normal,
            cels,
            reference: None,
            uuid: None,
            lock_movement: false,
            background: false,
            reference_layer: false,
            user_data: UserData::default(),
        }];
        self.active_layer_id = id;
        Ok(id)
    }

    // --- Frames, Cels & Linked Cels ---

    pub fn cel(&self, layer_id: LayerId, frame: usize) -> Option<&Cel> {
        self.layer(layer_id)?.cels.get(frame)
    }

    pub fn resolve_cel_source_frame(&self, layer_id: LayerId, frame: usize) -> Result<usize, SpriteError> {
        let layer = self.layer(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        if frame >= layer.cels.len() {
            return Err(SpriteError::FrameOutOfRange {
                frame,
                total: layer.cels.len(),
            });
        }
        let mut cur = frame;
        let mut hops = 0usize;
        while let CelData::Linked { source_frame } = layer.cels[cur].data {
            if source_frame >= layer.cels.len() || hops > layer.cels.len() {
                break;
            }
            cur = source_frame;
            hops += 1;
        }
        Ok(cur)
    }

    pub fn cel_image_buffer(&self, layer_id: LayerId, frame: usize) -> Result<Option<&CanvasBuffer>, SpriteError> {
        let src = self.resolve_cel_source_frame(layer_id, frame)?;
        let layer = self.layer(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        match &layer.cels[src].data {
            CelData::Image(buf) => Ok(Some(buf)),
            CelData::Empty => Ok(None),
            _ => Err(SpriteError::IncompatibleLayerKind { layer_id }),
        }
    }

    pub fn ensure_editable_cel_buffer(
        &mut self,
        layer_id: LayerId,
        frame: usize,
    ) -> Result<&mut CanvasBuffer, SpriteError> {
        if frame >= self.frames.len() {
            return Err(SpriteError::FrameOutOfRange {
                frame,
                total: self.frames.len(),
            });
        }
        if self.is_layer_effectively_locked(layer_id) || !self.is_layer_effectively_visible(layer_id) {
            let name = self.layer(layer_id).map(|l| l.name.clone()).unwrap_or_default();
            return Err(SpriteError::LayerLocked { name });
        }
        let src = self.resolve_cel_source_frame(layer_id, frame)?;
        let w = self.width;
        let h = self.height;
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        if layer.kind != LayerKind::Image {
            return Err(SpriteError::IncompatibleLayerKind { layer_id });
        }
        if matches!(layer.cels[src].data, CelData::Empty) {
            check_cel_bytes(self.cel_pixel_bytes().saturating_add(w as u64 * h as u64 * 4))?;
            let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
            layer.cels[src].data = CelData::Image(Arc::new(CanvasBuffer::new(w, h)?));
        }
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        match &mut layer.cels[src].data {
            // Copies the pixels only when another cel or a history entry shares them.
            CelData::Image(buf) => Ok(Arc::make_mut(buf)),
            _ => Err(SpriteError::IncompatibleLayerKind { layer_id }),
        }
    }

    /// Replaces the data of exactly the cel at (`layer_id`, `frame`), with no link resolution,
    /// by a canvas-sized image shared copy-on-write. Fails with a cel bytes limit error, changing
    /// nothing, when the sprite's cel bytes (counted per cel, as `cel_pixel_bytes` does) would
    /// pass `MAX_CEL_BYTES`. Lock and visibility are not checked; callers check them.
    pub fn set_cel_image(&mut self, layer_id: LayerId, frame: usize, image: Arc<CanvasBuffer>) -> Result<(), SpriteError> {
        if frame >= self.frames.len() {
            return Err(SpriteError::FrameOutOfRange {
                frame,
                total: self.frames.len(),
            });
        }
        if image.width() != self.width || image.height() != self.height {
            return Err(SpriteError::InvalidDimensions {
                width: image.width(),
                height: image.height(),
            });
        }
        let current = self.cel_pixel_bytes();
        let layer = self.layer(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        if layer.kind != LayerKind::Image {
            return Err(SpriteError::IncompatibleLayerKind { layer_id });
        }
        let freed = cel_data_bytes(&layer.cels[frame].data);
        check_cel_bytes(current.saturating_sub(freed).saturating_add(image.raw_rgba().len() as u64))?;
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        layer.cels[frame].data = CelData::Image(image);
        Ok(())
    }

    pub fn set_cel_pixel(
        &mut self,
        layer_id: LayerId,
        frame: usize,
        x: i32,
        y: i32,
        color: Rgba,
    ) -> Result<(), SpriteError> {
        let coerced = self.coerce_color(color);
        let buf = self.ensure_editable_cel_buffer(layer_id, frame)?;
        buf.set_pixel(x, y, coerced);
        Ok(())
    }

    pub fn link_cels(&mut self, layer_id: LayerId, frames: &[usize]) -> Result<(), SpriteError> {
        if frames.len() < 2 {
            return Ok(());
        }
        let total = self.frames.len();
        let mut sorted: Vec<usize> = frames.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        if let Some(&bad) = sorted.iter().find(|&&f| f >= total) {
            return Err(SpriteError::FrameOutOfRange { frame: bad, total });
        }

        let root = self.resolve_cel_source_frame(layer_id, sorted[0])?;
        let canonical = sorted[0].min(root);
        let current_bytes = self.cel_pixel_bytes();
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        if !matches!(layer.kind, LayerKind::Image | LayerKind::Tilemap { .. }) {
            return Err(SpriteError::IncompatibleLayerKind { layer_id });
        }
        // A linked canonical cel gains a copy of its source; every other listed cel becomes a link.
        let added = match layer.cels[canonical].data {
            CelData::Linked { source_frame } => layer.cels.get(source_frame).map_or(0, |c| cel_data_bytes(&c.data)),
            _ => 0,
        };
        let freed: u64 = sorted
            .iter()
            .filter(|&&f| f != canonical)
            .map(|&f| cel_data_bytes(&layer.cels[f].data))
            .sum();
        check_cel_bytes((current_bytes + added).saturating_sub(freed))?;

        // Ensure canonical frame owns concrete data rather than a link. An empty canonical cel
        // stays empty; drawing on any linked frame later gives it a buffer.
        if let CelData::Linked { source_frame } = layer.cels[canonical].data {
            let concrete = layer.cels[source_frame].data.clone();
            layer.cels[canonical].data = concrete;
        }

        for &f in &sorted {
            if f != canonical {
                layer.cels[f].data = CelData::Linked {
                    source_frame: canonical,
                };
            }
        }
        Ok(())
    }

    pub fn unlink_cel(&mut self, layer_id: LayerId, frame: usize) -> Result<(), SpriteError> {
        let src = self.resolve_cel_source_frame(layer_id, frame)?;
        if src == frame {
            return Ok(());
        }
        let current_bytes = self.cel_pixel_bytes();
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        check_cel_bytes(current_bytes.saturating_add(cel_data_bytes(&layer.cels[src].data)))?;
        // Shares the source data copy-on-write until either cel is edited.
        let cloned_data = layer.cels[src].data.clone();
        layer.cels[frame].data = cloned_data;
        Ok(())
    }

    pub fn clear_cel(&mut self, layer_id: LayerId, frame: usize) -> Result<(), SpriteError> {
        if frame >= self.frames.len() {
            return Err(SpriteError::FrameOutOfRange {
                frame,
                total: self.frames.len(),
            });
        }
        if self.is_layer_effectively_locked(layer_id) || !self.is_layer_effectively_visible(layer_id) {
            let name = self.layer(layer_id).map(|l| l.name.clone()).unwrap_or_default();
            return Err(SpriteError::LayerLocked { name });
        }
        let src = self.resolve_cel_source_frame(layer_id, frame)?;
        let w = self.width;
        let h = self.height;
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        match layer.kind {
            LayerKind::Image => {
                // A cleared cel holds no pixels.
                layer.cels[src].data = CelData::Empty;
            }
            LayerKind::Tilemap { tileset_id } => {
                let (tw, th) = self
                    .tilesets
                    .iter()
                    .find(|t| t.id == tileset_id)
                    .map(|t| (t.tile_width, t.tile_height))
                    .unwrap_or((16, 16));
                let layer_mut = self.layers.iter_mut().find(|l| l.id == layer_id).unwrap();
                layer_mut.cels[src].data =
                    CelData::Tilemap(Arc::new(TileGrid::new(w.div_ceil(tw), h.div_ceil(th))));
            }
            _ => {
                return Err(SpriteError::IncompatibleLayerKind { layer_id });
            }
        }
        Ok(())
    }

    pub fn set_cel_properties(
        &mut self,
        layer_id: LayerId,
        frame: usize,
        opacity: Option<u8>,
        z_index: Option<i16>,
        offset: Option<(i32, i32)>,
    ) -> Result<(), SpriteError> {
        if offset.is_some() && self.is_layer_effectively_locked(layer_id) {
            let name = self.layer(layer_id).map(|l| l.name.clone()).unwrap_or_default();
            return Err(SpriteError::LayerLocked { name });
        }
        let total = self.frames.len();
        let layer = self.layer_mut(layer_id).ok_or(SpriteError::LayerNotFound { layer_id })?;
        let cel = layer.cels.get_mut(frame).ok_or(SpriteError::FrameOutOfRange { frame, total })?;
        if let Some(op) = opacity {
            cel.opacity = op;
        }
        if let Some(z) = z_index {
            cel.z_index = z;
        }
        if let Some((x, y)) = offset {
            cel.x = x;
            cel.y = y;
        }
        Ok(())
    }

    /// Appends an empty frame and returns its index.
    pub fn add_frame(&mut self, duration_ms: u16) -> Result<usize, SpriteError> {
        self.insert_frame(self.frames.len(), duration_ms)
    }

    /// Inserts an empty frame at index `at` (`0..=frame_count`) and returns `at`. Frames from `at`
    /// on move up one, along with linked cel sources, tags that start or end at or after `at`,
    /// slice keys, and preserved unknown chunks. On continuous layers the new cel links to the cel
    /// before it.
    pub fn insert_frame(&mut self, at: usize, duration_ms: u16) -> Result<usize, SpriteError> {
        let duration_ms = duration_ms.max(1);
        if at > self.frames.len() {
            return Err(SpriteError::FrameOutOfRange {
                frame: at,
                total: self.frames.len(),
            });
        }
        check_frames(self.frames.len() + 1)?;
        // New image cels start empty; only tilemap layers add a grid per frame.
        let new_grid_bytes: u64 = self
            .layers
            .iter()
            .filter_map(|l| match l.kind {
                LayerKind::Tilemap { tileset_id } => Some(self.tilemap_cel_bytes(tileset_id, self.width, self.height)),
                _ => None,
            })
            .sum();
        self.check_added_pixel_bytes(new_grid_bytes)?;
        self.frames.insert(at, Frame { duration_ms });

        let tileset_dims: Vec<(u32, u32, u32)> = self
            .tilesets
            .iter()
            .map(|t| (t.id, t.tile_width, t.tile_height))
            .collect();

        for layer in &mut self.layers {
            if !matches!(layer.kind, LayerKind::Image | LayerKind::Tilemap { .. }) {
                continue;
            }
            for cel in &mut layer.cels {
                if let CelData::Linked { source_frame } = &mut cel.data {
                    if *source_frame >= at {
                        *source_frame += 1;
                    }
                }
            }
            let new_cel = match layer.kind {
                LayerKind::Image if layer.continuous && at > 0 => {
                    let src = match layer.cels[at - 1].data {
                        CelData::Linked { source_frame } => source_frame,
                        _ => at - 1,
                    };
                    Cel {
                        data: CelData::Linked { source_frame: src },
                        ..Cel::empty()
                    }
                }
                LayerKind::Tilemap { tileset_id } => {
                    let (tw, th) = tileset_dims
                        .iter()
                        .find(|(id, _, _)| *id == tileset_id)
                        .map(|(_, w, h)| (*w, *h))
                        .unwrap_or((16, 16));
                    Cel::with_tilemap(TileGrid::new(self.width.div_ceil(tw), self.height.div_ceil(th)))
                }
                _ => Cel::empty(),
            };
            layer.cels.insert(at, new_cel);
        }

        for tag in &mut self.tags {
            if tag.from >= at {
                tag.from += 1;
            }
            if tag.to >= at {
                tag.to += 1;
            }
        }
        // A key set before `at` keeps applying to the new frame.
        for s in &mut self.slices {
            s.retime_keys(|f| Some(if f >= at { f + 1 } else { f }));
        }
        self.shift_unknown_chunks_for_insert(at);
        self.active_frame = at;
        Ok(at)
    }

    /// Moves preserved unknown chunks of frames `at` and later up one frame.
    fn shift_unknown_chunks_for_insert(&mut self, at: usize) {
        for chunk in &mut self.unknown_chunks {
            if chunk.frame >= at {
                chunk.frame += 1;
            }
        }
    }

    pub fn duplicate_frame(&mut self, source_frame: usize) -> Result<usize, SpriteError> {
        if source_frame >= self.frames.len() {
            return Err(SpriteError::FrameOutOfRange {
                frame: source_frame,
                total: self.frames.len(),
            });
        }
        check_frames(self.frames.len() + 1)?;
        let copied_bytes: u64 = self
            .layers
            .iter()
            .filter(|l| matches!(l.kind, LayerKind::Image | LayerKind::Tilemap { .. }) && !l.continuous)
            .map(|l| {
                let concrete = match l.cels[source_frame].data {
                    CelData::Linked { source_frame: sf } => sf,
                    _ => source_frame,
                };
                l.cels.get(concrete).map_or(0, |c| cel_data_bytes(&c.data))
            })
            .sum();
        self.check_added_pixel_bytes(copied_bytes)?;
        let duration_ms = self.frames[source_frame].duration_ms;
        let insert_at = source_frame + 1;
        self.frames.insert(insert_at, Frame { duration_ms });

        for layer in &mut self.layers {
            if !matches!(layer.kind, LayerKind::Image | LayerKind::Tilemap { .. }) {
                continue;
            }
            // Shift any existing linked source_frame references >= insert_at
            for cel in &mut layer.cels {
                if let CelData::Linked { source_frame: sf } = &mut cel.data {
                    if *sf >= insert_at {
                        *sf += 1;
                    }
                }
            }
            let new_cel = if layer.continuous {
                let root = match layer.cels[source_frame].data {
                    CelData::Linked { source_frame: sf } => sf,
                    _ => source_frame,
                };
                Cel {
                    data: CelData::Linked { source_frame: root },
                    ..layer.cels[source_frame].clone()
                }
            } else {
                let concrete_idx = match layer.cels[source_frame].data {
                    CelData::Linked { source_frame: sf } => sf,
                    _ => source_frame,
                };
                Cel {
                    data: layer.cels[concrete_idx].data.clone(),
                    ..layer.cels[source_frame].clone()
                }
            };
            layer.cels.insert(insert_at, new_cel);
        }

        for tag in &mut self.tags {
            if tag.from > source_frame {
                tag.from += 1;
            }
            if tag.to >= source_frame {
                tag.to += 1;
            }
        }
        // The copy at `insert_at` shows the same slice keys as its source frame.
        for s in &mut self.slices {
            s.retime_keys(|f| Some(if f >= insert_at { f + 1 } else { f }));
        }
        self.shift_unknown_chunks_for_insert(insert_at);
        self.active_frame = insert_at;
        Ok(insert_at)
    }

    pub fn delete_frame(&mut self, frame: usize) -> Result<(), SpriteError> {
        if self.frames.len() <= 1 {
            return Err(SpriteError::CannotDeleteLastFrame);
        }
        if frame >= self.frames.len() {
            return Err(SpriteError::FrameOutOfRange {
                frame,
                total: self.frames.len(),
            });
        }

        for layer in &mut self.layers {
            if layer.cels.is_empty() {
                continue;
            }
            // If `frame` owns concrete data and later cels link to `frame`, promote the earliest dependent cel!
            let dependents: Vec<usize> = layer
                .cels
                .iter()
                .enumerate()
                .filter_map(|(idx, cel)| match cel.data {
                    CelData::Linked { source_frame } if source_frame == frame && idx != frame => {
                        Some(idx)
                    }
                    _ => None,
                })
                .collect();

            if let Some(&promoted_idx) = dependents.first() {
                let owned_data = layer.cels[frame].data.clone();
                layer.cels[promoted_idx].data = owned_data;
                for &dep_idx in dependents.iter().skip(1) {
                    layer.cels[dep_idx].data = CelData::Linked {
                        source_frame: promoted_idx,
                    };
                }
            }

            layer.cels.remove(frame);

            // Decrement any source_frame > deleted `frame`
            for cel in &mut layer.cels {
                if let CelData::Linked { source_frame } = &mut cel.data {
                    if *source_frame > frame {
                        *source_frame -= 1;
                    }
                }
            }
        }

        self.frames.remove(frame);
        let max_frame = self.frames.len() - 1;
        self.tags.retain_mut(|tag| {
            if tag.from == frame && tag.to == frame {
                return false;
            }
            if tag.from > frame {
                tag.from -= 1;
            }
            if tag.to >= frame && tag.to > 0 {
                tag.to = (tag.to - 1).min(max_frame);
            }
            tag.from <= tag.to
        });
        // A key starting at the deleted frame keeps applying from the frame that took its place,
        // unless the next frame had its own key, which then wins. When the last frame is deleted
        // its key has nowhere to apply and is dropped; a slice left without keys is removed.
        let new_len = self.frames.len();
        self.slices.retain_mut(|s| {
            s.retime_keys(|f| match f.cmp(&frame) {
                std::cmp::Ordering::Greater => Some(f - 1),
                _ if f >= new_len => None,
                _ => Some(f),
            })
        });
        // Chunks preserved from the deleted frame go with it.
        self.unknown_chunks.retain_mut(|chunk| match chunk.frame.cmp(&frame) {
            std::cmp::Ordering::Equal => false,
            std::cmp::Ordering::Greater => {
                chunk.frame -= 1;
                true
            }
            std::cmp::Ordering::Less => true,
        });
        if self.active_frame >= self.frames.len() {
            self.active_frame = max_frame;
        }
        Ok(())
    }

    pub fn set_frame_duration(&mut self, frame: usize, duration_ms: u16) -> Result<(), SpriteError> {
        let total = self.frames.len();
        let f = self
            .frames
            .get_mut(frame)
            .ok_or(SpriteError::FrameOutOfRange { frame, total })?;
        f.duration_ms = duration_ms.max(1);
        Ok(())
    }

    // --- Frame Tags & Playback ---

    pub fn add_frame_tag(
        &mut self,
        name: impl Into<String>,
        from: usize,
        to: usize,
        direction: PlaybackDirection,
        color: Rgba,
    ) -> Result<u32, SpriteError> {
        let total = self.frames.len();
        if from > to || to >= total {
            return Err(SpriteError::FrameOutOfRange {
                frame: to.max(from),
                total,
            });
        }
        let id = self.alloc_id();
        self.tags.push(FrameTag {
            id,
            name: name.into(),
            from,
            to,
            direction,
            color,
            repeat: 0,
            user_data: UserData::default(),
        });
        Ok(id)
    }

    pub fn tag_mut(&mut self, tag_id: u32) -> Option<&mut FrameTag> {
        self.tags.iter_mut().find(|t| t.id == tag_id)
    }

    pub fn remove_frame_tag(&mut self, tag_id: u32) {
        self.tags.retain(|t| t.id != tag_id);
    }

    pub fn playback_sequence(&self, tag_id: Option<u32>) -> Result<Vec<usize>, SpriteError> {
        if self.frames.is_empty() {
            return Ok(vec![0]);
        }
        let last_frame = self.frames.len() - 1;
        let (from, to, direction) = if let Some(tid) = tag_id {
            let tag = self.tags.iter().find(|t| t.id == tid).ok_or_else(|| {
                SpriteError::InvalidArgument {
                    message: format!("Frame tag {tid} not found"),
                }
            })?;
            let clamped_from = tag.from.min(last_frame);
            let clamped_to = tag.to.min(last_frame).max(clamped_from);
            (clamped_from, clamped_to, tag.direction)
        } else {
            (0, last_frame, PlaybackDirection::Forward)
        };

        let seq: Vec<usize> = match direction {
            PlaybackDirection::Forward => (from..=to).collect(),
            PlaybackDirection::Reverse => (from..=to).rev().collect(),
            PlaybackDirection::PingPong => {
                let mut v: Vec<usize> = (from..=to).collect();
                if to > from + 1 {
                    v.extend(((from + 1)..to).rev());
                }
                v
            }
            PlaybackDirection::PingPongReverse => {
                let mut v: Vec<usize> = (from..=to).rev().collect();
                if to > from + 1 {
                    v.extend((from + 1)..to);
                }
                v
            }
        };
        Ok(seq)
    }

    // --- Slices & Onion Skin ---

    /// Adds a slice and returns its new id. Fails if its keyframes are out of range or unsorted.
    pub fn add_slice(&mut self, mut slice: Slice) -> Result<u32, SpriteError> {
        slice.validate_keys(self.frames.len())?;
        let id = self.alloc_id();
        slice.id = id;
        self.slices.push(slice);
        Ok(id)
    }

    pub fn update_slice(&mut self, slice: Slice) -> Result<(), SpriteError> {
        let existing = self
            .slices
            .iter_mut()
            .find(|s| s.id == slice.id)
            .ok_or_else(|| SpriteError::InvalidArgument {
                message: format!("Slice {} not found", slice.id),
            })?;
        slice.validate_keys(self.frames.len())?;
        *existing = slice;
        Ok(())
    }

    pub fn remove_slice(&mut self, slice_id: u32) {
        self.slices.retain(|s| s.id != slice_id);
    }

    pub fn set_onion_skin(
        &mut self,
        enabled: bool,
        prev_frames: usize,
        next_frames: usize,
        base_opacity: u8,
        tint_mode: TintMode,
        in_front: bool,
    ) {
        self.onion_skin.enabled = enabled;
        self.onion_skin.prev_frames = prev_frames;
        self.onion_skin.next_frames = next_frames;
        self.onion_skin.base_opacity = base_opacity;
        self.onion_skin.tint_mode = tint_mode;
        self.onion_skin.in_front = in_front;
    }

    // --- Sprite & Canvas Resize ---

    pub fn resize_canvas(&mut self, new_width: u32, new_height: u32, offset_x: i32, offset_y: i32) -> Result<(), SpriteError> {
        validate_dimensions(new_width, new_height)?;
        self.check_resized_pixel_bytes(new_width, new_height)?;
        let ts_dims: std::collections::HashMap<u32, (u32, u32)> = self
            .tilesets
            .iter()
            .map(|t| (t.id, (t.tile_width.max(1), t.tile_height.max(1))))
            .collect();
        for layer in &mut self.layers {
            let tile_wh = match layer.kind {
                LayerKind::Tilemap { tileset_id } => ts_dims.get(&tileset_id).copied().unwrap_or((16, 16)),
                _ => (16, 16),
            };
            for cel in &mut layer.cels {
                match &mut cel.data {
                    CelData::Image(buf) => {
                        *buf = Arc::new(buf.resize_canvas(new_width, new_height, offset_x, offset_y)?);
                    }
                    CelData::Tilemap(grid) => {
                        let new_cols = new_width.div_ceil(tile_wh.0);
                        let new_rows = new_height.div_ceil(tile_wh.1);
                        let off_col = offset_x / (tile_wh.0 as i32);
                        let off_row = offset_y / (tile_wh.1 as i32);
                        *grid = Arc::new(grid.resize(new_cols, new_rows, off_col, off_row));
                    }
                    _ => {}
                }
            }
        }
        for s in &mut self.slices {
            for key in s.keys_mut() {
                key.x = key.x.saturating_add(offset_x);
                key.y = key.y.saturating_add(offset_y);
            }
        }
        self.width = new_width;
        self.height = new_height;
        self.selection = None;
        self.symmetry.x_axis = new_width as f32 * 0.5;
        self.symmetry.y_axis = new_height as f32 * 0.5;
        Ok(())
    }

    /// Checks that every image cel resized to `new_width` x `new_height` still fits `MAX_CEL_BYTES`.
    fn check_resized_pixel_bytes(&self, new_width: u32, new_height: u32) -> Result<(), SpriteError> {
        let new_image_bytes = new_width as u64 * new_height as u64 * 4;
        let mut current_cels = 0u64;
        let mut resized_cels = 0u64;
        for layer in &self.layers {
            for cel in &layer.cels {
                match (&cel.data, layer.kind) {
                    (CelData::Image(buf), _) => {
                        current_cels += buf.raw_rgba().len() as u64;
                        resized_cels += new_image_bytes;
                    }
                    (CelData::Tilemap(grid), LayerKind::Tilemap { tileset_id }) => {
                        current_cels += tile_grid_bytes(grid.cols, grid.rows);
                        resized_cels += self.tilemap_cel_bytes(tileset_id, new_width, new_height);
                    }
                    (CelData::Tilemap(grid), _) => {
                        current_cels += tile_grid_bytes(grid.cols, grid.rows);
                        resized_cels += tile_grid_bytes(new_width.div_ceil(16), new_height.div_ceil(16));
                    }
                    _ => {}
                }
            }
        }
        let others = self.cel_pixel_bytes().saturating_sub(current_cels);
        check_cel_bytes(others.saturating_add(resized_cels))
    }

    pub fn resize_sprite_nearest(&mut self, new_width: u32, new_height: u32) -> Result<(), SpriteError> {
        self.resize_sprite(new_width, new_height, false)
    }

    /// Scales every cel to the new size. With `dominant`, each output pixel of a shrinking image
    /// takes the most common color of the source block it covers (see
    /// `CanvasBuffer::scale_dominant`); otherwise nearest neighbor.
    pub fn resize_sprite(&mut self, new_width: u32, new_height: u32, dominant: bool) -> Result<(), SpriteError> {
        validate_dimensions(new_width, new_height)?;
        self.check_resized_pixel_bytes(new_width, new_height)?;
        let sx = new_width as f32 / (self.width.max(1) as f32);
        let sy = new_height as f32 / (self.height.max(1) as f32);
        let ts_dims: std::collections::HashMap<u32, (u32, u32)> = self
            .tilesets
            .iter()
            .map(|t| (t.id, (t.tile_width.max(1), t.tile_height.max(1))))
            .collect();
        for layer in &mut self.layers {
            let tile_wh = match layer.kind {
                LayerKind::Tilemap { tileset_id } => ts_dims.get(&tileset_id).copied().unwrap_or((16, 16)),
                _ => (16, 16),
            };
            for cel in &mut layer.cels {
                match &mut cel.data {
                    CelData::Image(buf) => {
                        *buf = Arc::new(if dominant {
                            buf.scale_dominant(new_width, new_height)?
                        } else {
                            buf.scale_nearest(new_width, new_height)?
                        });
                    }
                    CelData::Tilemap(grid) => {
                        let new_cols = new_width.div_ceil(tile_wh.0);
                        let new_rows = new_height.div_ceil(tile_wh.1);
                        *grid = Arc::new(grid.resize(new_cols, new_rows, 0, 0));
                    }
                    _ => {}
                }
            }
        }
        for s in &mut self.slices {
            for key in s.keys_mut() {
                key.x = ((key.x as f32) * sx).round() as i32;
                key.y = ((key.y as f32) * sy).round() as i32;
                key.width = scale_slice_size(key.width, sx);
                key.height = scale_slice_size(key.height, sy);
            }
        }
        self.width = new_width;
        self.height = new_height;
        self.selection = None;
        self.symmetry.x_axis = new_width as f32 * 0.5;
        self.symmetry.y_axis = new_height as f32 * 0.5;
        Ok(())
    }

    // --- Hierarchical Compositor ---

    fn composite_single_layer_cel(&self, layer: &Layer, frame: usize, dst: &mut CanvasBuffer) {
        if !layer.visible || layer.opacity == 0 {
            return;
        }
        let Some(cel_meta) = layer.cels.get(frame) else {
            return;
        };
        if cel_meta.opacity == 0 {
            return;
        }
        let src_frame = match cel_meta.data {
            CelData::Linked { source_frame } => source_frame.min(layer.cels.len().saturating_sub(1)),
            _ => frame,
        };
        let combined_opacity = mul_un8(layer.opacity, cel_meta.opacity);
        match &layer.cels[src_frame].data {
            CelData::Empty | CelData::Linked { .. } => {}
            CelData::Image(buf) => {
                for y in 0..buf.height() as i32 {
                    let dy = y + cel_meta.y;
                    if dy < 0 || dy >= dst.height() as i32 {
                        continue;
                    }
                    for x in 0..buf.width() as i32 {
                        let dx = x + cel_meta.x;
                        if dx < 0 || dx >= dst.width() as i32 {
                            continue;
                        }
                        let src_px = buf.get_pixel(x, y);
                        if src_px.a == 0 {
                            continue;
                        }
                        let cur = dst.get_pixel(dx, dy);
                        dst.set_pixel(dx, dy, blend_pixel(cur, src_px, layer.blend_mode, combined_opacity));
                    }
                }
            }
            CelData::Tilemap(grid) => {
                if let LayerKind::Tilemap { tileset_id } = layer.kind {
                    if let Some(ts) = self.tileset(tileset_id) {
                        grid.composite_onto(
                            dst,
                            ts,
                            cel_meta.x,
                            cel_meta.y,
                            layer.blend_mode,
                            combined_opacity,
                        );
                    }
                }
            }
        }
    }

    fn composite_group_children(
        &self,
        parent_id: Option<LayerId>,
        frame: usize,
        include_editor_overlays: bool,
        depth: usize,
        dst: &mut CanvasBuffer,
    ) {
        if depth > self.layers.len() {
            return;
        }
        // Collect direct children of `parent_id` in layer order, sorted stably by cel `z_index`
        let mut items: Vec<(i16, usize, &Layer)> = self
            .layers
            .iter()
            .enumerate()
            .filter(|(_, l)| {
                l.parent_id == parent_id
                    && l.visible
                    && (l.kind == LayerKind::Group || l.opacity > 0)
            })
            .map(|(order, l)| {
                let z = l.cels.get(frame).map(|c| c.z_index).unwrap_or(0);
                (z, order, l)
            })
            .collect();

        items.sort_by_key(|&(z, order, _)| (z, order));

        for (_, _, layer) in items {
            match layer.kind {
                LayerKind::Image | LayerKind::Tilemap { .. } => {
                    self.composite_single_layer_cel(layer, frame, dst);
                }
                LayerKind::Group => {
                    // Aseprite 1.3.18 composites group children straight into the parent's
                    // destination; group opacity and blend mode are neither rendered nor saved.
                    self.composite_group_children(
                        Some(layer.id),
                        frame,
                        include_editor_overlays,
                        depth + 1,
                        dst,
                    );
                }
                LayerKind::Reference => {
                    if include_editor_overlays {
                        if let Some(ref_img) = &layer.reference {
                            if let Ok(scaled) = ref_img.buffer.scale_nearest(self.width, self.height) {
                                for y in 0..self.height as i32 {
                                    for x in 0..self.width as i32 {
                                        let spx = scaled.get_pixel(x, y);
                                        if spx.a > 0 {
                                            let cur = dst.get_pixel(x, y);
                                            dst.set_pixel(
                                                x,
                                                y,
                                                blend_pixel(cur, spx, layer.blend_mode, layer.opacity),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn render_onion_ghost(&self, target_frame: usize, is_prev: bool, step: usize, max_steps: usize, dst: &mut CanvasBuffer) {
        let mut raw = CanvasBuffer::new(self.width, self.height).expect("valid document dimensions");
        self.composite_group_children(None, target_frame, false, 0, &mut raw);

        let falloff = (max_steps.saturating_sub(step - 1) as f32) / (max_steps.max(1) as f32);
        let alpha_scale = ((self.onion_skin.base_opacity as f32) * falloff).round().clamp(8.0, 255.0) as u8;

        for y in 0..self.height as i32 {
            for x in 0..self.width as i32 {
                let mut px = raw.get_pixel(x, y);
                if px.a == 0 {
                    continue;
                }
                if self.onion_skin.tint_mode == TintMode::RedBlue {
                    if is_prev {
                        // Warm crimson tint for previous frames
                        px.r = ((px.r as u16 + 255) / 2) as u8;
                        px.g = (px.g as u16 / 3) as u8;
                        px.b = (px.b as u16 / 3) as u8;
                    } else {
                        // Cool azure tint for upcoming frames
                        px.r = (px.r as u16 / 3) as u8;
                        px.g = ((px.g as u16 + 140) / 2) as u8;
                        px.b = ((px.b as u16 + 255) / 2) as u8;
                    }
                }
                let cur = dst.get_pixel(x, y);
                dst.set_pixel(x, y, blend_pixel(cur, px, BlendMode::Normal, alpha_scale));
            }
        }
    }

    /// Composites `frame`. When `include_editor_overlays` is true, renders enabled Onion Skinning
    /// and visible Reference layers; when false (for PNG/GIF/Atlas export), renders pure artwork.
    pub fn composite_frame(&self, frame: usize, include_editor_overlays: bool) -> CanvasBuffer {
        let mut out = CanvasBuffer::new(self.width, self.height).expect("valid document dimensions");
        let clamped_frame = frame.min(self.frames.len().saturating_sub(1));

        let draw_onions = |canvas: &mut CanvasBuffer| {
            if include_editor_overlays && self.onion_skin.enabled && self.frames.len() > 1 {
                for step in (1..=self.onion_skin.prev_frames).rev() {
                    if clamped_frame >= step {
                        self.render_onion_ghost(
                            clamped_frame - step,
                            true,
                            step,
                            self.onion_skin.prev_frames,
                            canvas,
                        );
                    }
                }
                for step in (1..=self.onion_skin.next_frames).rev() {
                    if clamped_frame + step < self.frames.len() {
                        self.render_onion_ghost(
                            clamped_frame + step,
                            false,
                            step,
                            self.onion_skin.next_frames,
                            canvas,
                        );
                    }
                }
            }
        };

        if !self.onion_skin.in_front {
            draw_onions(&mut out);
        }
        self.composite_group_children(None, clamped_frame, include_editor_overlays, 0, &mut out);
        if self.onion_skin.in_front {
            draw_onions(&mut out);
        }
        out
    }
}
