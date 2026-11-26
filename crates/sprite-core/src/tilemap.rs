use crate::{
    blend::{blend_pixel, BlendMode},
    canvas::CanvasBuffer,
    error::{validate_dimensions, SpriteError},
    userdata::UserData,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const ASE_TILE_INDEX_MASK: u32 = 0x1fff_ffff;
pub const ASE_TILE_FLIP_X: u32 = 0x2000_0000;
pub const ASE_TILE_FLIP_Y: u32 = 0x4000_0000;
pub const ASE_TILE_FLIP_DIAG: u32 = 0x8000_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TileRef {
    /// Tile 0 is always the empty/transparent tile (Aseprite convention).
    pub index: u32,
    pub flip_x: bool,
    pub flip_y: bool,
    pub flip_diag: bool,
}

impl TileRef {
    pub const EMPTY: Self = Self {
        index: 0,
        flip_x: false,
        flip_y: false,
        flip_diag: false,
    };

    #[inline]
    pub const fn new(index: u32) -> Self {
        Self {
            index,
            flip_x: false,
            flip_y: false,
            flip_diag: false,
        }
    }

    pub const fn to_packed_u32(self) -> u32 {
        let mut v = self.index & ASE_TILE_INDEX_MASK;
        if self.flip_x {
            v |= ASE_TILE_FLIP_X;
        }
        if self.flip_y {
            v |= ASE_TILE_FLIP_Y;
        }
        if self.flip_diag {
            v |= ASE_TILE_FLIP_DIAG;
        }
        v
    }

    pub const fn from_packed_u32(v: u32) -> Self {
        Self {
            index: v & ASE_TILE_INDEX_MASK,
            flip_x: (v & ASE_TILE_FLIP_X) != 0,
            flip_y: (v & ASE_TILE_FLIP_Y) != 0,
            flip_diag: (v & ASE_TILE_FLIP_DIAG) != 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tileset {
    pub id: u32,
    pub name: String,
    pub tile_width: u32,
    pub tile_height: u32,
    /// `tiles[0]` is always the empty transparent tile. Tiles are shared copy-on-write, so cloning
    /// a tileset copies no pixels; mutate a tile through `Arc::make_mut`.
    pub tiles: Vec<Arc<CanvasBuffer>>,
    /// Aseprite tileset flags. Bit 4 (tile 0 is the empty tile) is set for new tilesets. Bits 1 and 2
    /// are recomputed when saving.
    #[serde(default = "default_tileset_flags")]
    pub flags: u32,
    /// Number shown in the UI for tile 1 (Aseprite "base index"). Display only.
    #[serde(default = "default_base_index")]
    pub base_index: i16,
    /// Link to a tileset stored in an external file, if any.
    #[serde(default)]
    pub external: Option<ExternalTilesetRef>,
    #[serde(default)]
    pub user_data: UserData,
    /// User data per tile, by tile index. Shorter than `tiles` when trailing tiles have none.
    #[serde(default)]
    pub tile_user_data: Vec<UserData>,
}

/// Aseprite flag 4: tilemaps using this tileset treat tile id 0 as the empty tile.
pub const TILESET_FLAG_EMPTY_TILE_ZERO: u32 = 4;

fn default_tileset_flags() -> u32 {
    TILESET_FLAG_EMPTY_TILE_ZERO
}

fn default_base_index() -> i16 {
    1
}

/// Reference from a tileset to an entry of the external files list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalTilesetRef {
    /// Id of the entry in `Document::external_files`.
    pub file_id: u32,
    /// Tileset id inside the external file.
    pub tileset_id: u32,
}

impl Tileset {
    pub fn new(id: u32, name: impl Into<String>, tile_width: u32, tile_height: u32) -> Result<Self, SpriteError> {
        validate_dimensions(tile_width, tile_height)?;
        let empty = Arc::new(CanvasBuffer::new(tile_width, tile_height)?);
        Ok(Self {
            id,
            name: name.into(),
            tile_width,
            tile_height,
            tiles: vec![empty],
            flags: TILESET_FLAG_EMPTY_TILE_ZERO,
            base_index: 1,
            external: None,
            user_data: UserData::default(),
            tile_user_data: Vec::new(),
        })
    }

    pub fn add_tile(&mut self, tile: CanvasBuffer) -> Result<u32, SpriteError> {
        if tile.width() != self.tile_width || tile.height() != self.tile_height {
            return Err(SpriteError::InvalidDimensions {
                width: tile.width(),
                height: tile.height(),
            });
        }
        self.tiles.push(Arc::new(tile));
        Ok((self.tiles.len() - 1) as u32)
    }

    pub fn update_tile(&mut self, index: u32, tile: CanvasBuffer) -> Result<(), SpriteError> {
        if index == 0 || (index as usize) >= self.tiles.len() {
            return Err(SpriteError::InvalidArgument {
                message: format!("Tile index {index} cannot be overwritten"),
            });
        }
        if tile.width() != self.tile_width || tile.height() != self.tile_height {
            return Err(SpriteError::InvalidDimensions {
                width: tile.width(),
                height: tile.height(),
            });
        }
        self.tiles[index as usize] = Arc::new(tile);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileGrid {
    pub cols: u32,
    pub rows: u32,
    pub cells: Vec<TileRef>,
}

impl TileGrid {
    pub fn new(cols: u32, rows: u32) -> Self {
        let c = cols.clamp(1, 4096);
        let r = rows.clamp(1, 4096);
        let len = (c as usize) * (r as usize);
        Self {
            cols: c,
            rows: r,
            cells: vec![TileRef::EMPTY; len],
        }
    }

    pub fn resize(&self, new_cols: u32, new_rows: u32, offset_col: i32, offset_row: i32) -> Self {
        let mut dst = Self::new(new_cols, new_rows);
        for r in 0..self.rows as i32 {
            let dr = r + offset_row;
            if dr < 0 || dr >= dst.rows as i32 {
                continue;
            }
            for c in 0..self.cols as i32 {
                let dc = c + offset_col;
                if dc < 0 || dc >= dst.cols as i32 {
                    continue;
                }
                dst.set(dc as u32, dr as u32, self.get(c as u32, r as u32));
            }
        }
        dst
    }

    pub fn rotate_90(&self, clockwise: bool) -> Self {
        let mut dst = Self::new(self.rows, self.cols);
        for r in 0..self.rows {
            for c in 0..self.cols {
                let cell = self.get(c, r);
                if clockwise {
                    dst.set(self.rows - 1 - r, c, cell);
                } else {
                    dst.set(r, self.cols - 1 - c, cell);
                }
            }
        }
        dst
    }

    #[inline]
    pub fn get(&self, col: u32, row: u32) -> TileRef {
        if col >= self.cols || row >= self.rows {
            return TileRef::EMPTY;
        }
        self.cells[(row as usize) * (self.cols as usize) + (col as usize)]
    }

    #[inline]
    pub fn set(&mut self, col: u32, row: u32, tile: TileRef) {
        if col < self.cols && row < self.rows {
            self.cells[(row as usize) * (self.cols as usize) + (col as usize)] = tile;
        }
    }

    pub fn composite_onto(
        &self,
        dst: &mut CanvasBuffer,
        tileset: &Tileset,
        offset_x: i32,
        offset_y: i32,
        blend_mode: BlendMode,
        opacity: u8,
    ) {
        let tw = tileset.tile_width as i32;
        let th = tileset.tile_height as i32;
        for row in 0..self.rows {
            for col in 0..self.cols {
                let tref = self.get(col, row);
                if tref.index == 0 {
                    continue;
                }
                let Some(tile_buf) = tileset.tiles.get(tref.index as usize) else {
                    continue;
                };
                let base_x = offset_x + (col as i32) * tw;
                let base_y = offset_y + (row as i32) * th;
                for ly in 0..th {
                    for lx in 0..tw {
                        let (mut sx, mut sy) = (lx, ly);
                        if tref.flip_diag {
                            std::mem::swap(&mut sx, &mut sy);
                        }
                        if tref.flip_x {
                            sx = tw - 1 - sx;
                        }
                        if tref.flip_y {
                            sy = th - 1 - sy;
                        }
                        let src_px = tile_buf.get_pixel(sx.clamp(0, tw - 1), sy.clamp(0, th - 1));
                        if src_px.a == 0 {
                            continue;
                        }
                        let dx = base_x + lx;
                        let dy = base_y + ly;
                        if dst.in_bounds(dx, dy) {
                            let cur = dst.get_pixel(dx, dy);
                            dst.set_pixel(dx, dy, blend_pixel(cur, src_px, blend_mode, opacity));
                        }
                    }
                }
            }
        }
    }
}
