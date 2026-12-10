# sprite-engine open-source release: local MCP server and skill

Date: 2026-11-27. Status: draft for approval.

## Intent

Release sprite-engine as open source so anyone can give their AI agent a real pixel-art tool: Aseprite-compatible sprites with layers, frames, tags and undo, driven over MCP. Success, in the user's words, is "the open source version being released". The hosted Cloudflare version stays available, and may later get a small monthly fee, but billing is not part of this work.

People use their own model of choice. The engine does not call any model.

## Goals

1. One-line local setup: an npm package `sprite-engine` that an MCP client runs as `npx -y sprite-engine`. No Cloudflare account, no Rust toolchain, no network, Node 22 or newer.
2. Sprites are saved as real `.aseprite` files in a folder the user chooses (default `./sprites` relative to the working directory), so the art lands in their project as the agent works.
3. The same tools, names, schemas and error format as the hosted MCP server, from one shared tool layer, so local and hosted cannot drift.
4. A skill that teaches any agent a good pixel-art workflow with these tools, shipped as a Claude Code plugin (skill plus MCP config) and as plain Markdown other agents can load.
5. A public repository under the MIT license with a README that gets someone from zero to a drawn, exported sprite in a few minutes, plus example sprites made with it.

## Non-goals

- Billing, sign-up or self-serve keys for the hosted version.
- A web UI or editor.
- Any model calls inside the engine.
- New drawing operations or helpers (later work).
- Changing the hosted version's behavior, other than refactoring it onto the shared layer.

## Anti-goals

- A local install that downloads a large runtime, needs Rust, or needs a Cloudflare login.
- Local and hosted tools that behave differently for the same call.
- Losing a user's art: an `.aseprite` file must never be left half-written, and deleting a sprite must not silently delete files the user did not ask to delete.
- Publishing secrets: `api.key`, `.dev.vars` and any hashes or tokens must not be in the public history.

## Constraints

- Existing stack: Rust core (`crates/sprite-core`, `crates/sprite-engine` compiled to WASM with wasm-pack), TypeScript service and MCP layers in `src/worker`, Cloudflare Workers with a Durable Object per sprite (`SpriteSession`, undo history in its SQLite), a `KeyIndex` Durable Object per key for listing, R2 for uploads and exports, signed download URLs.
- Local runtime: Node 22+ only, using built-in `node:sqlite` for state and the same WASM build (wasm-pack target that loads in Node). No native addons.
- MCP over stdio locally (the standard for `npx` servers); the hosted server stays streamable HTTP.
- Writing rules: no em dashes, no emojis, no hard-wrapped paragraphs.
- Branches off `develop`; releases from a clean `main`.

## Approaches considered

1. **Node build with storage behind an interface (chosen).** The service and tool layers talk to a small storage interface. The Cloudflare build implements it with Durable Objects and R2 as today; a new Node build implements it with one SQLite file and the local file system. Small install, fast start, works offline. The cost is refactoring storage out of `SpriteSession` and `files.ts`.
2. **Bundle Cloudflare's local runtime (rejected).** `npx` would start the workerd simulator behind a stdio bridge. Almost no code changes, but a download of about 100 MB, slow start and an odd fit for an open-source tool.
3. **Path-based tools (rejected as a separate tool surface).** Tools take `.aseprite` paths instead of sprite ids. Fits coding agents, but makes local and hosted tools differ. Its best idea is kept: the local build saves every sprite as a real `.aseprite` file in the project folder while keeping sprite ids.

## Design

### Shared core

