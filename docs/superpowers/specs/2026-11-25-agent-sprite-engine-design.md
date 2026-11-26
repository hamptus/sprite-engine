# Agent Sprite Engine: Design

Date: 2026-11-25. Status: approved and implemented (updated 2026-11-26 to match what was built; see "Settled after builder review").

## Intent

A headless pixel-art and sprite-animation engine that AI agents drive through MCP tools (and a plain JSON HTTP API with the same operations). An agent creates a sprite, draws with explicit operations, renders a preview image to review its work, edits, and exports files. It replaces Aseprite on the backend so we carry no Aseprite license risk, while producing files that are fully compatible with Aseprite and game-engine pipelines.

The engine code never leaves our servers. Callers send operations and get back images and files.

The agent loop (prompting a model, deciding what to draw, retries) is a separate project. This project is only the sprite tool it calls.

## Goals

1. Agents can create, draw, animate, review and export sprites entirely through tool calls.
2. File compatibility with Aseprite: `.aseprite` files we write open in Aseprite and look identical; `.aseprite` files Aseprite writes open in ours and render identically. Sprite sheet PNG + JSON output matches Aseprite's JSON shape (Hash and Array) so existing importers work.
3. Every operation returns an optional scaled preview image so the calling model can see what it drew.
4. Runs on Cloudflare Workers, with sprite state held server-side between calls.
5. Every exposed operation is backed by tested Rust code. No operation silently does nothing.

## Non-goals

- Running Aseprite Lua scripts or emulating Aseprite's scripting API.
- Matching Aseprite's CLI flags. Compatibility is at the file level.
- Any browser UI, offline/PWA support, or client-side engine.
- The agent/model loop, end-user accounts, billing, or public sign-up.
- Real-time multi-user collaboration on one sprite.

## Anti-goals (failure even if it technically works)

- A file that opens in Aseprite but looks different from our render.
- Engine code, WASM, or source maps reachable by callers.
- A tool surface so large or fiddly that models misuse it. Fewer, well-described tools beat one tool per Aseprite feature.

## Who calls it

Our own agent projects only, authenticated with an API key. Not a public product yet.

## Approaches considered

1. **Rust core as WASM inside a Cloudflare Worker, one Durable Object per sprite (chosen).** The existing `sprite-core` crate runs unchanged on the server. A thin TypeScript Hono Worker hosts the MCP server and HTTP API and routes each call to the sprite's Durable Object, which keeps the document in memory and persists it to its own storage. Fast repeated edits, no document payloads in the model's context, and it reuses the code we have.
2. **Stateless API, document passed in and out on every call.** Simplest server, but every call ships the whole file through the model's context, which is slow, expensive, and error-prone for agents. Rejected.
3. **Native Rust server in a Cloudflare Container.** No WASM constraints, but slower cold starts, more ops work, and nothing we need that Workers lack for pixel-art sizes. Kept as a fallback because the same crate builds natively.

Rewriting the engine in TypeScript was rejected: slower for pixel work and it discards working Rust.

## What exists today and what changes

The repo is currently a browser IDE: the Rust engine compiles to WASM and ships to the browser.

- **Keep:** `crates/sprite-core` (document model, layers, cels, linked cels, tags, 19 blend modes, tilemaps, drawing tools, selections, RotSprite, effects, history, and `.aseprite`/PNG/sprite sheet/GIF/SVG/`.spritestudio` codecs). A spot check decoded and re-encoded 40 real Aseprite files from another local project without errors; pixel accuracy is not yet verified.
- **Replace:** `crates/sprite-wasm`. Its API is shaped around pointer strokes and viewport state. It becomes an operation-based session API (below).
- **Rewrite:** `src/worker/index.ts` becomes the MCP + HTTP API Worker.
- **Delete:** `src/client/`, `public/` (service worker, manifest, icon), `index.html`, `e2e/`, the browser-only dependencies (Vite client build, Tailwind, Playwright, jsdom, fake-indexeddb), the old spec and plan under `docs/specs` and `docs/plans`, and the static-assets config in `wrangler.jsonc`.
- **Cut from the engine's exposed surface:** spray, jumble/blur brush, eyedropper (replaced by pixel reading), pixel-perfect stroke filtering, isometric snap, and anything viewport-related. Code may stay in `sprite-core` if harmless, but it is not exposed.

