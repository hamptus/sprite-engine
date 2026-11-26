# Agent Sprite Engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turn the SpriteStudio browser IDE into a headless, server-side sprite engine that agents drive through MCP tools and a JSON HTTP API, producing files fully compatible with Aseprite.

**Architecture:** The existing pure-Rust `sprite-core` crate stays the engine. A new `sprite-engine` crate wraps it in an operation-based `Session` (JSON ops in, structured results out) and compiles to WASM. A TypeScript Hono Worker authenticates callers, exposes MCP tools and HTTP routes over one shared service layer, and routes each sprite to its own `SpriteSession` Durable Object, which runs the WASM session and persists the document. Exports and uploads live in R2. Compatibility is proven by local tests that compare our output with the installed Aseprite.

**Tech Stack:** Rust 2021 (`serde`, `schemars`, `flate2`, `png`, `gif`, `wasm-bindgen`), wasm-pack, TypeScript, Hono, Cloudflare Workers + Durable Objects (SQLite storage) + R2, `agents` (Cloudflare Agents SDK, `createMcpHandler`) with `@modelcontextprotocol/sdk`, `zod`, Vitest with `@cloudflare/vitest-pool-workers`.

**Spec:** `docs/superpowers/specs/2026-11-25-agent-sprite-engine-design.md`

## Global Constraints

- Branch: `feat/agent-sprite-engine` (there is no `develop`; PR into `main`).
- Hosting: Cloudflare Workers, Durable Objects, R2 only. Worker name `sprite-engine`. `wrangler.jsonc` keeps `compatibility_flags: ["nodejs_compat"]` and observability logs + traces enabled.
- No engine code, `.wasm`, or source maps are ever served to callers. No static assets binding.
- Caps: width and height `1..=1024`; frames `<= 512`; layers `<= 256`; total cel pixel data `<= 32 MB` (RGBA bytes) per sprite; undo history `<= 100` steps and `<= 32 MB` of non-shared pixel data, oldest dropped first.
- Uploads `<= 25 MB`; inline base64 imports `<= 256 KB` decoded.
- Retention: sprite deleted 30 days after last use; export files expire after 7 days.
- Undo history is stored in each sprite's Durable Object SQLite storage (not memory, not D1), up to 100 steps, and survives eviction.
- Local mode: `wrangler dev` must run the whole service with no Cloudflare account, credentials, or network. No code path may call a remote or Cloudflare-only API.
- All engine errors are structured `{ code, message, op_index? }`, never a panic or WASM trap.
- Aseprite (`/Users/aaron/.local/bin/aseprite`, 1.3.x) is a local test reference only. Never shipped, never run in production, never called from CI.
- Rust crates are proprietary: `publish = false`, `license = "LicenseRef-Proprietary"`.
- Writing rules for all code comments, docs and commit messages: no em dashes, no emojis, no hard-wrapped paragraphs.

## Review Focus

1. **Layer referenced by a name that matches zero or two layers.** Expect a structured `layer_not_found` / `layer_ambiguous` error that lists the existing layer names and ids, so the model can recover. Pinned in Task 6.
2. **Drawing coordinates off-canvas or extreme (`-5`, `width + 3`, `i32::MAX`).** Expect clipping (or wrapping in tiled mode) with no panic or overflow. Pinned in Task 7.
3. **A batch that fails partway (op 3 of 5 invalid).** Expect the sprite unchanged, no history entry, and `op_index: 2` in the error. Pinned in Task 6.
4. **Two callers sending ops to the same sprite at the same time.** Expect both batches applied in some order and the persisted document containing both. Pinned in Task 13.
5. **Durable Object evicted between calls.** Expect the next call to reload the sprite from storage unchanged, and `undo` to still work, because undo records live in Durable Object storage. Pinned in Task 13.

---

## File Map

- `Cargo.toml`: workspace members `crates/sprite-core`, `crates/sprite-engine`.
- `crates/sprite-core/`: existing engine. Modified: `document.rs` (copy-on-write cels, pass-through metadata), `error.rs` (caps), `history.rs` (rewritten), `codecs/aseprite.rs` (full chunk coverage), `codecs/png_atlas.rs` (Aseprite sheet parity).
  - `tests/compat/mod.rs`: Aseprite reference harness helpers.
  - `tests/compat_read.rs`, `tests/compat_write.rs`, `tests/compat_sheet.rs`: local-only compatibility suites.
  - `tests/fixtures/gen/make_fixtures.lua`: Aseprite script that generates fixtures.
  - `tests/fixtures/aseprite/*.aseprite`: committed generated fixtures.
  - `tests/fuzz_decoders.rs`: truncation and corruption tests.
- `crates/sprite-engine/` (replaces `crates/sprite-wasm/`):
  - `src/lib.rs`: re-exports; `src/error.rs`: `EngineError`, `ErrorCode`.
  - `src/refs.rs`: `LayerRef`, `ColorRef`, `Target`, resolution helpers.
  - `src/ops.rs`: `Op` enum (serde + schemars).
  - `src/session.rs`: `Session` (create/import/load/save/apply/undo/redo).
  - `src/apply/{structure,draw,select,effects}.rs`: op handlers by family.
  - `src/render.rs`: `PreviewOptions`, `render_preview`.
  - `src/read.rs`: `ReadRequest`, `ReadResult`, pixel grid encoding.
  - `src/export.rs`: `ExportOptions`, `ExportFile`, `export`.
  - `src/schema.rs` + `src/bin/gen_schema.rs`: JSON Schema output.
  - `src/wasm.rs`: `#[wasm_bindgen] WasmSession` (wasm32 only).
  - `tests/*.rs`: per-family tests.
- `schema/engine.schema.json`: generated, committed.
- `src/worker/`:
  - `index.ts`: Hono app, routes, exports DO classes.
  - `auth.ts`: API key middleware. `files.ts`: R2 uploads, exports, signed URLs.
  - `engine.ts`: WASM loader. `sprite-session.ts`: `SpriteSession` DO. `key-index.ts`: `KeyIndex` DO.
  - `service.ts`: shared operations used by HTTP and MCP. `http.ts`: `/v1` routes. `mcp.ts`: MCP tools.
  - `schema.ts`: zod schemas built from `schema/engine.schema.json`.
  - `test/*.test.ts`: Workers-pool tests.
- `wrangler.jsonc`, `package.json`, `vitest.config.ts`, `tsconfig.json`, `README.md`.

---

### Task 1: Strip the browser app and set up the new workspace

**Files:**
- Delete: `src/client/`, `public/`, `index.html`, `e2e/`, `playwright.config.ts`, `vite.config.ts`, `dist/`, `test-results/`, `docs/specs/`, `docs/plans/`, `crates/sprite-wasm/`
- Create: `crates/sprite-engine/Cargo.toml`, `crates/sprite-engine/src/lib.rs`
- Modify: `Cargo.toml`, `crates/sprite-core/Cargo.toml`, `package.json`, `wrangler.jsonc`, `vitest.config.ts`, `tsconfig.json`, `.gitignore`, `src/worker/index.ts`, `src/worker/worker.test.ts`

