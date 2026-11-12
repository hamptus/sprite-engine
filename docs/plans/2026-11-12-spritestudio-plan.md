# SpriteStudio Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans or superpowers:subagent-driven-development to implement this plan task-by-task with strict TDD. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build SpriteStudio, a feature-complete Rust + WebAssembly pixel art and 2D sprite animation editor running 100% offline in the browser with a modern Hono JSX DOM (`hono/jsx/dom`) + TailwindCSS UI and hosted via Hono on Cloudflare Workers.

**Architecture:** Pure-Rust engine (`crates/sprite-core`) implementing canvas buffers, color modes, palettes, layer groups/tilemaps, 19 blend modes, cels/linked cels, animation tags, drawing tools, shading ink, symmetry, tiled mode, selections, RotSprite transforms, PixelFX, undo/redo history, and `.aseprite`/PNG/Atlas/GIF/SVG codecs; compiled to WebAssembly (`crates/sprite-wasm`); rendered through an imperative 60fps HTML5 `<canvas>` viewport paired with a Hono JSX DOM (`hono/jsx/dom`) + TailwindCSS v4 studio UI, IndexedDB offline workspace + Service Worker PWA, and served via a Hono Cloudflare Worker (`wrangler.jsonc`).

**Tech Stack:** Rust 2024/2021 (`serde`, `flate2`, `png`, `gif`, `thiserror`, `wasm-bindgen`), TypeScript, Vite, Hono (`hono` + `hono/jsx/dom`), TailwindCSS v4, Cloudflare Workers (`wrangler.jsonc`), Vitest, Playwright.

**Spec:** `docs/specs/2026-11-12-spritestudio-design.md`

## Global Constraints

- Zero server-side pixel processing: 100% of editing, compositing, FX, and file import/export run locally in Rust WASM so offline operation is unconditional.
- No stubs, TODOs, or unimplemented UI buttons: every exposed tool, menu item, blend mode, adjustment, and codec is backed by real, tested Rust/TypeScript logic.
- Strict input validation at WASM and Worker boundaries (canvas dimensions `1..=4096`, non-zero frame durations `1..=65535`, valid layer/frame indices, structured `SpriteError` results instead of panics on malformed binary files).
- Cloudflare Worker configuration uses `wrangler.jsonc` with `compatibility_date: "2026-11-12"`, `compatibility_flags: ["nodejs_compat"]`, `observability.enabled: true`, `observability.traces.enabled: true`, and generated `worker-configuration.d.ts` via `wrangler types`.

## Review Focus

1. **Out-of-bounds / negative brush strokes & wrap-around in Tiled Mode**: Painting partially off-canvas at `(-3, -3)` or `(width + 2, height + 2)` must clip cleanly in normal mode without `usize` underflow, and wrap modulo `(width, height)` via Euclidean remainder (`rem_euclid`) in Tiled Mode.
2. **Deleting or unlinking the source frame of Linked Cels**: Deleting frame `0` when frames `1` and `2` link to frame `0` must promote frame `1` to own the pixel buffer and re-point frame `2` to frame `1` (shifted to `0`), never leaving dangling links or losing artwork.
3. **Malformed or truncated `.aseprite` / PNG / GIF uploads**: Passing truncated or invalid magic bytes into WASM decoders must return a descriptive `Err(JsValue)` rather than panicking/trapping the WASM instance.
4. **Zero-dimension or out-of-range sprite creation / resize**: Dimensions `0` or `> 4096` must be rejected with a structured validation error at both the Rust engine and UI boundary.
5. **True offline browser reload**: Reloading the page with network completely disabled (`Offline` mode) after initial load must serve `index.html`, JS/CSS bundles, and `sprite_wasm_bg.wasm` from Service Worker Cache Storage and restore unsaved open sprites from IndexedDB.

---

## File Map