## Architecture

```
Agent (separate project)
   |  MCP (streamable HTTP) or JSON HTTP, Bearer API key
   v
Hono Worker (TypeScript): auth, MCP tool definitions, input schema validation, routing
   |  RPC by sprite id
   v
SpriteSession Durable Object (one per sprite)
   - loads sprite-engine WASM (Rust)
   - holds the Document in memory
   - persists the document (.spritestudio bytes) and the edit's undo record to DO storage in one transaction after each mutating call
   - writes exports to R2
```

- `crates/sprite-engine` (renamed from `sprite-wasm`): `wasm-bindgen` session with roughly `new(json) / load(bytes, format) / apply(ops_json) -> result_json / render(opts_json) -> png bytes / export(opts_json) -> bytes / save() -> bytes`. All errors are structured (`code`, `message`, `op_index`), never panics.
- The operation schema is defined once in Rust (serde) and mirrored as JSON Schema for MCP tool inputs. A test checks the two agree.

## Tool surface (MCP)

Kept deliberately small. Each tool's description includes short examples, because models learn tools from their descriptions.

- `create_sprite`: width, height, color mode (RGBA, indexed, grayscale), palette (preset name or hex list), background. Returns `sprite_id` and a summary.
- `import_file`: `.aseprite`/`.ase`, PNG, GIF, sprite sheet (with grid), or palette file (`.gpl`, `.pal`, `.hex`). An image, animation, or sheet always creates a new sprite. A palette file, given with a `sprite_id`, replaces that sprite's palette as one undo step; it is the only import that changes an existing sprite, and it cannot create one. (Revised 2026-11-26; previously "creates a sprite or adds to one".)
- `apply_ops`: an ordered batch of operations applied atomically (all succeed or none, undo-able as one step). Optional `preview` options so one call can draw and return an image. Operation families:
  - Layers: add (image, group, tilemap), rename, delete, move, set visible/opacity/blend mode, duplicate, merge down, flatten.
  - Frames and animation: add, duplicate, delete, set duration, link and unlink cels, set cel opacity/offset, add/remove tags (forward, reverse, ping-pong).
  - Drawing (target layer + frame, color as hex or palette index): pixels (list of points, or a row-string grid with a legend for compact multi-color drawing), line, rectangle, ellipse, polygon, bezier curve, flood fill (contiguous or global, tolerance), gradient with dithering, brush size and shape, ink mode (normal, lock alpha, shading along a palette ramp), symmetry, and tiled wrapping.
  - Selection and transform: select rect/ellipse/polygon/by color with add/subtract/intersect, then move, copy, paste, flip, rotate (90s or RotSprite for arbitrary angles), scale, or clear.
  - Effects: outline, brightness/contrast, hue/saturation/value, invert, replace color, convolution presets, despeckle.
  - Palette: set colors, add, sort, generate ramp, quantize from image.
  - Sprite: resize canvas, scale sprite, change color mode, slices.
- `render_preview`: one frame, a tag, or all frames as a strip or grid; integer scale; optional pixel grid, onion skin, checkerboard background, and per-layer isolation. Returns an image the model can see.
- `read_sprite`: structure (layers, frames, tags, palette, and, with `include: ["history"]`, the undo history labels, cursor, and whether undo and redo are possible) and, for a region, pixel data as a compact grid of palette indices or hex. This replaces the eyedropper and lets the model check exact values.
- `undo` / `redo`.
- `export`: `.aseprite`, PNG (frame or all frames), animated GIF, sprite sheet PNG + Aseprite-style JSON (layout, padding, trim, extrude, scale, by tag or layer), SVG. Returns a short-lived download URL and file metadata.
- `list_sprites`, `delete_sprite`.

