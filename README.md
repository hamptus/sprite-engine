# Sprite Engine

A headless pixel-art and sprite-animation engine for AI agents. Agents create sprites, draw with explicit operations, look at rendered previews, undo, and export files that open in Aseprite and in game-engine pipelines. The engine is Rust (`crates/sprite-core` and `crates/sprite-engine`) compiled to WebAssembly and runs inside a Hono Worker on Cloudflare. Each sprite lives in its own Durable Object, which keeps the document and its undo history in its SQLite storage. Uploads and exports live in R2 and are handed out as signed download links.

Callers are our own agent projects, authenticated with API keys. It is not a public product. There are two ways in, both backed by the same service layer (`src/worker/service.ts`):

- an MCP server at `/mcp` with 10 tools, for models (Claude Code and other MCP clients), and
- a JSON HTTP API under `/v1`, for code.

The engine code and WASM never leave the server. Callers send operations and get back images and files.

Requirements: Node 22.18 or later (the scripts in `scripts/` are TypeScript that Node runs directly), plus Rust with the `wasm32-unknown-unknown` target and `wasm-pack` to build the engine.

## Native local MCP server (no Worker, no network)

`crates/sprite-mcp` is a stdio MCP server that runs the engine in-process and keeps every sprite as a real `.aseprite` file in a folder you choose. It needs no account, API key, Node, or Cloudflare. It has the same ten tools as the hosted server, with local paths in place of uploads and download links.

```bash
cargo install --path crates/sprite-mcp
```

```bash
claude mcp add sprite-local -- sprite-mcp --dir ~/sprites
```

`--dir` (or `SPRITE_ENGINE_DIR`, default `./sprites`) holds the `.aseprite` files and the undo history; `--exports` (or `SPRITE_ENGINE_EXPORTS`, default `<dir>/exports`) receives exported files. `import_file` takes a `path`, and opening an existing `.aseprite` file edits it in place. Edits made to a file in Aseprite are picked up on the next call as an undo step.

Run its tests with `cargo test -p sprite-mcp`.

## Local mode

Local mode needs only this repo and the toolchain above (Node, plus Rust and `wasm-pack` to build the engine): no Cloudflare account, no credentials, and no network. `wrangler dev` simulates the Durable Objects, their SQLite storage, and R2 on local disk (under `.wrangler/state`), and nothing in the Worker calls a remote API. `npm run dev` builds the WASM first.

```bash
npm install
cp .dev.vars.example .dev.vars
npm run dev          # http://127.0.0.1:8787
```

`.dev.vars` is gitignored. It holds `API_KEYS`, `FILE_URL_SECRET`, and `LOCAL_DEV='1'`. The dev token in `.dev.vars.example`, `sk_dev_local_only_not_a_secret`, is public: the Worker refuses it unless `LOCAL_DEV` is `"1"`, so it can never open a deployed Worker. `FILE_URL_SECRET` must be at least 32 characters, or the Worker answers every request with 500.

Try it:

```bash
curl -X POST http://127.0.0.1:8787/v1/sprites \
  -H 'Authorization: Bearer sk_dev_local_only_not_a_secret' \
  -H 'Content-Type: application/json' \
  -d '{"width":32,"height":32}'
```

`node scripts/walk-cycle.ts http://127.0.0.1:8787 sk_dev_local_only_not_a_secret` runs a scripted MCP session against a running server: it builds a 32x32 four-frame walk cycle tagged `walk`, previews it, reads a frame back, exports an `.aseprite` file and a horizontal sprite sheet with hash JSON, and downloads them.

### Local smoke test

```bash
npm run smoke:local
```

This builds the WASM, then `scripts/local-smoke.sh` starts `wrangler dev --local` on port 8799 (or, if that is taken, the first free port above it, which it prints) with an empty environment (only `PATH`, `HOME`, and `WRANGLER_SEND_METRICS=false`, so no Cloudflare credentials), waits for `/api/health`, runs the walk-cycle session against it, and stops the server it started by its recorded process id. It reads its secrets from `.dev.vars.example` and keeps its state in a temporary directory, so it never reads or changes your `.dev.vars` or `.wrangler/state`. To use one exact port, set `SMOKE_PORT=<port>`; then it stops with an error if that port is taken.

## API keys

`API_KEYS` is a JSON object that maps a stable key id to the SHA-256 hex digest of its token, for example `{"agents":"<sha256>"}`. Sprites, uploads, and exports belong to the key id, so a token can be rotated without losing its sprites, and one key can never see another key's data. Make a key with:

```bash
node scripts/new-api-key.ts agents
```

