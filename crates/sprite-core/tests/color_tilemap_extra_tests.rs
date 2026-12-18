use sprite_core::blend::BlendMode;
use sprite_core::canvas::CanvasBuffer;
use sprite_core::color::Rgba;
use sprite_core::error::SpriteError;
use sprite_core::tilemap::{TileGrid, TileRef, Tileset};

#[test]
fn rgba_hex_parsing_covers_all_lengths_and_errors() {
    assert_eq!(Rgba::from_hex("#ff0000").unwrap(), Rgba::new(255, 0, 0, 255));
    assert_eq!(Rgba::from_hex("00ff0080").unwrap(), Rgba::new(0, 255, 0, 128));
    assert_eq!(Rgba::from_hex("f80").unwrap(), Rgba::new(255, 136, 0, 255));
    assert_eq!(Rgba::from_hex("  #0f0  ").unwrap(), Rgba::new(0, 255, 0, 255));
    for bad in ["12", "1234", "gggggg", "ééé", "#12345", "zzz"] {
        assert!(matches!(Rgba::from_hex(bad), Err(SpriteError::PaletteError { .. })), "{bad}");
    }
    assert_eq!(Rgba::new(1, 2, 3, 4).to_hex(true), "#01020304");
    assert_eq!(Rgba::new(1, 2, 3, 4).to_hex(false), "#010203");
}

#[test]
fn rgba_conversions_metrics_and_harmonies() {
    let white = Rgba::WHITE;
    assert!((white.luminance() - 1.0).abs() < 1e-6);
    assert_eq!(Rgba::new(10, 20, 30, 7).to_grayscale().a, 7);
    assert_eq!(white.distance_sq(Rgba::BLACK), 3 * 255 * 255);
    assert!((white.perceptual_distance_sq(Rgba::BLACK)).abs() > 0.9);
    assert_eq!(Rgba::new(10, 20, 30, 40).max_channel_diff(Rgba::new(15, 5, 30, 0)), 40);

    let red = Rgba::new(255, 0, 0, 255);
    let (h, s, v) = red.to_hsv();
    assert!((h - 0.0).abs() < 1e-4 && (s - 1.0).abs() < 1e-4 && (v - 1.0).abs() < 1e-4);
    assert_eq!(Rgba::from_hsv(h, s, v, 255), red);
    for rgb in [(0.0, 60.0), (30.0, 1.0), (60.0, 1.9), (120.0, 1.0), (180.0, 1.0), (240.0, 1.0), (300.0, 1.0)] {
        let color = Rgba::from_hsv(rgb.0, 0.7, 0.8, 200);
        let (h2, s2, v2) = color.to_hsv();
        assert!((h2 - (rgb.0 % 360.0)).abs() < 1.0, "hue {} -> {h2}", rgb.0);
        assert!((s2 - 0.7).abs() < 0.02);
        assert!((v2 - 0.8).abs() < 0.02);
    }
    let gray = Rgba::new(50, 50, 50, 255);
    let (gh, gs, gl) = gray.to_hsl();
    assert_eq!((gh, gs), (0.0, 0.0));
    assert!((gl - 50.0 / 255.0).abs() < 1e-4);
    let (hh, hs, hl) = red.to_hsl();
    assert!((hh - 0.0).abs() < 1e-4 && (hs - 1.0).abs() < 1e-4 && (hl - 0.5).abs() < 1e-4);
    assert_eq!(Rgba::from_hsl(0.0, 1.0, 0.5, 255), red);
    for hue in [0.0, 40.0, 80.0, 140.0, 200.0, 260.0, 320.0] {
        let c = Rgba::from_hsl(hue, 0.6, 0.4, 10);
        let (h2, _, _) = c.to_hsl();
        assert!((h2 - hue).abs() < 2.0, "hue {hue} -> {h2}");
    }
    assert_eq!(red.complementary(), Rgba::new(0, 255, 255, 255));
    let tri = red.triadic();
    assert_eq!(tri.len(), 2);
    assert_eq!(red.analogous().len(), 2);
    assert_eq!(red.split_complementary().len(), 2);

    let ramp = Rgba::new(200, 80, 60, 255).pixel_art_shading_ramp(5);
    assert_eq!(ramp.len(), 5);
    assert!(ramp[0].luminance() < ramp[4].luminance());
    assert_eq!(ramp[0].a, 255);
    assert_eq!(Rgba::new(1, 2, 3, 4).pixel_art_shading_ramp(0).len(), 2);
    assert_eq!(Rgba::new(1, 2, 3, 4).pixel_art_shading_ramp(99).len(), 16);

    let a = Rgba::new(0, 10, 20, 30);
    let b = Rgba::new(100, 110, 120, 130);
    assert_eq!(a.lerp(b, 0.0), a);
    assert_eq!(a.lerp(b, 1.0), b);
    assert_eq!(a.lerp(b, 0.5), Rgba::new(50, 60, 70, 80));
    assert_eq!(a.lerp(b, 2.0), b);
    assert_eq!(a.lerp(b, -1.0), a);

    // OKLab roundtrip and distance.
    for color in [Rgba::new(255, 0, 0, 255), Rgba::new(30, 200, 90, 128), Rgba::new(0, 0, 0, 255)] {
        let lab = color.to_oklab();
        let back = Rgba::from_oklab(lab, color.a);
        assert!((back.r as i32 - color.r as i32).abs() <= 1);
        assert!((back.g as i32 - color.g as i32).abs() <= 1);
        assert!((back.b as i32 - color.b as i32).abs() <= 1);
        assert_eq!(back.a, color.a);
    }
    // Clamping path in from_oklab.
    let clamped = Rgba::from_oklab([2.0, 2.0, 2.0], 9);
    assert_eq!(clamped.a, 9);
}

