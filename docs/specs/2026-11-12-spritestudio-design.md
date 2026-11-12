# SpriteStudio — Architecture & Feature Parity Design Specification

## 1. Intent & Goals

**SpriteStudio** is a production-grade, browser-native pixel art and 2D sprite animation IDE built in **Rust** and **WebAssembly**, styled with a modern high-DPI dark studio interface (**Hono JSX DOM (`hono/jsx/dom`) + TailwindCSS v4**), capable of running **100% offline** in the browser via Service Worker + IndexedDB, and hosted on **Cloudflare Workers** powered by **Hono**.

### Primary Goals
1. **Aseprite Feature Parity in Rust + WASM**: Implement all core pixel-art workflows in pure Rust compiled to WebAssembly (`wasm32-unknown-unknown`), including layers/groups/tilemaps, 19 blend modes, linked cels, animation timeline & frame tags, onion skinning, pixel-perfect freehand drawing, shading ink, Bayer dithering gradients, symmetry & 3x3 tiled mode, marquee/lasso/wand selections, RotSprite pixel-art rotation, color adjustments & pixel outline FX, unlimited undo/redo, sprite sheet packing + JSON metadata, animated GIF/PNG/SVG codecs, and native `.ase`/`.aseprite` binary file import & export.
2. **Modern Studio UI**: Replace retro low-resolution widget chrome with a crisp, keyboard-centric modern dark workspace (inspired by Linear, Figma, and Procreate) featuring a Command Palette (`Cmd/Ctrl+K`), contextual tool options, interactive HSV color studio + shading ramps, live Navigator/Animation Preview panel, and a 2D Layer × Frame Cel Matrix timeline.
3. **100% Offline Execution**: Zero server dependency for any editing, rendering, adjustment, or import/export operation. Automatic local project persistence in **IndexedDB** plus a **PWA Service Worker** caching HTML, JS, CSS, icons, and the `.wasm` binary so the application loads and operates cleanly with zero network connectivity.
4. **Hono + Cloudflare Workers Hosting**: Serve static assets via Cloudflare Workers Static Assets alongside a typed Hono Worker (`wrangler.jsonc`, `compatibility_date: "2026-11-12"`, `nodejs_compat`, structured JSON observability logs & traces) providing health/version metadata, preset palette catalog APIs, and immutable WASM/asset headers.

### Non-Goals & Anti-Goals
- **Non-Goal**: Server-side image processing or cloud-required user accounts — all pixel manipulation MUST execute locally in Rust WASM so offline capability is never compromised.
- **Anti-Goal**: Recreating Aseprite's pixelated 1990s widget theme or nested modal-heavy friction where direct manipulation works better.
- **Anti-Goal**: Incomplete stub tools or UI buttons wired to no-ops. Every tool, menu item, shortcut, blend mode, adjustment, and export format in the UI must execute real, tested Rust WASM logic.

---

## 2. System Architecture