It prints the token (give it to the caller; it is shown once) and the hash (merge it into `API_KEYS`). Callers send `Authorization: Bearer <token>`. Exports already handed out stay downloadable until their links expire, even after a key is removed.

## Connecting Claude Code over MCP

`POST /mcp` is a stateless streamable HTTP MCP server named `sprite-engine` (JSON responses, no sessions; `GET` and `DELETE` answer 405). It takes the same bearer token as the HTTP API.

```bash
# Local server
claude mcp add --transport http sprite-engine http://127.0.0.1:8787/mcp --header "Authorization: Bearer sk_dev_local_only_not_a_secret"

# Deployed Worker
claude mcp add --transport http sprite-engine https://<worker-host>/mcp --header "Authorization: Bearer <token>"
```

Tools: `create_sprite`, `import_file`, `apply_ops`, `render_preview`, `read_sprite`, `undo`, `redo`, `export`, `list_sprites`, `delete_sprite`. `apply_ops` runs a batch of operations as one undo step and can return a preview in the same call. Previews come back as `image/png` content. Exports come back as download links (`resource_link` items), not inline bytes. Engine errors are tool results with `isError: true` whose text is the error JSON, so the model can read and fix them.

What the tools do to help a model draw well:

- `apply_ops` lists every operation with its fields, enum values, and object shapes, generated from the schema, and a wrong field is answered with the JSON it accepts.
- Every edit reports what it changed (each cel, the pixel count, and the bounding box) and notes likely mistakes: colors outside the palette, a cel mostly overwritten, stray single pixels, a selection left active.
- `create_sprite` returns the palette by index. `palette_lock` (or the `set_palette_lock` operation) snaps everything drawn to the nearest palette color, measured in OKLab; `snap_to_palette` recolors existing pixels.
- Previews have two styles: `"inspect"` (pixel grid, checkerboard, and rulers labeled with sprite coordinates) and `"clean"` (flat background, no overlays, at most 4x) for judging the art.
- `read_sprite` with `include: ["lint"]` checks the rendered sprite for off-palette colors, near-duplicate colors, isolated pixels, and partly transparent pixels.
- `import_file` with a `sprite_id` adds a file, or another sprite (`from_sprite_id`), to an existing sprite as a new layer.
- Drawing operations take `target.frames` to repeat on several frames, `text` draws a built-in pixel font, `pixels_grid` has a `"replace"` mode that also erases, `gradient` refuses to cover existing pixels without `overwrite: true`, and `scale_sprite` has a `"dominant"` method that shrinks without inventing colors.

## HTTP API

Every route under `/v1` and `/mcp` needs the bearer token (default deny), except `GET /v1/files/:token`. `GET /api/health` is public too.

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
| `POST /v1/uploads` | raw file bytes, with `Content-Length` (streamed into R2; 411 without it) | 201 `{ upload_id, size }` |
| `POST /v1/sprites/import` | `{ upload_id \| data_base64, spec?: ImportSpec, sprite_id? }` | 201 `{ sprite_id, summary, warnings }` |
| `GET /v1/files/:token` | | the file, as an attachment |

Request and result types are defined in `schema/engine.schema.json`, generated from the Rust types. Inline `data_base64` imports may be at most 256 KB decoded; larger files go through `POST /v1/uploads`. To replace an existing sprite's palette from a `.gpl`, `.pal`, or `.hex` file, import with `spec.format` set to `palette_gpl`, `palette_pal`, or `palette_hex` and give its `sprite_id`. Any other import with a `sprite_id` adds the file to that sprite as a new top layer placed by `as_layer` (`name`, `frame`, `x`, `y`), and `from_sprite_id` in place of a file copies another sprite in the same way. Download links are signed with HMAC-SHA256 and expire 7 days after the export.

Errors are JSON `{ code, message, op_index?, details? }`. Status codes: 422 `invalid_input`, and `limit_exceeded` for a sprite or export limit (size, frames, layers, pixel data, export budget, read region); 413 `limit_exceeded` for a request too large to accept (a JSON body over 8 MB, an upload over 25 MB, or inline import data over 256 KB), with `details.what` set to `"request size"`; 411 `length_required` (an upload without `Content-Length`); 404 `sprite_not_found`, `upload_not_found`, or `not_found`; 401 `unauthorized`; 403 `forbidden` (bad or expired download link); 500 `internal` (a generic message with an `error_id`; the detail is only logged); 400 for other engine errors.

## Limits