- The sprite logic in `SpriteSession` (apply ops, undo and redo with a history limit of 100, previews, reads, exports, imports) moves into a runtime-neutral `SpriteCore` that runs the WASM engine against a `SpriteStore` interface: load and save the document, append and trim undo records, read and write meta (name, revision, cursor, timestamps).
- The tool layer (`mcp.ts` tool list, schemas, descriptions, `callTool`, error format) becomes runtime-neutral and takes a `Runtime` object (sprite access, listing, uploads/imports, export writing) instead of `Env`.
- Where the runtimes genuinely differ, the `Runtime` supplies the variant (builder's call, settled after review): `import_file` gains a `path` source locally and keeps `upload_id` hosted, and `export` returns file paths locally and signed URLs hosted, each with matching description text. Every other tool's name, input schema and description is identical, and a test asserts that, plus identical behavior and error codes for the same calls.
- The Cloudflare build wires `Runtime` to the existing Durable Objects, KeyIndex and R2. Its HTTP API, auth, signed URLs and limits are unchanged, and its existing tests keep passing.

### Local build

- Entry point `bin/sprite-engine.js` (npm `bin`), MCP over stdio using the official MCP SDK.
- Options (flags with matching environment variables): `--dir <path>` (`SPRITE_ENGINE_DIR`, default `./sprites`), `--exports <path>` (default `<dir>/exports`).
- State: `<dir>/.sprite-engine/state.db` (node:sqlite) holds sprite meta and undo history. The current document of each sprite is also written to `<dir>/<name-or-id>.aseprite` after every successful change, atomically (write to a temporary file, then rename).
- Files the user names: `import_file` accepts a local file path (absolute or relative to the working directory) in addition to the hosted inline and upload forms. A sprite opened from an existing `.aseprite` path is edited in place and keeps saving to that same path, inside or outside `--dir` (the user's decision).
- Exports are written under the exports folder and returned as absolute file paths (no signed URLs).
- `list_sprites` lists the sprites in the state database; `delete_sprite` removes the sprite's state and history, and removes its `.aseprite` file only when sprite-engine created that file (never a file the user imported from elsewhere).
- Edits made outside the engine (builder's call, settled after review): the `.aseprite` file is the source of truth for the current picture. Before each tool call that touches a sprite, the local store compares the file's size and modification time (and a content hash when those changed) with what it last wrote. If the file changed, the engine reloads it as a new history step (so undo goes back to the engine's last version) and says so in the tool result. If the file was deleted, the call fails with `sprite_not_found` and a message naming the missing path.
- The writer keeps everything the engine does not edit: unknown chunks, slices and user data already round-trip (`crates/sprite-core`), so saving a file the engine opened does not drop data.
- No API keys locally: one implicit local key. Limits (sizes, frames, history) match the hosted version.
- One process per folder: the state database is opened with a lock so a second server on the same folder fails with a clear message instead of corrupting state.

### Skill and plugin

- `skills/pixel-art/SKILL.md`: a workflow for drawing with these tools (plan the palette and size, create the sprite, use layers for outline, base, shading and details, preview after each step and fix, add frames with copy for animation, tag animations, export). Short, concrete, with one worked example.
- A Claude Code plugin in the repo (`.claude-plugin/plugin.json`, the skill, and an MCP config that runs `npx -y sprite-engine`), installable from the GitHub repo as a plugin marketplace.
- The README explains how to use the skill text with other agents.

### Repository and release

- License MIT (`LICENSE`, `license` in package.json, `private` removed).
- README rewritten for outsiders: what it is, local setup for Claude Code and other MCP clients, the tools, the skill, examples, hosting it yourself on Cloudflare, and building from source.
- `examples/`: a few sprites drawn with it (`.aseprite` plus GIF).
- Whether to publish the existing git history (it includes the removed browser client and internal design docs) or start the public repository from a fresh history is decided with the user at release time.
- History check before making the repository public: confirm no secrets were ever committed (`api.key`, `.dev.vars`, tokens); if any were, publish from a fresh history instead.
- The npm package contains the built WASM and compiled JavaScript only, so installing needs no toolchain.
- Making the GitHub repository public and publishing to npm are done by the user or with their explicit go-ahead at release time.

## Left to the builder

- Exact `SpriteStore` and `Runtime` method signatures and file layout of the refactor.
- How the WASM is loaded in Node (wasm-pack `nodejs` target or loading the `web` build with `fs`), as long as one build of the Rust code serves both.
- The bundling tool for the npm package.
- File naming when two sprites share a name (suffix with the sprite id).

## Success

On a clean machine with Node 22 and no Rust or Cloudflare account, adding `npx -y sprite-engine` to Claude Code's MCP config lets the agent create a 32x32 sprite, draw it on layers, add a 4-frame walk animation, undo and redo, and export GIF and sheet PNG; the `.aseprite` file appears in `./sprites` and opens in Aseprite; the hosted version's existing tests still pass; the repository is public under MIT with the skill installable as a Claude Code plugin.