**Interfaces:**
- Produces: crate `sprite-engine` (`crate-type = ["cdylib", "rlib"]`, depends on `sprite-core`, `serde`, `serde_json`, `schemars = "0.8"`, and `wasm-bindgen` only under `[target.'cfg(target_arch = "wasm32")'.dependencies]`). npm scripts `build:wasm` (`wasm-pack build crates/sprite-engine --target web --release --out-dir ../../src/worker/pkg`), `test`, `typecheck`, `deploy`, `dev`.

- [ ] **Step 1:** Delete the files listed above and remove browser-only devDependencies (`@playwright/test`, `@tailwindcss/vite`, `tailwindcss`, `vite`, `jsdom`, `fake-indexeddb`). Add `@cloudflare/vitest-pool-workers`, `agents`, `@modelcontextprotocol/sdk`, `zod`.
- [ ] **Step 2:** Rename the workspace member to `crates/sprite-engine` with an empty `lib.rs`. Set `publish = false` and `license = "LicenseRef-Proprietary"` in the workspace package and both crates.
- [ ] **Step 3:** Rewrite `wrangler.jsonc`: `name: "sprite-engine"`, `main: "src/worker/index.ts"`, no `assets`, keep compatibility date, `nodejs_compat`, observability. Add `durable_objects.bindings` for `SPRITE_SESSION` (class `SpriteSession`) and `KEY_INDEX` (class `KeyIndex`), a `migrations` entry with `new_sqlite_classes: ["SpriteSession", "KeyIndex"]`, and `r2_buckets` binding `FILES` (bucket `sprite-engine-files`). Run `npx wrangler types`.
- [ ] **Step 4:** Reduce `src/worker/index.ts` to a Hono app with only `GET /api/health` returning `{ "service": "sprite-engine", "status": "ok" }`, plus placeholder DO classes exported so wrangler validates. Rewrite `worker.test.ts` to one test for that route, running under `@cloudflare/vitest-pool-workers` (`vitest.config.ts` uses `defineWorkersConfig` with `wrangler: { configPath: "./wrangler.jsonc" }`). Move it to `src/worker/test/health.test.ts`.
- [ ] **Step 5:** Verify: `cargo test --workspace` passes, `npm run typecheck` passes, `npm test` passes, `npx wrangler deploy --dry-run` succeeds.
- [ ] **Step 6:** Commit: `chore: strip browser IDE and scaffold headless sprite-engine workspace`.

### Task 2: Aseprite reference harness and generated fixtures

**Files:**
- Create: `crates/sprite-core/tests/compat/mod.rs`, `crates/sprite-core/tests/fixtures/gen/make_fixtures.lua`, `crates/sprite-core/tests/fixtures/aseprite/*.aseprite`, `crates/sprite-core/tests/compat_read.rs`

**Interfaces:**
- Produces (in `tests/compat/mod.rs`):
  - `fn aseprite_bin() -> Option<PathBuf>`: `$ASEPRITE` env var, else `/Users/aaron/.local/bin/aseprite` if it exists, else `which aseprite`. `None` means skip.
  - `fn aseprite_render_frames(file: &Path) -> Vec<CanvasBuffer>`: runs `aseprite -b <file> --save-as <tmp>/f{frame}.png`, decodes each PNG in frame order.
  - `fn assert_canvas_eq(ours: &CanvasBuffer, theirs: &CanvasBuffer, label: &str)`: panics with the first 10 differing pixels `(x, y, ours, theirs)` and total diff count. Pixels with alpha 0 on both sides compare equal regardless of RGB.
  - `fn fixtures() -> Vec<PathBuf>` (committed fixtures) and `fn corpus() -> Vec<PathBuf>` (`$SPRITE_COMPAT_CORPUS`, default `/Users/aaron/code/janelda/assets/aseprite`, empty if missing).
  - Macro or helper `skip_without_aseprite!()` that prints `SKIP: aseprite not found` and returns.

- [ ] **Step 1:** Write `make_fixtures.lua` (run with `aseprite -b --script make_fixtures.lua`, output dir from `app.params.out`). Generate small (8x8 to 32x32) files: one per blend mode (19, bottom layer gradient, top layer with partial alpha in that mode), `groups_nested` (group inside group, hidden child, group opacity), `linked_cels` (frames 1 to 3 linked to frame 0), `tags_directions` (forward, reverse, pingpong, pingpong reverse, repeat counts, tag colors), `opacity` (layer opacity 128 plus cel opacity 64), `indexed` (indexed mode with transparent index 3), `grayscale`, `tilemap` (16x16 tiles, flips), `slices` (one plain, one 9-slice with pivot, keyed on two frames), `user_data` (text + color + properties on sprite, layer, cel, tag, slice, tileset), `durations` (frames 10 ms, 100 ms, 65535 ms), `unicode_names` (layer and tag names with non-ASCII characters).
- [ ] **Step 2:** Run the script locally, commit the generated `.aseprite` files, and add a header comment to the Lua file with the exact command used.
- [ ] **Step 3:** Write `compat_read.rs` test `decoded_composite_matches_aseprite`: for every file in `fixtures()` and `corpus()`, decode with `decode_aseprite`, `composite_frame(i, false)` for each frame, and `assert_canvas_eq` against `aseprite_render_frames`. Collect all failures and report them together rather than stopping at the first file.
- [ ] **Step 4:** Run `cargo test -p sprite-core --test compat_read -- --nocapture`. Expected: runs, and fails on some fixtures (this is the baseline). Record the failing list in the commit message body.
- [ ] **Step 5:** Commit: `test(compat): add Aseprite reference harness and generated fixtures`.

### Task 3: Full `.aseprite` chunk coverage and pass-through metadata

**Files:**
- Modify: `crates/sprite-core/src/document.rs`, `crates/sprite-core/src/codecs/aseprite.rs`, `crates/sprite-core/src/codecs/mod.rs`
- Create: `crates/sprite-core/src/userdata.rs`, `crates/sprite-core/tests/aseprite_metadata_tests.rs`, `crates/sprite-core/tests/fuzz_decoders.rs`

**Interfaces:**
- Produces:
  - `pub struct UserData { pub text: Option<String>, pub color: Option<Rgba>, pub properties: Vec<(String, PropertyMap)> }` where the outer key is the extension id (`""` for user properties) and `PropertyMap`/`PropertyValue` cover every Aseprite property type (bool, int8..uint64, fixed, float, double, string, point, size, rect, vector, nested map, uuid).
  - `pub user_data: UserData` on `Document`, `Layer`, `Cel`, `FrameTag`, `Slice`, `Tileset`.
  - `Document` fields: `pub color_profile: Option<ColorProfile>`, `pub external_files: Vec<ExternalFile>`, `pub unknown_chunks: Vec<RawChunk { frame: usize, chunk_type: u16, data: Vec<u8> }>`; `Layer.uuid: Option<[u8; 16]>`; `Cel.extra: Option<CelExtra>`; `Tileset.flags: u32` and external-file fields.
  - `pub fn decode_aseprite_with_warnings(name: &str, bytes: &[u8]) -> Result<(Document, Vec<String>), SpriteError>`; `decode_aseprite` stays and discards warnings.
  - `import_any_document` returns `(Document, Vec<String>)`.