| Limit | Value |
| --- | --- |
| Width and height | 1 to 1024 px |
| Frames | 512 |
| Layers | 256 |
| Pixel data per sprite (RGBA bytes across all cels) | 32 MB |
| Undo steps per sprite | 100, oldest dropped first |
| Upload size | 25 MB |
| Inline `data_base64` import | 256 KB decoded |
| JSON request body | 8 MB |
| Export size (all files of one export) | 64 MB |
| Sprite retention | deleted 30 days after last use |
| Export retention | 7 days (signed links and R2 lifecycle rule) |
| Upload retention | 1 day (R2 lifecycle rule) |

Errors that hit a limit are `limit_exceeded` and name the limit.

## Tests

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
npm run typecheck
npm test              # Vitest in workerd, including the walk-cycle MCP session
npm run smoke:local   # the same session against wrangler dev --local
```

### Aseprite compatibility suites (local only)

Three suites compare our output against a locally installed Aseprite 1.3.x, which is a test reference only and is never shipped or run in production:

- `compat_read`: our render of each `.aseprite` file matches `aseprite -b <file> --save-as frame{frame}.png` pixel for pixel.
- `compat_write`: files we write, rendered by Aseprite, match our render, and tags, durations, layer names and slices survive.
- `compat_sheet`: our sprite sheet PNG and JSON match `aseprite -b --sheet --data` for the same options.

```bash
cargo test -p sprite-core --test compat_read --test compat_write --test compat_sheet
```

They find Aseprite at `$ASEPRITE`, then `/Users/aaron/.local/bin/aseprite`, then `aseprite` on the `PATH`, and skip (pass) when it is missing, so CI without Aseprite still runs everything else. Each Aseprite call is stopped after 60 seconds (`ASEPRITE_TIMEOUT_SECS` changes this) and the test fails naming the command. The fixtures in `crates/sprite-core/tests/fixtures` are committed. The suites also read a local corpus of real files in place (not committed) from `$SPRITE_COMPAT_CORPUS`, by default `/Users/aaron/code/janelda/assets/aseprite`, and skip it when the directory is missing.

## Deploy

Deploy only from a clean checkout of `main` that matches `origin/main`:

```bash
git checkout main && git pull --ff-only
git status --porcelain            # must print nothing
git rev-parse HEAD origin/main    # must print the same commit twice
```

Once per account (the bucket name must match `wrangler.jsonc`):

```bash
# 1. The R2 bucket.
npx wrangler r2 bucket create sprite-engine-files

# 2. Lifecycle rules: exports expire after 7 days, uploads after 1 day.
npx wrangler r2 bucket lifecycle add sprite-engine-files expire-exports exports/ --expire-days 7
npx wrangler r2 bucket lifecycle add sprite-engine-files expire-uploads uploads/ --expire-days 1

# 3. Secrets (again to rotate). Paste the values when prompted. Never set LOCAL_DEV in production.
npx wrangler secret put API_KEYS          # {"<key_id>":"<sha256 hex>", ...}
openssl rand -base64 48 | npx wrangler secret put FILE_URL_SECRET
```

Then deploy (this builds the WASM first):

```bash
npx wrangler deploy --dry-run   # optional check
npm run deploy
```

Changing `FILE_URL_SECRET` invalidates every download link already handed out.

## Known deviations from Aseprite

- **Hue and Saturation blend modes:** on rare inputs one channel can differ from Aseprite by 1 (2 of 65,536 random color pairs for Hue and 37 of 65,536 for Saturation). All other blend modes match exactly, and every committed fixture and corpus file matches.
- **Packed sprite sheets:** the `packed` layout uses our own packing, so frame positions differ from Aseprite's. The output is valid (no overlaps, correct frame rectangles, JSON that Aseprite-format importers accept). The strip, rows and columns layouts match Aseprite exactly.
- **GIF export size check:** the size estimate made before encoding is conservative, so a GIF that would compress well can still be refused with `limit_exceeded` (for example, many frames at a large scale). Export fewer frames or a smaller scale.

## Layout

- `crates/sprite-core`: document model, layers, cels, tags, blend modes, tilemaps, drawing, selections, effects, and the `.aseprite`, PNG, GIF, SVG, sprite sheet and `.spritestudio` codecs.
- `crates/sprite-engine`: the operation schema, session, preview, read and export logic, and the `wasm-bindgen` API the Worker loads.
- `schema/engine.schema.json`: JSON Schema for every request and result, generated from the Rust types.
- `src/worker`: the Hono Worker (`app.ts`, `http.ts`, `mcp.ts`, `service.ts`, `files.ts`, `auth.ts`) and the `SpriteSession` (`sprite-session.ts`) and `KeyIndex` (`key-index.ts`) Durable Objects.
- `scripts`: `new-api-key.ts`, `walk-cycle.ts`, `local-smoke.sh`.
- `docs/superpowers`: the design spec, the implementation plan, and acceptance runs.