```
┌─────────────────────────────────────────────────────────────────────────┐
│                        Browser Client (Offline PWA)                     │
│                                                                         │
│  ┌───────────────────────────┐    ┌──────────────────────────────────┐  │
│  │ Hono JSX DOM + Tailwind v4│    │ High-FPS HTML5 <canvas> Viewport │  │
│  │  • Studio Chrome & Menus  │    │  • Coalesced Pointer Input       │  │
│  │  • Timeline & Cel Matrix  │    │  • Checkerboard, Grids, Guides   │  │
│  │  • Color Wheel & Palettes │    │  • Marching Ants & Gizmos        │  │
│  │  • Export & FX Modals     │    │  • Live Mini-Preview Canvas      │  │
│  └─────────────┬─────────────┘    └─────────────────┬────────────────┘  │
│                │         Typed Engine Bridge        │                   │
│                ▼                                    ▼                   │
│  ┌───────────────────────────────────────────────────────────────────┐  │
│  │              crates/sprite-wasm (wasm-bindgen API)                │  │
│  ├───────────────────────────────────────────────────────────────────┤  │
│  │              crates/sprite-core (Pure Rust Engine)                │  │
│  │  • Document: RGBA / Indexed / Grayscale, Palettes, Slices         │  │
│  │  • Layers: Image, Group, Tilemap + Tileset, Reference (19 Blends) │  │
│  │  • Timeline: Frames, Cels, Linked Cels, Tags, Onion Skinning      │  │
│  │  • Tools: Pencil (Pixel-Perfect), Spray, Eraser, Fill, Gradient   │  │
│  │    (Bayer Dither), Line, Curve, Rect, Ellipse, Contour, Jumble    │  │
│  │  • Inks & Guides: Simple, Alpha Lock, Shading Ink, Symmetry, Tile │  │
│  │  • Selection & Transform: Rect/Ellipse/Lasso/Wand, RotSprite      │  │
│  │  • PixelFX: Bri/Con, HSL, Curves, Invert, Replace, Outline, Conv  │  │
│  │  • Codecs: .ase/.aseprite, .spritestudio, PNG, Atlas+JSON, GIF,SVG│  │
│  └───────────────────────────────────────────────────────────────────┘  │
│                │                                                        │
│                ▼                                                        │
│  ┌───────────────────────────────────────────────────────────────────┐  │
│  │   IndexedDB Workspace Store + PWA Service Worker (Cache-First)    │  │
│  └───────────────────────────────────────────────────────────────────┘  │
└────────────────────────────────────┬────────────────────────────────────┘
                                     │ Initial Load / Optional Asset Sync
                                     ▼
┌─────────────────────────────────────────────────────────────────────────┐
│               Cloudflare Worker (Hono + Static Assets)                  │
│  • src/worker/index.ts (Hono router, WASM MIME/Cache/Security headers)  │
│  • /api/health, /api/presets/palettes                                   │
│  • env.ASSETS (Vite production bundle + compiled sprite_wasm_bg.wasm)   │
└─────────────────────────────────────────────────────────────────────────┘
```

---

## 3. Core Engine Subsystems (`crates/sprite-core`)

### 3.1 Color Modes & Palettes
- **Internal Storage & Color Modes**:
  - `ColorMode::Rgba`: `[u8; 4]` per pixel (`r, g, b, a`), composited in premultiplied/straight alpha accurately.
  - `ColorMode::Indexed`: Palette index mapping + designated `transparent_index: u8`; editing a palette color dynamically updates indexed cels or provides explicit palette remap/quantization.
  - `ColorMode::Grayscale`: Luminance + alpha enforcement.
- **Palettes**:
  - Up to 256+ RGBA entries, named preset palettes (`Endesga 32`, `Pico-8`, `Sweetie 16`, `DB16`, `DB32`, `Game Boy`, `Grayscale 16`), sort by Hue/Luminance/Saturation, ramp interpolation between indices, Median-Cut quantization from sprite pixels, and `.gpl`, `.pal` (JASC-PAL), and `.hex` file parsers/serializers.

### 3.2 Layers, Cels, Blend Modes & Timeline
- **Layer Types**:
  - `LayerKind::Image`: Standard pixel cel layer.
  - `LayerKind::Group`: Hierarchical folder containing child layers (supports group visibility, lock, opacity, and pass-through/composited blending).
  - `LayerKind::Tilemap { tileset_id }`: Cels store a 2D grid of `TileRef` (tile index + flip X/Y/diagonal flags) backed by a `Tileset` of fixed `tile_width × tile_height` pixel tiles; drawing on a tilemap layer updates or stamps tiles seamlessly.
  - `LayerKind::Reference`: Non-exported overlay/underlay reference guide layer.
- **19 Blend Modes**:
  `Normal`, `Multiply`, `Screen`, `Overlay`, `Darken`, `Lighten`, `ColorDodge`, `ColorBurn`, `HardLight`, `SoftLight`, `Difference`, `Exclusion`, `Hue`, `Saturation`, `Color`, `Luminosity`, `Addition`, `Subtract`, `Divide`.