- `Cargo.toml` — Rust workspace root
- `crates/sprite-core/`
  - `Cargo.toml`
  - `src/lib.rs` — Public engine facade & re-exports
  - `src/error.rs` — `SpriteError` & validation helpers (`1..=4096`)
  - `src/color.rs` — `Rgba`, HSV/HSL conversions, harmonies, color distance, grayscale/indexed helpers
  - `src/palette.rs` — `Palette`, built-in pixel art presets, sort, ramp, median-cut quantizer, `.gpl`/`.pal`/`.hex` codecs
  - `src/canvas.rs` — `CanvasBuffer` (RGBA pixel buffer, clipping, Euclidean wrap, blit, flip, rotate90, resize)
  - `src/blend.rs` — All 19 Aseprite blend modes & alpha compositing
  - `src/tilemap.rs` — `Tileset`, `TileGrid`, `TileRef` (flip flags, auto-tile sync)
  - `src/selection.rs` — `SelectionMask` (Rect, Ellipse, Lasso, Polygon, Magic Wand, boolean ops, Expand/Contract/Border, marching ants edges)
  - `src/document.rs` — `Document`, `ColorMode`, `Layer` (Image, Group, Tilemap, Reference), `Cel`, `CelData` (Image, Linked, Tilemap), `Frame`, `FrameTag`, `Slice`, `SymmetryConfig`, `TiledMode`, `OnionSkinConfig`, full compositor
  - `src/tools.rs` — `ToolKind`, `Brush`, `InkMode` (Simple, LockAlpha, Shading, Erase, Replace), Pixel-Perfect filter, Bresenham/Snap Line, Bezier Curve, Rect/Ellipse/Contour, Spray, Jumble/Blur, FloodFill, Bayer Dither Gradient, Symmetry & Tiled stroke fanout
  - `src/transform.rs` — Floating selection clipboard, Nearest-Neighbor & **RotSprite** rotation/scaling
  - `src/fx.rs` — Brightness/Contrast, HSV/HSL, Curves, Invert, Replace Color, **Pixel Outline (`Shift+O`)**, Convolution 3x3, Despeckle
  - `src/history.rs` — Undo/Redo snapshot & cel-delta history manager with named entries & jump-to-index
  - `src/codecs/mod.rs`
  - `src/codecs/project.rs` — Compressed `.spritestudio` native binary/JSON format
  - `src/codecs/aseprite.rs` — Binary `.ase` / `.aseprite` v1.3 reader & writer
  - `src/codecs/png_atlas.rs` — PNG encode/decode, Sprite Sheet packer/importer, Aseprite JSON metadata (Hash & Array)
  - `src/codecs/gif_codec.rs` — Animated GIF encoder & decoder with integer scaling & per-frame delays
  - `src/codecs/svg_codec.rs` — Run-length optimized `<rect>` SVG exporter
- `crates/sprite-wasm/`
  - `Cargo.toml`
  - `src/lib.rs` — `WasmSpriteEngine` `#[wasm_bindgen]` API
- `package.json`, `tsconfig.json`, `vite.config.ts`, `vitest.config.ts`, `playwright.config.ts`, `wrangler.jsonc`
- `src/worker/`
  - `index.ts` — Hono Worker router (`/api/health`, `/api/presets/palettes`, Static Assets fallback + WASM/PWA headers + structured JSON logging)
  - `worker.test.ts` — Vitest Worker unit tests
- `public/`
  - `manifest.webmanifest`, `sw.js`, `icon.svg`
- `src/client/`
  - `main.tsx`, `App.tsx`, `styles.css`
  - `wasm/engineClient.ts` — Typed wrapper around `WasmSpriteEngine` + reactive state store
  - `storage/workspaceDb.ts` — IndexedDB multi-tab auto-save, recent projects, preferences
  - `shortcuts/keybindings.ts` — Aseprite-compatible shortcut map + Command Palette actions
  - `components/`
    - `TopMenuBar.tsx` — File/Edit/Sprite/Layer/Frame/Select/View menus, document tabs, Offline badge, Zen toggle
    - `ToolRail.tsx` & `ToolOptionsBar.tsx` — Left tool dock & contextual top options (size, shape, pixel-perfect, ink, tolerance, dither, symmetry, tiled mode)
    - `CanvasViewport.tsx` — High-FPS HTML5 `<canvas>` editor (zoom/pan, coalesced pointer strokes, pixel/tile grids, draggable symmetry axes, 3x3 tiled ghosting, marching ants, transform & slice gizmos)
    - `ColorPalettePanel.tsx` — HSV wheel/SV box, RGBA/Hex sliders, Primary/Secondary swap, Shading Ramp selector, Harmonies, Palette swatches & presets
    - `MiniPreviewPanel.tsx` — Live 1:1 / zoomed animation playback + navigator viewport box + Slices/Tileset/History inspector tabs
    - `TimelineDock.tsx` — Layer hierarchy tree, 2D Cel & Linked Cel matrix, Frame Tags banners, frame duration editor, Onion Skin popover, playback transport
    - `modals/` — `NewSpriteModal.tsx`, `ResizeSpriteModal.tsx`, `AdjustmentsModal.tsx`, `ExportModal.tsx`, `ImportSpritesheetModal.tsx`, `CommandPaletteModal.tsx`, `ShortcutsModal.tsx`