The JSON HTTP API exposes the same operations at `/v1/sprites/...` with the same schema, for callers that do not speak MCP.

## Compatibility verification

Aseprite is installed on the development Mac (`/Users/aaron/.local/bin/aseprite`). It is used only as a local test reference and is never shipped or run in production.

- **Reading:** for a corpus of real `.aseprite` files, render each frame with our engine and with `aseprite -b <file> --save-as frame{frame}.png`, and require pixel-identical output. Corpus: small fixture files generated by Aseprite scripts covering each feature (each blend mode, groups, linked cels, tags, tilemaps, indexed and grayscale modes, layer and cel opacity, slices), committed to the repo, plus the existing local game assets read in place and not committed.
- **Writing:** every fixture is decoded and re-encoded by our engine, then rendered by Aseprite, and must match our render pixel-for-pixel. Tags, durations, layer names and slices must survive.
- **Sprite sheets:** compare our sheet PNG and JSON against `aseprite -b --sheet --data` for the same inputs and options.
- These comparisons run as a local test suite skipped when Aseprite is not present, so CI without Aseprite still runs the Rust and Worker tests.
- Malformed and truncated files must return a structured error, never trap the WASM instance (fuzz the decoders).

## Constraints

- Hosting: Cloudflare Workers, Durable Objects, R2. Hono (TypeScript) for the Worker, Rust for the engine. `wrangler.jsonc` keeps `nodejs_compat` and observability.
- Worker memory is limited (128 MB per isolate), so sprite size is capped (see calls below).
- All engine errors are structured and safe to show to a model.

## Calls I made (correct any of these)

- MCP over streamable HTTP, implemented with Cloudflare's Agents SDK (`McpAgent`) or the official MCP TypeScript SDK on Hono, whichever fits Durable Object routing more cleanly (builder's choice). Built with the official SDK's low-level `Server` and its web-standard streamable HTTP transport, stateless (no MCP sessions, JSON responses), inside the Hono Worker; sprite state lives in the per-sprite Durable Objects, so MCP needs no session state of its own.
- Auth: Bearer API keys stored as Worker secrets; each key's sprites are isolated from other keys.
- Size caps: width and height up to 1024 px, up to 512 frames, up to 256 layers, and a total cel pixel budget of 32 MB per sprite (see memory below). Errors explain the cap.
- Retention: a sprite is deleted 30 days after its last use (Durable Object alarm). Export files in R2 expire after 7 days.
- Previews are returned inline as images in the tool result; exported files are returned as download URLs, because inline base64 for large files wastes model context.
- Undo history: stored in each sprite's Durable Object SQLite storage, not in memory and not in D1. Each edit produces a compact reverse record (only the cels and structure that changed), saved in the same transaction as the document. Undo survives Durable Object restarts. Up to 100 steps per sprite, oldest dropped first. (Revised 2026-11-26; previously in memory.)
- Local mode: the same Worker code runs locally with `wrangler dev`, which simulates Durable Objects, their SQLite storage, and R2 on local disk. Local mode must work with no Cloudflare account, no credentials, and no network access. Nothing in the service may call a Cloudflare-only or remote API.

## Settled after builder review (my calls)