- **Cels & Linked Cels**:
  - `CelData::Image(CanvasBuffer)` vs `CelData::Linked { source_frame: usize }` vs `CelData::Tilemap(TileGrid)`.
  - Editing a linked cel mutates the target `source_frame`'s buffer so all linked frames reflect changes immediately. Deleting `source_frame` automatically promotes the earliest linked dependent cel to own the buffer so no artwork is ever lost.
  - Per-cel `opacity: u8`, `z_index: i16`, and `(x, y)` offset.
- **Animation Tags & Onion Skin**:
  - `FrameTag { id, name, from, to, direction: Forward | Reverse | PingPong | PingPongReverse, color, repeat }`.
  - `OnionSkinConfig { enabled, prev_frames, next_frames, base_opacity, tint_mode: RedBlue | Ghost, loop_tag }`.

### 3.3 Drawing Tools, Inks, Symmetry & Tiled Mode
- **Tools**:
  - `Pencil` (with optional **Pixel-Perfect** L-corner elimination buffer), `Spray`, `Eraser` (transparent or color-replacer mode), `Eyedropper`, `FloodFill` (4/8 contiguous or global non-contiguous, tolerance, sample composite vs active layer, stop at grid), `Gradient` (Linear/Radial + `None`, `Bayer2x2`, `Bayer4x4`, `Bayer8x8`, `Checkerboard` dithering), `Line` (Bresenham + angle/isometric 2:1 snap), `Curve` (quadratic/cubic Bezier), `Rect` / `FilledRect`, `Ellipse` / `FilledEllipse`, `Contour` (freehand filled polygon), `Jumble` / `Blur`, `Move`, `Slice` (9-slice + pivot), `Selection` (`Rect`, `Ellipse`, `Lasso`, `Polygonal`, `MagicWand`).
- **Ink Modes**:
  - `Simple`, `AlphaCompositing`, `CopyColorAlpha`, `LockAlpha`, `Shading` (steps pixel color along active palette shading ramp forward on primary button, backward on secondary button).
- **Symmetry & Tiled Mode**:
  - Symmetry: independent `horizontal_axis` and `vertical_axis` (floating half-integer coordinates to support both even and odd canvas sizes cleanly) + optional diagonal symmetry.
  - Tiled Mode: `None | X | Y | Both` — wraps stroke coordinates modulo `(width, height)` so painting across canvas boundaries creates seamless game tiles in real time.

### 3.4 Selections, RotSprite Transforms & PixelFX
- **Bitmask Selection (`SelectionMask`)**:
  - `width × height` boolean/byte mask supporting `Replace`, `Add`, `Subtract`, `Intersect`, `SelectAll`, `Deselect`, `Invert`, `Expand(px)`, `Contract(px)`, `OutlineBorder(px)`, and boundary edge extraction for marching ants rendering.
- **Floating Transform Layer**:
  - Cut/Copy/Copy-Merged/Paste lifts pixels into a transformable floating buffer with position `(x, y)`, scale `(sx, sy)`, and rotation `angle_deg`.
  - Rotation supports both **Nearest-Neighbor** and **RotSprite** (8x Scale2x-family EPX upscaling with color-similarity heuristics followed by rotated sampling, preserving crisp 1px pixel-art lines).
- **Adjustments & PixelFX**:
  - `BrightnessContrast`, `HsvAdjust`, `ColorCurve`, `Invert`, `ReplaceColor`, `PixelOutline` (4-neighbor cross, 8-neighbor square, directional), `Convolution3x3` (blur, sharpen, emboss, edge), `Despeckle`.
- **Undo/Redo History**:
  - Deterministic state/cel-delta command log (`max_entries`, default 100) storing compact human-readable action labels (`"Pencil Stroke"`, `"Flood Fill"`, `"Outline FX"`, `"Add Frame"`, etc.) with random-access history jumping.