- [ ] **Step 1:** Write failing tests in `aseprite_metadata_tests.rs`: `user_data_roundtrips_on_every_object` (decode `user_data` fixture, re-encode, decode, assert every `UserData` equal and the properties map contains each value type the fixture set), `color_profile_roundtrips`, `layer_uuid_roundtrips` (synthetic doc with uuids set, header flag 4), `unknown_chunk_is_preserved_byte_for_byte` (insert a synthetic chunk type `0x2FFF` into an encoded file, decode, re-encode, assert the chunk bytes appear unchanged in the same frame), `unicode_names_roundtrip`, `durations_roundtrip` (10, 100, 65535).
- [ ] **Step 2:** Write failing tests in `fuzz_decoders.rs`: `truncated_files_return_errors` (for every fixture, every prefix length in steps of 7 bytes returns `Err`, never panics, using `std::panic::catch_unwind`), `bit_flipped_files_never_panic` (deterministic xorshift seed 42, 2,000 single-byte corruptions per fixture, result may be `Ok` or `Err`), and the same two for `decode_gif` and `decode_png_canvas`. Also `oversized_header_rejected`: header claiming 5000x5000 returns `InvalidDimensions` without allocating.
- [ ] **Step 3:** Run `cargo test -p sprite-core` and confirm the new tests fail.
- [ ] **Step 4:** Implement chunks `0x2020` (user data, attached to the preceding object per the Aseprite spec's ordering rules), `0x2007` (color profile), `0x2008` (external files), `0x2006` (cel extra), layer UUID, tileset flags and external references, and raw pass-through of unrecognized chunk types (written back in their original frame, after known chunks). Emit a warning string for anything dropped. Guard every length and count read against the remaining buffer.
- [ ] **Step 5:** Run `cargo test -p sprite-core`. Expected: all pass.
- [ ] **Step 6:** Commit: `feat(codecs): full Aseprite chunk coverage with user data and pass-through`.

### Task 4: Pixel-exact read and write compatibility

**Files:**
- Modify: `crates/sprite-core/src/blend.rs`, `crates/sprite-core/src/document.rs` (compositor), `crates/sprite-core/src/codecs/aseprite.rs` as findings require
- Create: `crates/sprite-core/tests/compat_write.rs`

**Interfaces:**
- Consumes: Task 2 harness, Task 3 codec.

- [ ] **Step 1:** Write `compat_write.rs` test `reencoded_file_renders_identically_in_aseprite`: for each fixture and corpus file, decode, `encode_aseprite`, write to a temp file, render with Aseprite, and `assert_canvas_eq` against our `composite_frame`. Also assert Aseprite can re-save our file without error (`aseprite -b ours.aseprite --save-as resaved.aseprite` exits 0) and that decoding `resaved` gives equal layer names, tags, durations, slices and user data.
- [ ] **Step 2:** Run `cargo test -p sprite-core --test compat_read --test compat_write -- --nocapture` and list every failure.
- [ ] **Step 3:** Fix each failure in the compositor, blend math, or codec until both suites pass. Match Aseprite's integer blend formulas (its rounding in `MUL_UN8` and `blend_*` functions as described in its public file format and blend documentation), not floating-point approximations. Add a focused unit test in `crates/sprite-core/tests/core_document_tests.rs` for each distinct bug fixed, named after the behavior (for example `color_dodge_with_full_white_saturates`).
- [ ] **Step 4:** Run `cargo test --workspace` plus both compat suites. Expected: all pass.
- [ ] **Step 5:** Commit: `fix(core): pixel-exact compositing and encoding verified against Aseprite`.

### Task 5: Copy-on-write cels, size caps, and memory-budgeted history

**Files:**
- Modify: `crates/sprite-core/src/document.rs`, `crates/sprite-core/src/tilemap.rs`, `crates/sprite-core/src/error.rs`, `crates/sprite-core/src/history.rs`, `crates/sprite-core/Cargo.toml` (`serde` feature `rc`)
- Test: `crates/sprite-core/tests/history_tests.rs`

**Interfaces:**
- Produces:
  - `CelData::Image(Arc<CanvasBuffer>)` and tileset tile storage as `Arc<CanvasBuffer>`. Mutating paths use `Arc::make_mut`, so cloning a `Document` copies no pixels.
  - `error.rs` constants: `MAX_CANVAS_DIM = 1024`, `MAX_FRAMES = 512`, `MAX_LAYERS = 256`, `MAX_CEL_BYTES = 32 * 1024 * 1024`; new variants `SpriteError::LimitExceeded { what: &'static str, limit: u64, requested: u64 }`.
  - `Document::cel_pixel_bytes(&self) -> u64` (sum over unique buffers, counting linked cels once).
  - `HistoryStack::new(max_entries: usize, max_bytes: u64)`, `record(&mut self, label, doc: &Document)`, `undo(&mut self) -> Option<Document>`, `redo(&mut self) -> Option<Document>`, `entries_meta()`, `retained_bytes(&self) -> u64` (bytes of buffers in history not shared by `Arc::ptr_eq` with the current document or a newer entry).

- [ ] **Step 1:** Write failing tests: `clone_shares_pixels` (clone a 1024x1024 doc, assert `Arc::ptr_eq` on its cel buffers), `history_stores_only_changed_cels` (64-frame 256x256 doc, 100 single-pixel edits on one cel, assert `retained_bytes() <= 100 * 256 * 256 * 4` and far below 100 full copies), `history_drops_oldest_over_byte_budget` (budget 1 MB, edits on distinct 256x256 cels, assert `retained_bytes() <= 1 MB` and the oldest labels are gone), `undo_redo_restore_exact_document`, and cap tests: 1025-wide create fails with `InvalidDimensions`, 513th frame fails with `LimitExceeded { what: "frames" }`, 257th layer fails, adding a frame that would exceed `MAX_CEL_BYTES` fails.
- [ ] **Step 2:** Run `cargo test -p sprite-core` and confirm failures.
- [ ] **Step 3:** Implement. History entries hold full `Document` clones (now shallow). Enforce caps in `Document::new`, `add_frame`, `duplicate_frame`, every `add_*_layer`, `duplicate_layer`, `resize_*`, and in decoders (`from_decoded_parts`).
- [ ] **Step 4:** Run `cargo test --workspace` and the compat suites. Expected: all pass.
- [ ] **Step 5:** Commit: `perf(core): copy-on-write cels, enforce size caps, byte-budgeted undo history`.

### Task 6: Engine session, references, and structural operations

**Files:**
- Create: `crates/sprite-engine/src/{lib,error,refs,ops,session}.rs`, `crates/sprite-engine/src/apply/{mod,structure}.rs`
- Test: `crates/sprite-engine/tests/session_structure_tests.rs`

**Interfaces:**
- Produces:
  - `pub struct EngineError { pub code: ErrorCode, pub message: String, pub op_index: Option<usize>, pub details: Option<serde_json::Value> }` (serde). `ErrorCode` snake_case: `invalid_input`, `layer_not_found`, `layer_ambiguous`, `frame_out_of_range`, `tag_not_found`, `limit_exceeded`, `incompatible_layer`, `no_selection`, `decode_failed`, `history_empty`, `internal`. `impl From<SpriteError> for EngineError`.
  - `#[serde(untagged)] pub enum LayerRef { Id(u32), Name(String) }`. `#[serde(untagged)] pub enum ColorRef { Hex(String) /* "#rgb", "#rrggbb", "#rrggbbaa", "transparent" */, Index { index: u8 } }`. `pub struct Target { pub layer: LayerRef, #[serde(default)] pub frame: usize }`.
  - `fn resolve_layer(doc: &Document, r: &LayerRef) -> Result<LayerId, EngineError>`: on failure `details` = `{ "layers": [{ "id", "name" }] }`.
  - `#[serde(tag = "op", rename_all = "snake_case")] pub enum Op`, structural variants: `AddLayer { name, kind: LayerKindSpec /* image | group | tilemap { tile_width, tile_height } */, parent: Option<LayerRef>, index: Option<usize> }`, `RenameLayer`, `DeleteLayer`, `MoveLayer { layer, index, parent }`, `SetLayer { layer, visible, opacity, blend_mode, locked }` (all optional), `DuplicateLayer`, `MergeDown`, `Flatten`, `AddFrame { after: Option<usize>, duration_ms: Option<u16>, copy: bool }`, `DeleteFrame`, `SetFrameDuration { frames: FrameSel, duration_ms }`, `LinkCels { layer, frames }`, `UnlinkCel`, `SetCel { target, opacity, x, y, z_index }`, `ClearCel`, `AddTag { name, from, to, direction, repeat, color }`, `RemoveTag { name }`, `SetUserData { object: ObjectRef, text, color, properties }`.
  - `pub struct CreateSpec { pub width: u32, pub height: u32, pub color_mode: ColorModeSpec, pub palette: Option<PaletteSpec /* preset name or hex list */>, pub background: Option<ColorRef>, pub name: Option<String> }`.
  - `pub struct Session { .. }` with `Session::create(&CreateSpec) -> Result<Session, EngineError>`, `Session::load(bytes: &[u8]) -> Result<Session, EngineError>` (`.spritestudio`), `save(&self) -> Result<Vec<u8>, EngineError>`, `apply(&mut self, ops: &[Op], label: Option<&str>) -> Result<(ApplyResult, UndoRecord), EngineError>`, `revert(&mut self, record: &UndoRecord) -> Result<UndoRecord /* inverse, used for redo */, EngineError>`, `summary(&self) -> SpriteSummary`. The `Session` owns no history; the host stores records.
  - `pub struct UndoRecord { pub label: String, .. }` with `to_bytes(&self) -> Vec<u8>` (zlib-compressed) and `UndoRecord::from_bytes(&[u8]) -> Result<UndoRecord, EngineError>`. It holds the document structure before the edit with pixel buffers stripped, plus the before-state of only the cels and tilemap grids whose `Arc` pointer changed (detected by `Arc::ptr_eq` between the before and after documents). `revert` restores those and returns the inverse record. A record that does not match the current document shape fails with `invalid_input`, never a panic.
  - `ApplyResult { applied: usize, summary: SpriteSummary, created: Vec<CreatedRef> }` (ids of new layers, frames, tags). `SpriteSummary { width, height, color_mode, frames, layers: [{id, name, kind, visible, opacity, blend_mode, parent}], tags: [{name, from, to, direction}], palette_size, cel_bytes }`.

- [ ] **Step 1:** Write failing tests: `create_validates_and_summarizes`, `add_layer_by_name_then_reference_by_name`, `ambiguous_layer_name_errors_with_listing` (two layers `"body"`, reference `"body"`, assert `code == layer_ambiguous` and `details.layers` has both ids), `missing_layer_errors_with_listing`, `batch_is_atomic` (5 ops, op index 2 references a missing frame: assert error `op_index == Some(2)`, summary unchanged, no record produced), `batch_produces_one_record_that_reverts_exactly` (apply a mixed batch, `revert`, assert the saved bytes equal the pre-batch bytes; then revert the inverse and assert the post-batch bytes), `record_holds_only_changed_cels` (64-frame 256x256 sprite, one-pixel edit, record bytes under 300 KB), `records_roundtrip_through_bytes`, `revert_mismatched_record_errors`, `sequence_of_records_unwinds_in_order` (5 batches, revert newest to oldest, end equals start), `save_load_roundtrip_preserves_summary`, `ops_deserialize_from_documented_json` (parse the JSON examples that Task 11 puts in tool descriptions; keep them in `tests/examples/*.json`).
- [ ] **Step 2:** Run `cargo test -p sprite-engine` and confirm failures.
- [ ] **Step 3:** Implement. `apply` clones the document (cheap after Task 5), applies ops in order to the clone, swaps it in, and builds the `UndoRecord` only if all succeed.
- [ ] **Step 4:** Run `cargo test -p sprite-engine`. Expected: pass.
- [ ] **Step 5:** Commit: `feat(engine): operation session with atomic batches and structural ops`.

### Task 7: Drawing operations

**Files:**
- Create: `crates/sprite-engine/src/apply/draw.rs`
- Modify: `crates/sprite-engine/src/ops.rs`
- Test: `crates/sprite-engine/tests/draw_tests.rs`

**Interfaces:**
- Produces `Op` variants, each with `target: Target` and optional `brush: BrushSpec { size: u8 /* 1..=64 */, shape: square | circle }`, `ink: InkSpec { simple | lock_alpha | shading { ramp: Vec<ColorRef>, direction: lighten | darken } }`, `symmetry: Option<SymmetrySpec { horizontal: bool, vertical: bool, axis_x: Option<f32>, axis_y: Option<f32> }>`, `tiled: Option<none|x|y|both>`:
  - `Pixels { points: Vec<[i32; 2]>, color: ColorRef }`
  - `PixelsGrid { x: i32, y: i32, rows: Vec<String>, legend: BTreeMap<char, ColorRef> }`: `.` and space skip; every other char must be in `legend` or the op fails with `invalid_input` naming the char and row.
  - `Line { from, to, color }`, `Rect { from, to, color, filled }`, `Ellipse { from, to, color, filled }`, `Polygon { points, color, filled }`, `Curve { from, to, control: Vec<[i32;2]> /* 1 or 2 */, color }`, `Fill { at, color, contiguous: bool, tolerance: u8, sample: layer | composite }`, `Gradient { from, to, colors: [ColorRef; 2], kind: linear | radial, dither: none | bayer2 | bayer4 | bayer8 | checker, selection_only: bool }`, `Erase { points | rect }`.
- Consumes: `Target`, `ColorRef`, `resolve_layer` from Task 6.

- [ ] **Step 1:** Write failing tests with exact expected pixels on small canvases: `pixels_grid_draws_legend_colors_and_skips_dots`, `pixels_grid_unknown_char_errors`, `line_bresenham_exact`, `filled_rect_exact`, `ellipse_matches_core_ellipse_points`, `fill_contiguous_respects_tolerance`, `fill_global_replaces_all_matches`, `gradient_bayer4_pattern_exact` (4x1 two-color gradient, assert the known Bayer threshold pattern), `shading_ink_steps_along_ramp`, `lock_alpha_only_touches_opaque`, `symmetry_mirrors_on_even_and_odd_widths`, `tiled_both_wraps_across_edges`, `indexed_mode_maps_hex_to_nearest_index` and `index_color_in_rgba_mode_uses_palette`, `drawing_on_group_layer_errors_incompatible`, `drawing_on_linked_cel_updates_all_links`.
- [ ] **Step 2:** Review Focus 2: `offcanvas_and_extreme_coordinates_clip_without_panic` (points `[-5,-5]`, `[w+3,h+3]`, `[i32::MAX, i32::MIN]`, a line from `[-1000,-1000]` to `[1000,1000]` on 16x16; assert no panic and only in-bounds pixels changed) and `tiled_mode_wraps_negative_coordinates` (`[-1, -1]` on 8x8 with tiled both lands at `(7, 7)`).
- [ ] **Step 3:** Run `cargo test -p sprite-engine --test draw_tests` and confirm failures.
- [ ] **Step 4:** Implement by delegating to `sprite_core::tools` (`bresenham_line`, `rect_points`, `ellipse_points`, `contour_polygon_points`, `quadratic_bezier_points` plus a cubic variant, `apply_stroke_points`, `apply_shape_points`, `apply_flood_fill`, `apply_gradient`). Clamp coordinates to `[-4096, 4096]` before any arithmetic. Lines longer than 8,192 points are rejected with `limit_exceeded`.
- [ ] **Step 5:** Run tests. Expected: pass.
- [ ] **Step 6:** Commit: `feat(engine): drawing operations with grid pixels, shapes, fill, gradient, inks`.

### Task 8: Selection, transform, effects, palette and sprite operations

**Files:**
- Create: `crates/sprite-engine/src/apply/{select,effects}.rs`
- Modify: `crates/sprite-engine/src/ops.rs`, `crates/sprite-engine/src/session.rs`
- Test: `crates/sprite-engine/tests/select_effects_tests.rs`

**Interfaces:**
- Produces `Op` variants:
  - Selection (session-held `SelectionMask`, cleared by `Deselect` and by structural ops that change size): `Select { shape: rect{x,y,w,h} | ellipse{x,y,w,h} | polygon{points} | color{target, at, tolerance, contiguous} | all, mode: replace | add | subtract | intersect }`, `Deselect`, `InvertSelection`, `GrowSelection { px }`, `ShrinkSelection { px }`.
  - Transform on the selection (or whole cel if none) of a `target`: `Move { target, dx, dy }`, `CopyTo { target, to: Target, dx, dy }`, `Flip { target, axis: horizontal | vertical }`, `Rotate { target, degrees: f32, algorithm: rotsprite | nearest }` (multiples of 90 are exact), `Scale { target, sx, sy }`, `Clear { target }`.
  - Effects with optional selection masking: `Outline { target, color, matrix: cross | square, place: outside | inside }`, `BrightnessContrast { target, brightness: i16, contrast: i16 }`, `Hsv { target, hue: f32, saturation: f32, value: f32 }`, `Invert`, `ReplaceColor { target, from, to, tolerance }`, `Convolve { target, preset: blur | sharpen | emboss | edge }`, `Despeckle`. Each effect accepts `frames: FrameSel` (`"all"`, list, or `{ tag }`) defaulting to the target frame.
  - Palette: `SetPalette { colors: Vec<ColorRef> | preset }`, `SetPaletteColor { index, color }`, `SortPalette { by: hue | luminance | saturation }`, `AddRamp { from, to, steps }`, `QuantizePalette { max_colors }`.
  - Sprite: `ResizeCanvas { width, height, anchor: AnchorSpec }`, `ScaleSprite { width, height }`, `SetColorMode { mode, dither }`, `AddSlice { name, bounds, center, pivot, frame }`, `RemoveSlice { name }`.

- [ ] **Step 1:** Write failing tests: `select_rect_then_fill_only_inside`, `select_add_subtract_intersect`, `select_by_color_contiguous`, `move_selection_moves_pixels_and_clears_source`, `rotate_90_exact`, `rotsprite_45_keeps_single_pixel_lines` (no pixel with a color absent from the source), `flip_horizontal_exact`, `outline_outside_cross_exact` (3x3 dot on 7x7 gives the known plus-shaped outline), `effects_apply_to_all_frames_of_tag`, `replace_color_with_tolerance`, `quantize_limits_palette`, `set_color_mode_indexed_then_back_roundtrips_colors`, `resize_canvas_anchor_center_offsets_cels`, `structural_size_change_clears_selection`.
- [ ] **Step 2:** Run and confirm failures.
- [ ] **Step 3:** Implement via `sprite_core::selection`, `transform` (`FloatingSelection`), `fx::apply_fx`, `palette`, `Document::resize_*`, `set_color_mode`.
- [ ] **Step 4:** Run `cargo test -p sprite-engine`. Expected: pass.
- [ ] **Step 5:** Commit: `feat(engine): selection, transforms, effects, palette and sprite ops`.

### Task 9: Preview rendering and pixel reading

**Files:**
- Create: `crates/sprite-engine/src/{render,read}.rs`
- Modify: `crates/sprite-engine/src/session.rs`
- Test: `crates/sprite-engine/tests/render_read_tests.rs`

**Interfaces:**
- Produces:
  - `pub struct PreviewOptions { frames: FrameSel /* default active frame 0 */, layout: single | strip | grid, scale: Option<u8> /* 1..=16; default = largest integer so the longest side <= 512 */, grid: bool /* default true when scale >= 4 */, checkerboard: bool /* default true */, onion: Option<{ prev: u8, next: u8 }>, layers: Option<Vec<LayerRef>> /* isolate */, include_hidden: bool, frame_labels: bool /* 1px separators and frame numbers in grid layout, default true */ }`.
  - `Session::render(&self, &PreviewOptions) -> Result<RenderedImage { png: Vec<u8>, width: u32, height: u32, frames: Vec<usize> }, EngineError>`. Output capped at 2048x2048; scale is reduced to fit, and an explicit scale that cannot fit errors with `limit_exceeded`.
  - `pub struct ReadRequest { include: Vec<structure | palette | pixels>, pixels: Option<{ target: Target, region: Option<{x,y,w,h}>, composite: bool }> }`. Region max 64x64 (default whole sprite if it fits, else error asking for a region).
  - `ReadResult { summary: Option<SpriteSummary>, palette: Option<Vec<String /* #rrggbbaa */>>, pixels: Option<PixelGrid { x, y, rows: Vec<String>, legend: BTreeMap<char, String> }> }`. Grid uses `.` for fully transparent and assigns legend chars from `a-z A-Z 0-9` in first-seen order; if a region has more than 62 distinct colors the result uses `hex_rows: Vec<Vec<String>>` instead of `rows`.

- [ ] **Step 1:** Write failing tests: `read_grid_roundtrips_through_pixels_grid` (draw with `PixelsGrid`, read the same region, apply the read output as a new `PixelsGrid` on a blank layer, assert identical pixels), `read_over_62_colors_uses_hex_rows`, `read_region_over_64_errors`, `preview_default_scale_fits_512`, `preview_scale_8_is_exact_nearest_neighbor` (decode PNG, assert each 8x8 block equals the source pixel, ignoring grid lines), `preview_strip_of_tag_has_expected_width`, `preview_layer_isolation_hides_other_layers`, `preview_onion_tints_neighbors`, `preview_over_2048_errors_with_explicit_scale`.
- [ ] **Step 2:** Run and confirm failures.
- [ ] **Step 3:** Implement using `composite_frame` and `encode_png_canvas`. Grid lines are drawn 1px at cell boundaries in a mid-gray at 40% alpha.
- [ ] **Step 4:** Run tests. Expected: pass.
- [ ] **Step 5:** Commit: `feat(engine): preview rendering and grid pixel reading`.

### Task 10: Import, export, and sprite sheet parity with Aseprite

**Files:**
- Create: `crates/sprite-engine/src/export.rs`, `crates/sprite-core/tests/compat_sheet.rs`
- Modify: `crates/sprite-core/src/codecs/png_atlas.rs`, `crates/sprite-engine/src/session.rs`
- Test: `crates/sprite-engine/tests/import_export_tests.rs`

**Interfaces:**
- Produces:
  - `Session::import(bytes: &[u8], spec: &ImportSpec) -> Result<(Session, Vec<String>), EngineError>` where `ImportSpec { format: aseprite | png | gif | sheet { frame_width, frame_height, columns, rows, padding, spacing, max_frames } | auto, filename: String }`.
  - `Session::apply_palette_file(&mut self, bytes: &[u8], format: gpl | pal | hex) -> Result<ApplyResult, EngineError>`: replaces the palette as one undo step. The service layer calls it when `import_file` is given `format: palette_gpl | palette_pal | palette_hex` together with an existing `sprite_id`.
  - `pub struct ExportOptions { format: aseprite | png | gif | sheet | svg, frames: FrameSel, layers: Option<Vec<LayerRef>>, scale: u8 /* 1..=16, default 1 */, sheet: Option<SheetOptions>, filename: Option<String> }`; `SheetOptions { layout: horizontal | vertical | rows { columns } | columns { rows } | packed, border_padding, shape_padding, inner_padding, trim, extrude, json: hash | array, split_layers, split_tags, filename_format: Option<String> /* default "{title} {frame}.{extension}" as in Aseprite */ }`.
  - `Session::export(&self, &ExportOptions) -> Result<Vec<ExportFile { name: String, mime: String, bytes: Vec<u8> }>, EngineError>`. PNG with multiple frames and no sheet returns one file per frame named `{title}{frame}.png`; sheet returns the PNG and `.json`.

- [ ] **Step 1:** Write `compat_sheet.rs` (local-only): for each fixture with 2 or more frames and each layout in horizontal, vertical, rows (columns 2), columns (rows 2), with and without trim, border padding 1, shape padding 1, extrude, split tags, and both JSON formats, run `aseprite -b <file> --sheet out.png --data out.json --sheet-type <type> --format json-hash|json-array [...]`, run our export with matching options, and assert identical PNG pixels and JSON equal after parsing (ignore `meta.app` and `meta.version`). For `packed`, assert our frames do not overlap, rects lie inside the sheet, every frame appears once, and the JSON parses with the same key structure as Aseprite's.
- [ ] **Step 2:** Write engine tests: `export_aseprite_reimports_equal`, `export_gif_preserves_frame_delays`, `export_png_scale_4`, `export_svg_has_crisp_edges_attribute`, `import_png_creates_single_frame`, `import_sheet_grid_creates_frames`, `import_gif_reads_delays`, `import_aseprite_returns_warnings`, `import_over_caps_errors_limit_exceeded`.
- [ ] **Step 3:** Run both and confirm failures.
- [ ] **Step 4:** Implement, changing `export_spritesheet` and its JSON writer until `compat_sheet` passes.
- [ ] **Step 5:** Run `cargo test --workspace` and all compat suites. Expected: pass.
- [ ] **Step 6:** Commit: `feat(engine): import/export with Aseprite-identical sprite sheets`.

### Task 11: JSON Schema and tool examples

**Files:**
- Create: `crates/sprite-engine/src/schema.rs`, `crates/sprite-engine/src/bin/gen_schema.rs`, `schema/engine.schema.json`, `crates/sprite-engine/tests/examples/*.json`
- Test: `crates/sprite-engine/tests/schema_tests.rs`

**Interfaces:**
- Produces: `schema/engine.schema.json` with top-level `definitions` for `Op`, `CreateSpec`, `ImportSpec`, `PreviewOptions`, `ReadRequest`, `ExportOptions`, `EngineError`, `SpriteSummary`, generated by `cargo run -p sprite-engine --bin gen_schema > schema/engine.schema.json`. Every `Op` variant and field has a doc comment, which becomes its schema `description`.

- [ ] **Step 1:** Write failing tests: `committed_schema_is_current` (generated output equals the committed file byte for byte), `every_op_variant_has_description`, `every_example_validates_and_deserializes` (each JSON in `tests/examples/` deserializes into its type). Write example files: `create_32x32.json`, `walk_cycle_ops.json` (layers, 4 frames, `PixelsGrid` per frame, tag `walk`), `select_and_outline.json`, `export_sheet.json`, `preview_tag_strip.json`.
- [ ] **Step 2:** Run, confirm failures, implement `schemars` derives and the generator, regenerate, run again. Expected: pass.
- [ ] **Step 3:** Commit: `feat(engine): generated JSON Schema and documented op examples`.

### Task 12: WASM bindings and Worker engine loader

**Files:**
- Create: `crates/sprite-engine/src/wasm.rs`, `src/worker/engine.ts`, `src/worker/test/engine.test.ts`
- Modify: `.gitignore` (ignore `src/worker/pkg/`), `package.json` (`pretest` and `predeploy` run `build:wasm`)

**Interfaces:**
- Produces (Rust, wasm32 only): `#[wasm_bindgen] pub struct WasmSession` with `create(spec_json: &str) -> Result<WasmSession, JsValue>`, `load(bytes: &[u8])`, `import(bytes: &[u8], spec_json: &str) -> Result<WasmImport /* session + warnings_json */, JsValue>`, `apply(&mut self, ops_json: &str, label: Option<String>) -> Result<String, JsValue>`, `undo() -> String`, `redo() -> String`, `render(opts_json: &str) -> Result<js_sys::Uint8Array /* png */, JsValue>`, `read(req_json: &str) -> Result<String, JsValue>`, `export(opts_json: &str) -> Result<js_sys::Array /* [{name, mime, bytes}] */, JsValue>`, `save() -> Result<Uint8Array, JsValue>`, `summary() -> String`. Errors are `JsValue` strings of serialized `EngineError`.
- Produces (TS, `engine.ts`): `initEngine(): void` (calls `initSync({ module })` with `import wasmModule from "./pkg/sprite_engine_bg.wasm"`), `class EngineError extends Error { code; opIndex?; details? }`, `parseEngineError(e: unknown): EngineError`, re-export `WasmSession`.

- [ ] **Step 1:** Write `engine.test.ts`: create a 16x16 sprite, apply a `PixelsGrid` op, `render` returns bytes starting with the PNG signature, `save` then `load` returns an equal summary, and an invalid op raises `EngineError` with `code === "invalid_input"`.
- [ ] **Step 2:** Run `npm test` and confirm failure, implement, run again. Expected: pass. Also confirm `cargo test --workspace` still passes on the host target.
- [ ] **Step 3:** Commit: `feat(wasm): WasmSession bindings and Worker engine loader`.

### Task 13: `SpriteSession` and `KeyIndex` Durable Objects

**Files:**
- Create: `src/worker/sprite-session.ts`, `src/worker/key-index.ts`, `src/worker/test/sprite-session.test.ts`
- Modify: `src/worker/index.ts` (export the classes)

**Interfaces:**
- Consumes: `WasmSession`, `parseEngineError` (Task 12).
- Produces (RPC methods on `SpriteSession extends DurableObject`, named `${keyId}:${spriteId}`):
  - `create(keyId: string, spriteId: string, spec: CreateSpec): Promise<SpriteSummary>`, `importFile(keyId, spriteId, bytes: Uint8Array, spec: ImportSpec): Promise<{ summary; warnings: string[] }>`, `apply(ops: Op[], label?: string, preview?: PreviewOptions): Promise<{ result: ApplyResult; preview?: { png: Uint8Array; width; height } }>`, `undo(): Promise<{ undone: boolean; reason?: "history_empty"; label?: string; summary }>`, `redo()` (same shape, reason `"nothing_to_redo"`), `history(): Promise<{ labels: string[]; cursor: number }>`, `render(opts)`, `read(req)`, `exportFiles(opts): Promise<ExportFile[]>`, `summary()`, `destroy(): Promise<void>`.
  - Storage: SQLite tables `meta(key TEXT PRIMARY KEY, value TEXT)` (`key_id`, `sprite_id`, `name`, `created_at`, `last_used_at`) and `doc_chunks(seq INTEGER PRIMARY KEY, data BLOB)` holding `save()` bytes split into 1 MB chunks, and `history(seq INTEGER PRIMARY KEY, label TEXT, undo BLOB, redo BLOB)` plus a `cursor` value in `meta`. After each mutating call, one `transactionSync` rewrites the document chunks, deletes history rows above the cursor (a new edit discards redo), inserts the new undo record, and trims to the newest 100 rows. `undo` reverts the record at the cursor, stores its inverse in that row's `redo` column, and moves the cursor down, all in one transaction with the document rewrite; `redo` does the reverse. Records above 1 MB are chunked the same way as the document or stored as one blob if the SQLite row limit allows (builder's choice, tested). The WASM session is created lazily from storage on first call after eviction.
  - Retention: every call sets `last_used_at` and `storage.setAlarm(now + 30 days)`. `alarm()` deletes all storage and calls `KeyIndex.remove(spriteId)` if idle at least 30 days.
  - Calls on a sprite that was never created or was deleted throw the TypeScript `EngineError` with code `sprite_not_found` (a Worker-level code, not part of the Rust `ErrorCode`).