#[test]
fn tile_ref_packing_roundtrip() {
    let tile = TileRef { index: 7, flip_x: true, flip_y: false, flip_diag: true };
    let packed = tile.to_packed_u32();
    assert_eq!(TileRef::from_packed_u32(packed), tile);
    assert_eq!(TileRef::from_packed_u32(0), TileRef::EMPTY);
    assert_eq!(TileRef::new(3).index, 3);
    assert_eq!(TileRef::from_packed_u32(0xFFFF_FFFF).index, 0x1fff_ffff);
}

#[test]
fn tileset_add_update_and_errors() {
    let mut tileset = Tileset::new(1, "ground", 4, 4).unwrap();
    assert_eq!(tileset.tiles.len(), 1);
    assert_eq!(tileset.flags, sprite_core::tilemap::TILESET_FLAG_EMPTY_TILE_ZERO);
    assert_eq!(tileset.base_index, 1);
    let mut tile = CanvasBuffer::new(4, 4).unwrap();
    tile.fill(Rgba::new(10, 20, 30, 255));
    let index = tileset.add_tile(tile.clone()).unwrap();
    assert_eq!(index, 1);
    assert!(matches!(tileset.add_tile(CanvasBuffer::new(2, 2).unwrap()), Err(SpriteError::InvalidDimensions { .. })));
    tileset.update_tile(1, tile.clone()).unwrap();
    assert!(matches!(tileset.update_tile(0, tile.clone()), Err(SpriteError::InvalidArgument { .. })));
    assert!(matches!(tileset.update_tile(9, tile.clone()), Err(SpriteError::InvalidArgument { .. })));
    assert!(matches!(tileset.update_tile(1, CanvasBuffer::new(2, 2).unwrap()), Err(SpriteError::InvalidDimensions { .. })));
}

#[test]
fn tile_grid_resize_rotate_and_compositing() {
    let mut grid = TileGrid::new(2, 2);
    assert_eq!(grid.cells.len(), 4);
    assert_eq!(TileGrid::new(0, 0).cols, 1);
    let a = TileRef::new(1);
    let b = TileRef { index: 2, flip_x: true, flip_y: true, flip_diag: true };
    grid.set(0, 0, a);
    grid.set(1, 1, b);
    assert_eq!(grid.get(0, 0), a);
    assert_eq!(grid.get(9, 9), TileRef::EMPTY);
    grid.set(9, 9, a); // ignored

    let resized = grid.resize(3, 3, 1, 1);
    assert_eq!(resized.cols, 3);
    assert_eq!(resized.get(1, 1), a);
    assert_eq!(resized.get(2, 2), b);
    let shifted = grid.resize(2, 2, -1, -1);
    assert_eq!(shifted.get(0, 0), b);
    let cropped = grid.resize(1, 1, 0, 0);
    assert_eq!(cropped.get(0, 0), a);

    let cw = grid.rotate_90(true);
    assert_eq!(cw.cols, 2);
    assert_eq!(cw.get(1, 0), a);
    assert_eq!(cw.get(0, 1), b);
    let ccw = grid.rotate_90(false);
    assert_eq!(ccw.get(0, 1), a);
    assert_eq!(ccw.get(1, 0), b);

    let mut tileset = Tileset::new(1, "t", 2, 2).unwrap();
    let mut solid = CanvasBuffer::new(2, 2).unwrap();
    solid.fill(Rgba::new(255, 0, 0, 255));
    let first = tileset.add_tile(solid.clone()).unwrap();
    let mut other = CanvasBuffer::new(2, 2).unwrap();
    other.set_pixel(0, 0, Rgba::new(0, 255, 0, 255));
    let second = tileset.add_tile(other).unwrap();
    let mut map = TileGrid::new(2, 1);
    map.set(0, 0, TileRef::new(first));
    map.set(1, 0, TileRef { index: second, flip_x: true, flip_y: true, flip_diag: true });
    let mut dst = CanvasBuffer::new(4, 2).unwrap();
    map.composite_onto(&mut dst, &tileset, 0, 0, BlendMode::Normal, 255);
    assert_eq!(dst.get_pixel(0, 0), Rgba::new(255, 0, 0, 255));
    // Missing tile index and transparent pixels are skipped.
    let mut map2 = TileGrid::new(2, 1);
    map2.set(0, 0, TileRef::new(999));
    map2.set(1, 0, TileRef::EMPTY);
    map2.composite_onto(&mut dst, &tileset, 0, 0, BlendMode::Normal, 255);
    // Out of bounds destination writes are skipped.
    let mut small = CanvasBuffer::new(1, 1).unwrap();
    map.composite_onto(&mut small, &tileset, -10, -10, BlendMode::Normal, 255);
    assert_eq!(small.get_pixel(0, 0), Rgba::TRANSPARENT);
}