### 3.5 File Formats & Exporters
1. **`.ase` / `.aseprite` Binary Codec**:
   - Reads and writes valid Aseprite v1.3 files: 128-byte file header (`0xA5E0`), frame headers (`0xF1FA`), Old Palette (`0x0004`) + New Palette (`0x2019`), Layer (`0x2004` including groups & blend modes), Cel (`0x2005` compressed image type `2` via zlib `flate2` & linked cel type `1`), Frame Tags (`0x2018`), and Slice (`0x2022`).
2. **Sprite Sheet Exporter & Importer**:
   - Layouts: `HorizontalStrip`, `VerticalStrip`, `Rows { columns }`, `Columns { rows }`, `Packed` (shelf/MaxRects).
   - Trim cels, border/shape padding, edge extrusion, filter by visible layers or specific tag, integer scale `1x..16x`.
   - Generates both the PNG binary and Aseprite-compatible JSON (`Hash` or `Array` format with `frames`, `meta.frameTags`, `meta.layers`, `meta.slices`).
   - Importer slices a sprite sheet PNG (`grid_w × grid_h`, padding, spacing, max frames) into animation frames.
3. **Animated GIF Codec**:
   - Encodes/decodes animated GIFs with global/local color table quantization, transparency index, infinite/N loop extension (`NETSCAPE2.0`), per-frame centisecond delays, and integer scaling (`1x..16x`).
4. **SVG Exporter & Native `.spritestudio` Format**:
   - Horizontal run-length merged `<rect>` SVG output with `shape-rendering="crispEdges"`.
   - Zlib-compressed JSON/binary `.spritestudio` document envelope for lossless project persistence in IndexedDB and local files.

---

## 4. Web UI, Offline PWA & Cloudflare Worker

### 4.1 Modern Studio UI (`src/client/`)
- **Framework**: Hono JSX DOM (`hono/jsx/dom`) + TypeScript + TailwindCSS v4 + custom zero-dependency SVG icons (`src/client/components/icons.tsx`).
- **State & Rendering Split**:
  - `SpriteTabSession` wraps `WasmSpriteEngine`, maintaining a subscriber emitter for UI metadata (layers, frames, tags, active tool, undo history, palette) while exposing direct `Uint8ClampedArray` frame composites to `<canvas>` elements with zero UI state serialization of pixel buffers.
  - **Keyboard Shortcuts**: Full Aseprite muscle-memory bindings (`B` Pencil, `E` Eraser, `G` Bucket, `I`/`Alt` Eyedropper, `M` Marquee, `W` Wand, `Q` Lasso, `L` Line, `U` Rect, `C` Ellipse, `V` Move, `H`/`Space` Hand, `Z` Zoom, `X` Swap Colors, `[`/`]` Brush Size, `1`..`9` Palette Slots, `,`/`.` Prev/Next Frame, `Alt+N` New Frame, `Enter` Play/Pause, `F` Onion Skin, `Shift+O` Outline FX, `Cmd/Ctrl+Z` Undo, `Cmd/Ctrl+Shift+Z` Redo, `Cmd/Ctrl+K` Command Palette, `Tab` Zen Mode, `?` Shortcuts).

### 4.2 Offline Persistence & PWA
- **IndexedDB (`SpriteWorkspaceDB`)**:
  - Stores open document tabs (debounced auto-save after mutations), recent documents list with PNG thumbnails, custom palettes, and user preferences (grid, theme accent, shortcut overrides, checkerboard colors).
- **Service Worker (`public/sw.js`) + Manifest (`public/manifest.webmanifest`)**:
  - Precaches the app shell (`index.html`), hashed Vite JS/CSS bundles, and `sprite_wasm_bg.wasm` on install; serves offline requests from Cache Storage with immediate offline readiness.

### 4.3 Hono + Cloudflare Worker (`src/worker/index.ts` & `wrangler.jsonc`)
- Configured with `"compatibility_date": "2026-11-12"`, `"compatibility_flags": ["nodejs_compat"]`, `"observability"` logs & traces enabled, and `"assets"` bound as `ASSETS`.
- Hono handles `/api/health`, `/api/presets/palettes`, and structured request logging, delegating static asset & SPA navigation requests to `env.ASSETS` with strict security headers and proper `application/wasm` MIME handling.