- Produces (`KeyIndex extends DurableObject`, named by `keyId`): `add(entry: SpriteListEntry)`, `touch(spriteId, summary)`, `remove(spriteId)`, `list(): SpriteListEntry[]` where `SpriteListEntry { sprite_id, name, width, height, frames, layers, created_at, last_used_at }`.

- [ ] **Step 1:** Write failing tests in `sprite-session.test.ts` (use `runInDurableObject` and `runDurableObjectAlarm` from `cloudflare:test`): `create_apply_summary`, `state_survives_eviction` (Review Focus 5: apply ops, drop the in-memory session by constructing a fresh instance over the same storage, assert summary and rendered PNG unchanged, then `undo()` twice after eviction and assert the document equals the state before the last two batches, and `redo()` restores it), `undo_on_fresh_sprite_reports_history_empty`, `new_edit_after_undo_discards_redo`, `history_trims_to_100`, `concurrent_applies_both_persist` (Review Focus 4: `Promise.all` of two `apply` calls that each add a distinct layer, then reload from storage and assert both layers exist), `large_doc_chunks_roundtrip` (1024x1024, 8 frames of noise, assert more than one chunk row and exact reload), `alarm_deletes_idle_sprite_and_index_entry`, `unknown_sprite_errors_sprite_not_found`.
- [ ] **Step 2:** Run `npm test` and confirm failures.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `npm test`. Expected: pass.
- [ ] **Step 5:** Commit: `feat(worker): SpriteSession and KeyIndex Durable Objects with persistence and retention`.