- `e2e/spritestudio.spec.ts` — Playwright E2E suite (drawing, timeline, exports, `.aseprite` roundtrip, offline reload)

---

### Task 1: Workspace Scaffolding (`Cargo.toml`, `package.json`, `wrangler.jsonc`)

- [ ] **Step 1:** Initialize Cargo workspace (`crates/sprite-core`, `crates/sprite-wasm`) and Node/TypeScript toolchain (`hono`, `tailwindcss`, `@tailwindcss/vite`, `vite`, `wrangler`, `vitest`, `@playwright/test`).
- [ ] **Step 2:** Verify `cargo test --workspace` and `npm run typecheck` execute cleanly.
- [ ] **Step 3:** Commit initial scaffold.

### Task 2: Colors, Palettes, Canvas Buffer, Blend Modes & Document Compositor (`sprite-core`)

- [ ] **Step 1:** Write failing Rust unit tests in `crates/sprite-core` for `Rgba`/HSV conversions, preset palettes, `.gpl`/`.pal`/`.hex` roundtrips, median-cut quantization, `CanvasBuffer` Euclidean wrapping, all 19 blend modes, hierarchical Group layers, Tilemap layers, Linked Cels (including source frame deletion promotion!), Frame Tags (Forward/Reverse/PingPong frame stepping), Slices, and Onion Skin compositing.
- [ ] **Step 2:** Run `cargo test -p sprite-core` to verify RED failures.
- [ ] **Step 3:** Implement `error.rs`, `color.rs`, `palette.rs`, `canvas.rs`, `blend.rs`, `tilemap.rs`, and `document.rs`.
- [ ] **Step 4:** Run `cargo test -p sprite-core` to verify all tests pass (GREEN).
- [ ] **Step 5:** Commit Task 2.

### Task 3: Drawing Tools, Pixel-Perfect, Shading Ink, Symmetry & Tiled Mode (`sprite-core`)

- [ ] **Step 1:** Write failing Rust unit tests for Pixel-Perfect L-corner filtering, Bresenham & 2:1 isometric angle-snapped lines, Bezier curves, Rect/Ellipse/Contour shapes, Contiguous/Non-contiguous Flood Fill with tolerance & grid stop, Bayer 2x2/4x4/8x8 dithering gradients, Shading Ink ramp stepping, Custom Stamp Brushes, 4-way/diagonal Symmetry, and Tiled Mode wrapping strokes.
- [ ] **Step 2:** Run `cargo test -p sprite-core` to verify RED failures.
- [ ] **Step 3:** Implement `tools.rs` and wire tool stroke lifecycle (`begin_stroke`, `continue_stroke`, `end_stroke`) into `Document`.
- [ ] **Step 4:** Run `cargo test -p sprite-core` to verify GREEN.
- [ ] **Step 5:** Commit Task 3.

### Task 4: Selections, Floating Clipboard, RotSprite Transforms, PixelFX & Undo History (`sprite-core`)

- [ ] **Step 1:** Write failing Rust unit tests for `SelectionMask` (Rect, Ellipse, Lasso, Magic Wand, Replace/Add/Subtract/Intersect, Invert, Expand/Contract/Border), Cut/Copy/Copy-Merged/Paste floating layer, **RotSprite** rotation vs Nearest-Neighbor, Brightness/Contrast, HSL, Curves, Invert, Replace Color, **Pixel Outline (`Shift+O`)**, Convolution, Despeckle, and Undo/Redo history stack (including random-access history jump).
- [ ] **Step 2:** Run `cargo test -p sprite-core` to verify RED failures.
- [ ] **Step 3:** Implement `selection.rs`, `transform.rs`, `fx.rs`, and `history.rs`.
- [ ] **Step 4:** Run `cargo test -p sprite-core` to verify GREEN.
- [ ] **Step 5:** Commit Task 4.

