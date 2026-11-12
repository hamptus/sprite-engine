# SpriteStudio

Offline-first pixel art and sprite animation IDE built in **Rust + WebAssembly**, served via **Hono + Cloudflare Workers**, and styled with **TailwindCSS v4**.

SpriteStudio ports Aseprite's pixel-art editing, animation, and export capabilities to the browser with a modern studio UI. All canvas compositing, drawing tools, symmetry, seamless tiled wrapping, RotSprite rotation, PixelFX adjustments, and binary file codecs execute 100% client-side in Rust WASM (`wasm32-unknown-unknown`) with offline Service Worker caching and IndexedDB workspace persistence.

## Architecture

- **`crates/sprite-core`** — Pure Rust pixel engine:
  - Color modes (`RGBA`, `Indexed`, `Grayscale`), preset palettes (`ENDESGA 32`, `PICO-8`, `Sweetie 16`, `DawnBringer 16/32`, `Game Boy`, `Grayscale 16`), `.gpl`/`.pal`/`.hex` codecs, ramps, sorting, and Median-Cut quantization.
  - Hierarchical layers (`Image`, `Group`, `Tilemap` + `Tileset`, `Reference`), all 19 Aseprite blend modes, Cels, Linked Cels, Z-index ordering, Frame Tags (`Forward`, `Reverse`, `PingPong`), 9-Slices, and Onion Skinning.
  - Drawing tools: Pencil (Aseprite pixel-perfect L-corner filter), Shading Ink, Eraser, Color Replacer, Spray, Jumble/Blur, Eyedropper, Line (angle + 2:1 isometric snap), Bezier Curve, Rect/Filled Rect, Ellipse/Filled Ellipse, Contour Polygon, Contiguous/Non-Contiguous Flood Fill, Linear/Radial Gradient with Bayer `2x2`/`4x4`/`8x8` dithering, Custom Stamp Brushes, 4-Way/Diagonal Symmetry, and 3×3 Seamless Tiled Mode.
  - Marquee/Ellipse/Lasso/Magic Wand selections with boolean modifiers, Floating Clipboard transforms with **RotSprite** pixel-art rotation, Undo/Redo history stack, and live PixelFX (`Shift+O` Outline, Brightness/Contrast, HSV, Gamma Curve, Replace Color, Invert, 3×3 Convolution, Despeckle).
  - Binary codecs: genuine `.ase`/`.aseprite` v1.3 reader/writer, compressed `.spritestudio` project format, PNG, Sprite Sheet Atlas + Aseprite Hash/Array JSON, Sprite Sheet Grid importer, Animated GIF encoder/decoder, and RLE Crisp SVG exporter.
- **`crates/sprite-wasm`** — `wasm-bindgen` interactive session bridge (`WasmSpriteEngine`).
- **`src/worker/index.ts`** — Hono application on Cloudflare Workers Static Assets (`ASSETS` binding) with security headers, `application/wasm` MIME enforcement, and structured observability logging.
- **`src/client/`** — Pure Hono JSX DOM (`hono/jsx/dom`) + TailwindCSS v4 Studio UI (zero React), IndexedDB auto-save (`WorkspaceDatabase`), and offline-first PWA Service Worker (`public/sw.js`).

## Quick Start

```bash
# Install dependencies
npm install

# Compile Rust -> WebAssembly and build production client bundle
npm run build

# Run local Cloudflare Worker + SpriteStudio on http://127.0.0.1:8788
npm run dev
```

## Verification & Testing

```bash
# Rust engine + codec + WASM session tests & Clippy
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# TypeScript typecheck & Vitest unit/integration suite
npm run typecheck
npm test

# End-to-end Playwright suite (including offline Service Worker + IndexedDB reload)
npm run test:e2e

# Cloudflare Workers deployment dry-run / deploy
npx wrangler deploy --dry-run
npm run deploy
```