### Task 14: Auth, shared service layer, files, and HTTP API

**Files:**
- Create: `src/worker/auth.ts`, `src/worker/files.ts`, `src/worker/service.ts`, `src/worker/http.ts`, `src/worker/schema.ts`, `src/worker/test/http.test.ts`, `src/worker/test/auth.test.ts`
- Modify: `src/worker/index.ts`, `wrangler.jsonc` (document secrets `API_KEYS`, `FILE_URL_SECRET`), `README.md`

**Interfaces:**
- Produces:
  - `auth.ts`: `apiKeyAuth(): MiddlewareHandler` reading `Authorization: Bearer <token>`, hashing with SHA-256, and matching against `env.API_KEYS` (JSON `{ "<key_id>": "<sha256 hex>" }`) with a constant-time comparison. Sets `c.var.keyId`. Missing or invalid gives 401 `{ code: "unauthorized" }`. Script `scripts/new-api-key.ts` prints a new `sk_` + 32 random bytes base64url token and its hash.
  - `files.ts`: `putUpload(env, keyId, bytes): Promise<string /* upload_id */>` at `uploads/<keyId>/<uploadId>` (max 25 MB, else 413 `limit_exceeded`); `takeUpload(env, keyId, uploadId): Promise<Uint8Array>` (a key cannot read another key's upload); `putExport(env, keyId, spriteId, files: ExportFile[]): Promise<ExportedFile[] /* { name, mime, size, url, expires_at } */>` at `exports/<keyId>/<spriteId>/<exportId>/<name>`; `signFileUrl(env, path, expiresAt)` and `verifyFileToken(env, token)` using HMAC-SHA256 over `path|expires_at` with `FILE_URL_SECRET`. Exports expire 7 days after creation; configure R2 lifecycle rules for `exports/` (7 days) and `uploads/` (1 day) in the README deploy steps.
  - `service.ts`: `createSprite(env, keyId, spec)`, `importSprite(env, keyId, { upload_id? , data_base64?, spec, sprite_id? })` (base64 over 256 KB decoded gives `limit_exceeded`), `applyOps(env, keyId, spriteId, { ops, label?, preview? })`, `undo`, `redo`, `preview`, `read`, `exportSprite` (returns `ExportedFile[]`), `listSprites`, `deleteSprite`. Sprite ids are `spr_` + 16 random bytes base64url. All inputs validated with zod schemas from `schema.ts`, which converts `schema/engine.schema.json` definitions (use `zod` from JSON Schema via a small converter, or hand-written zod that a test checks against the JSON Schema; builder's choice).
  - `http.ts` routes under `/v1` (all behind auth except `GET /v1/files/:token`): `POST /sprites`, `GET /sprites`, `DELETE /sprites/:id`, `POST /sprites/:id/ops`, `POST /sprites/:id/undo`, `POST /sprites/:id/redo`, `POST /sprites/:id/preview` (returns `image/png`), `POST /sprites/:id/read`, `POST /sprites/:id/export`, `POST /uploads` (raw body), `POST /sprites/import`, `GET /files/:token`. Engine errors map to HTTP 400 (422 for `invalid_input`, 404 for `sprite_not_found`, 413 for `limit_exceeded`) with the `EngineError` JSON body.

- [ ] **Step 1:** Write failing tests: `auth.test.ts`: `missing_token_401`, `wrong_token_401`, `valid_token_sets_key_id`, `key_isolation` (key A creates a sprite, key B gets 404 on it and does not see it in `GET /v1/sprites`). `http.test.ts`: `create_ops_preview_export_download` (full flow, download URL returns the same bytes), `expired_file_token_403`, `tampered_file_token_403`, `upload_then_import_aseprite_fixture`, `inline_base64_over_256kb_413`, `upload_over_25mb_413`, `invalid_op_422_with_op_index`, `delete_removes_from_list`.
- [ ] **Step 2:** Run `npm test` and confirm failures.
- [ ] **Step 3:** Implement. Health route stays unauthenticated.
- [ ] **Step 4:** Run `npm test` and `npm run typecheck`. Expected: pass.
- [ ] **Step 5:** Commit: `feat(worker): API key auth, R2 files, shared service, and /v1 HTTP API`.

### Task 15: MCP server

**Files:**
- Create: `src/worker/mcp.ts`, `src/worker/test/mcp.test.ts`
- Modify: `src/worker/index.ts` (mount at `/mcp` behind `apiKeyAuth`)

**Interfaces:**
- Consumes: `service.ts` functions (Task 14), schemas (Task 11).
- Produces: a stateless streamable HTTP MCP endpoint built with `createMcpHandler` from `agents/mcp` around an `McpServer` from `@modelcontextprotocol/sdk` (server name `sprite-engine`). If `createMcpHandler` cannot pass the authenticated `keyId` into tool handlers, use `WebStandardStreamableHTTPServerTransport` from the SDK directly in a Hono route instead. Tools: `create_sprite`, `import_file` (`upload_id` or `data_base64`), `apply_ops` (`sprite_id`, `ops`, `label?`, `preview?`), `render_preview`, `read_sprite`, `undo`, `redo`, `export` (returns download URLs as text plus `resource_link` items), `list_sprites`, `delete_sprite`.
  - Previews are returned as MCP `image` content (`mimeType: "image/png"`, base64) followed by a short `text` summary.
  - Engine errors are returned as tool results with `isError: true` and the `EngineError` JSON as text, so the model can read and recover.
  - Each tool description is at most about 15 lines and includes one inline JSON example taken from `crates/sprite-engine/tests/examples/`. The `apply_ops` description lists every op name grouped by family with one line each.

- [ ] **Step 1:** Write failing tests in `mcp.test.ts` that post raw JSON-RPC to `/mcp` with a valid bearer token: `initialize_and_list_tools` (exactly the 10 tool names), `apply_ops_with_preview_returns_image_content`, `engine_error_is_tool_error_not_protocol_error`, `unauthenticated_mcp_401`, and the success-criteria test `scripted_walk_cycle_session`: create 32x32, apply `walk_cycle_ops.json`, render the `walk` tag as a strip (assert width `4 * 32 * scale`), read back frame 2 pixels, export `.aseprite` and a horizontal sheet with hash JSON, download both, and assert the `.aseprite` decodes (through `WasmSession.import`) to 4 frames with tag `walk` and the JSON has 4 frames and `meta.frameTags[0].name === "walk"`.
- [ ] **Step 2:** Run `npm test` and confirm failures.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `npm test`. Expected: pass.
- [ ] **Step 5:** Commit: `feat(mcp): MCP tools for sprite creation, drawing, preview, and export`.

### Task 16: Documentation, deploy dry run, and real-model acceptance

**Files:**
- Modify: `README.md`
- Create: `docs/superpowers/acceptance/2026-11-25-walk-cycle.md` (results of the manual run)

- [ ] **Step 1:** Rewrite `README.md`: what the service is, local dev (`npm run dev`, setting `API_KEYS` and `FILE_URL_SECRET` in `.dev.vars`), creating keys with `scripts/new-api-key.ts`, connecting Claude Code to the MCP server (`claude mcp add --transport http sprite-engine <url>/mcp --header "Authorization: Bearer <token>"`), running the compat suites locally, deploy steps (create R2 bucket, lifecycle rules, secrets, `npm run deploy` from a clean `main`).
- [ ] **Step 2:** Local-mode check: add `scripts/local-smoke.sh`, which starts `npx wrangler dev --local --port 8799` in a subshell with `env -i` (only `PATH`, `HOME`, and `WRANGLER_SEND_METRICS=false`), records its PID, waits for `/api/health`, runs the scripted walk-cycle MCP session (reuse the JSON-RPC sequence from `mcp.test.ts`, extracted to `scripts/walk-cycle.ts`) against `http://127.0.0.1:8799/mcp` with a key from `.dev.vars.example`, and stops the server by its recorded PID only. Add `npm run smoke:local`. Confirm no request leaves localhost (no Cloudflare credentials are present, so any remote call fails the run). Document in the README that local mode needs only Node and the repo.
- [ ] **Step 3:** Verify: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, all three compat suites with Aseprite present, `npm run smoke:local`, `npm run typecheck`, `npm test`, `npx wrangler deploy --dry-run`, and `grep -r "sprite_engine_bg.wasm" ` confirms no route serves it. All pass.
- [ ] **Step 4:** Manual acceptance: run `npm run dev`, connect Claude Code to the local MCP endpoint, and ask it to draw a 32x32 knight with a 4-frame walk cycle tagged `walk` and export `.aseprite` plus a sprite sheet. Open the `.aseprite` in real Aseprite and compare with our preview by eye. Record the prompt, tool call count, any tool misuse, and screenshots in the acceptance file. File follow-up issues in the acceptance file for any tool description that confused the model.
- [ ] **Step 5:** Commit: `docs: README, local smoke test, and walk-cycle acceptance run`.