### Task 5: File Codecs — `.aseprite`, `.spritestudio`, PNG, Sprite Sheet Atlas + JSON, Animated GIF & SVG (`sprite-core`)

- [ ] **Step 1:** Write failing Rust unit tests for `.spritestudio` project roundtrip, `.ase`/`.aseprite` binary write + read roundtrip (verifying magic `0xA5E0`, multi-frame durations, layer groups, blend modes, linked cels, palette, frame tags, slices, and graceful error on corrupt/truncated bytes!), PNG encode/decode, Sprite Sheet atlas packing + trim + extrude + Aseprite JSON Hash/Array metadata, Sprite Sheet grid slicing import, Animated GIF encode/decode roundtrip, and RLE SVG export.
- [ ] **Step 2:** Run `cargo test -p sprite-core` to verify RED failures.
- [ ] **Step 3:** Implement `codecs/{mod,project,aseprite,png_atlas,gif_codec,svg_codec}.rs`.
- [ ] **Step 4:** Run `cargo test -p sprite-core` to verify GREEN.
- [ ] **Step 5:** Commit Task 5.

### Task 6: WebAssembly Bridge (`crates/sprite-wasm`)

- [ ] **Step 1:** Implement `WasmSpriteEngine` in `crates/sprite-wasm/src/lib.rs` with validated boundary inputs, zero-panic error conversion to `JsValue`, JSON state snapshots, direct `Vec<u8>` RGBA composite & preview buffers, and binary codec methods.
- [ ] **Step 2:** Build with `wasm-pack build crates/sprite-wasm --target web --out-dir ../../src/client/wasm/pkg` and verify WASM compilation + `cargo test --workspace`.
- [ ] **Step 3:** Commit Task 6.

### Task 7: Hono + Cloudflare Worker & Offline Storage/PWA

- [ ] **Step 1:** Write failing Vitest tests for Hono Worker endpoints (`/api/health`, `/api/presets/palettes`, security/WASM headers, SPA asset delegation) and client IndexedDB + shortcut/state modules.
- [ ] **Step 2:** Run `npm test` to verify RED failures.
- [ ] **Step 3:** Implement `src/worker/index.ts`, `wrangler.jsonc`, run `npx wrangler types`, implement `public/sw.js`, `public/manifest.webmanifest`, `src/client/storage/workspaceDb.ts`, `src/client/shortcuts/keybindings.ts`, and `src/client/wasm/engineClient.ts`.
- [ ] **Step 4:** Run `npm test` and `npm run typecheck` to verify GREEN.
- [ ] **Step 5:** Commit Task 7.

### Task 8: Modern Studio UI (`src/client/components/*`)

- [ ] **Step 1:** Write Vitest component/controller tests verifying Studio state synchronization, tool switching, shortcut dispatch, and modal workflows.
- [ ] **Step 2:** Implement the complete high-DPI dark studio interface (`TopMenuBar`, `ToolRail`, `ToolOptionsBar`, `CanvasViewport`, `ColorPalettePanel`, `MiniPreviewPanel`, `TimelineDock`, and all 7 interactive modals: `NewSpriteModal`, `ResizeSpriteModal`, `AdjustmentsModal`, `ExportModal`, `ImportSpritesheetModal`, `CommandPaletteModal`, `ShortcutsModal`).
- [ ] **Step 3:** Build full bundle (`npm run build:wasm && npm run build`) and verify zero TypeScript or Vite build warnings/errors.
- [ ] **Step 4:** Commit Task 8.

### Task 9: End-to-End Browser Verification (including True Offline Mode) & Final Review

- [ ] **Step 1:** Write Playwright E2E suite (`e2e/spritestudio.spec.ts`) testing against live `wrangler dev`: canvas drawing, pixel-perfect/symmetry/flood-fill, multi-layer & multi-frame animation + linked cels + tags, `.aseprite` & GIF & Sprite Sheet export/import roundtrips, IndexedDB auto-save, and `context.setOffline(true)` full page reload & offline editing.
- [ ] **Step 2:** Run `npx playwright test`, capture screenshots, inspect visual polish, run `npx wrangler deploy --dry-run`, `cargo test --workspace`, `cargo clippy --workspace -- -D warnings`, and `npm test`.
- [ ] **Step 3:** Dispatch fresh whole-branch code reviewer subagent, resolve any Critical/Important findings via TDD, and verify clean git status.