- **Getting files in:** the HTTP API has `POST /v1/uploads` (raw bytes, max 25 MB) that stores the file in R2 and returns an `upload_id`. `import_file` takes either an `upload_id` or small inline base64 (up to 256 KB) for convenience. The Worker never fetches arbitrary URLs, which avoids SSRF.
- **Memory:** the size cap is a byte budget: total cel pixel data up to 32 MB per sprite (RGBA bytes; at most 1024x1024 per frame). Cels are copy-on-write so clones copy no pixels, and blank cels hold no buffer. Undo history lives in Durable Object storage (see calls above), so no undo history is held in memory in production. The 16 MB `MAX_HISTORY_BYTES` budget applies only to the in-memory `HistoryStack` that remains for local engine tests; it does not limit production undo, which is capped at 100 steps per sprite with each step stored as rows of at most 2 MB in the sprite's SQLite storage. Project saves stream JSON into the compressor and out in 1 MiB pieces, and loads parse as they decompress, so the engine's WebAssembly memory (which never shrinks) peaks under 80 MiB for one sprite at the caps through create, edits, save, reload, undo, and a 2048x2048 sheet export; `src/worker/test/memory.test.ts` measures this. Exports are made and written to R2 by the sprite's Durable Object one file at a time, and only file metadata crosses Workers RPC (whose messages are capped at 32 MiB), so the 64 MB export budget is reachable. (Revised 2026-11-26.)
- **Sprite sheets:** for strip, rows and columns layouts, our PNG pixels and JSON must match Aseprite exactly (JSON compared after parsing, so key order and whitespace don't count). For `packed`, we only check that output is valid: no overlaps, correct frame rectangles, and JSON that Aseprite-format importers accept. We don't copy Aseprite's packing algorithm, so packed frame positions differ from Aseprite's.
- **Accepted blend deviation:** Hue and Saturation blend modes can differ from Aseprite by 1 on one channel for rare inputs (2 and 37 of 65,536 random color pairs). Every other blend mode, every fixture, and every corpus file match exactly.
- **GIF export budget:** the 64 MB export budget is checked with a conservative size estimate before encoding, so some GIFs that would compress well are refused with `limit_exceeded`.
- **Other limits added while building:** uploads at most 25 MB, inline base64 imports at most 256 KB, uploads kept 1 day (R2 lifecycle rule), one export at most 64 MB across its files, and preview images at most 2048 px per side.
- **What survives a round trip:** "full compatibility" means everything Aseprite stores: user data (text, color, properties maps) on the sprite, layers, cels, tags, slices and tilesets; color profile; tileset flags; external file references; cel extra data; and layer UUIDs. Chunks we don't recognize are kept as raw bytes and written back unchanged where the format allows. Anything dropped produces a warning in the import result. The document model gets pass-through storage for this.
- **Key identity:** keys are configured as a JSON secret mapping a stable key id to a SHA-256 hash of the key value. Sprites belong to the key id, so rotating a key's value keeps its sprites. Durable Objects are named `<key_id>:<sprite_id>`, and `list_sprites` reads a per-key index kept in a small per-key Durable Object.
- **Success test:** the test gate (run locally until the repo has a remote and CI) is a scripted MCP client that replays a fixed walk-cycle session and checks outputs (`scripts/walk-cycle.ts`, run by `npm test` and, against `wrangler dev --local`, by `npm run smoke:local`). Before calling the project done, one manual run with a real model via Claude Code connected to the MCP server, reviewed by eye. Recorded in `docs/superpowers/acceptance/2026-11-25-walk-cycle.md`.
- **Deployment name:** the old `spritestudio` Worker was never deployed (checked on the Cloudflare account), so nothing is live to break. The new Worker is named `sprite-engine`.
- **Local corpus:** `/Users/aaron/code/janelda/assets/aseprite` (read in place, not committed). It covers single-layer and multi-frame sprites but no tags, so the generated fixtures must cover tags, groups, blend modes, tilemaps and user data. Target Aseprite version for comparisons is the locally installed 1.3.x.

## Left to the builder

- Exact Rust module layout for the operation schema and dispatcher.
- MCP library choice (above), JSON Schema generation approach, and how R2 download URLs are signed.
- How the fixture `.aseprite` files are generated (Aseprite Lua scripts run locally are fine for building fixtures).
- Which existing Rust tests to keep, rewrite, or delete as the surface changes.

## Success

An agent, using only the MCP tools, creates a 32x32 character with a 4-frame walk cycle tagged `walk`, reviews previews, exports `.aseprite` and a sprite sheet with JSON, and the `.aseprite` file opens in real Aseprite looking identical to our render. All compatibility tests pass locally against Aseprite, and the Rust and Worker test suites pass (locally; CI to be added when the repo has a remote).
