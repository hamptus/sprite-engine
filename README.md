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

## Sprite Engine API

The Worker also serves a headless sprite engine for agents: an MCP server at `/mcp` and a JSON HTTP API under `/v1`, both over one shared service layer (`src/worker/service.ts`). Each sprite lives in its own `SpriteSession` Durable Object; uploads and exports live in R2 (binding `FILES`).

### Local development

Local mode needs no Cloudflare account, credentials, or network: `wrangler dev` simulates Durable Objects and R2 on local disk.

```bash
cp .dev.vars.example .dev.vars   # local-only API_KEYS and FILE_URL_SECRET
npm run dev
curl -X POST http://127.0.0.1:8787/v1/sprites \
  -H 'Authorization: Bearer sk_dev_local_only_not_a_secret' \
  -H 'Content-Type: application/json' \
  -d '{"width":32,"height":32}'
```

`.dev.vars` is gitignored. The dev token in `.dev.vars.example` is public: the Worker refuses it unless `LOCAL_DEV` is `"1"` (set only in `.dev.vars` and the test config), so it can never open a deployed Worker. `FILE_URL_SECRET` must be at least 32 characters, or the Worker answers every request with 500.

### MCP

`POST /mcp` is a stateless streamable HTTP MCP server named `sprite-engine` (JSON responses, no sessions; `GET` and `DELETE` are 405). It needs the same bearer token. Tools: `create_sprite`, `import_file`, `apply_ops`, `render_preview`, `read_sprite`, `undo`, `redo`, `export`, `list_sprites`, `delete_sprite`. Previews come back as `image/png` content, and engine errors as tool results with `isError: true` whose text is the error JSON. Add the local server to Claude Code with:

```bash
claude mcp add --transport http sprite-engine http://localhost:8787/mcp --header "Authorization: Bearer sk_dev_local_only_not_a_secret"
```

`node scripts/walk-cycle.ts http://localhost:8787 sk_dev_local_only_not_a_secret` runs a scripted session (build a walk cycle, preview it, export and download it) against a running server.

### API keys

`API_KEYS` is a JSON object mapping a stable key id to the SHA-256 hex digest of its token, for example `{"agents":"<sha256>"}`. Sprites, uploads, and exports belong to the key id, so a key's token can be rotated without losing its sprites, and one key can never see another key's data. Make a key with:

```bash
npx tsx scripts/new-api-key.ts agents   # or: node scripts/new-api-key.ts agents (Node 22.18+)
```

It prints the token (give it to the caller, shown once) and the hash (put it in `API_KEYS`). Callers send `Authorization: Bearer <token>`.

### HTTP routes

Every route under `/v1` and `/mcp` needs the bearer token (default deny) except `GET /v1/files/:token`; `GET /api/health` is public too.

| Route | Body | Response |
| --- | --- | --- |
| `POST /v1/sprites` | `CreateSpec` | 201 `{ sprite_id, summary }` |
| `GET /v1/sprites` | | `{ sprites: [...] }`, most recently used first |
| `DELETE /v1/sprites/:id` | | `{ sprite_id, deleted: true }` |
| `POST /v1/sprites/:id/ops` | `{ ops, label?, preview? }` (`preview`: `true` or `PreviewOptions`) | `{ result, preview?: { png_base64, width, height, scale, frames }, preview_error? }` |
| `POST /v1/sprites/:id/undo`, `/redo` | | `{ undone, reason?, label?, summary }` |
| `POST /v1/sprites/:id/preview` | `PreviewOptions` | `image/png`, with `X-Image-Width`, `X-Image-Height`, `X-Image-Scale`, `X-Image-Frames` |
| `POST /v1/sprites/:id/read` | `ReadRequest` | `ReadResult` |
| `POST /v1/sprites/:id/export` | `ExportOptions` | `{ files: [{ name, mime, size, url, expires_at }] }` |
| `POST /v1/uploads` | raw file bytes, at most 25 MB | 201 `{ upload_id, size }` |
| `POST /v1/sprites/import` | `{ upload_id \| data_base64, spec?: ImportSpec, sprite_id? }` | 201 `{ sprite_id, summary, warnings }` |
| `GET /v1/files/:token` | | the file, as an attachment |

Request types are defined in `schema/engine.schema.json`. Inline `data_base64` imports may be at most 256 KB decoded; larger files go through `POST /v1/uploads`. To replace an existing sprite's palette from a `.gpl`, `.pal`, or `.hex` file, import with `spec.format` set to `palette_gpl`, `palette_pal`, or `palette_hex` and give its `sprite_id`. Download URLs are signed (HMAC-SHA256) and expire 7 days after the export.

Errors are JSON `{ code, message, op_index?, details? }`. Status codes: 422 `invalid_input`, 404 `sprite_not_found`, `upload_not_found`, or `not_found`, 413 `limit_exceeded`, 401 `unauthorized`, 403 `forbidden` (bad or expired download link), 500 `internal` (a generic message with an `error_id`; the detail is only logged), and 400 for other engine errors.

### Deploy

Deploy only from a clean checkout of `main` that matches `origin/main`.

```bash
# 1. Create the R2 bucket (once).
npx wrangler r2 bucket create sprite-engine-files

# 2. Lifecycle rules (once): exports expire after 7 days, uploads after 1 day.
npx wrangler r2 bucket lifecycle add sprite-engine-files expire-exports exports/ --expire-days 7
npx wrangler r2 bucket lifecycle add sprite-engine-files expire-uploads uploads/ --expire-days 1

# 3. Secrets (once, and again to rotate). Paste the values when prompted.
npx wrangler secret put API_KEYS          # {"<key_id>":"<sha256 hex>", ...}
openssl rand -base64 48 | npx wrangler secret put FILE_URL_SECRET

# 4. Deploy.
npm run deploy
```

Changing `FILE_URL_SECRET` invalidates every download link already handed out.
