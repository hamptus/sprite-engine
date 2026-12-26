# Sprite Engine

A headless pixel-art and sprite-animation engine for AI agents, run as a local MCP server. Agents create sprites, draw with explicit operations, look at rendered previews, undo, and export files that open in Aseprite and in game-engine pipelines. Every sprite is a real `.aseprite` file on your disk.

The engine is Rust: `crates/sprite-core` and `crates/sprite-engine` do the work, and `crates/sprite-mcp` is a stdio MCP server that runs them in-process. It needs no account, API key, network, or Node. The engine does not call any model; you bring your own MCP client.

## Install

Requires a Rust toolchain.

```bash
cargo install --path crates/sprite-mcp
```

Register it with Claude Code (any MCP client that speaks stdio works the same way):

```bash
claude mcp add sprite-local -- sprite-mcp --dir ~/sprites
```

Options:

- `--dir <path>` (or `SPRITE_ENGINE_DIR`, default `./sprites`): the folder that holds the `.aseprite` files and the server's state.
- `--exports <path>` (or `SPRITE_ENGINE_EXPORTS`, default `<dir>/exports`): where exported files are written.

`import_file` takes a local `path`, and opening an existing `.aseprite` file edits it in place. Edits made to a file in Aseprite are picked up on the next call as an undo step. Sprites survive a server restart; the undo history does not.

## Tools

`create_sprite`, `import_file`, `apply_ops`, `render_preview`, `read_sprite`, `inspect_reference`, `describe`, `undo`, `redo`, `export`, `list_sprites`, `delete_sprite`. Every tool except `create_sprite`, `import_file`, and `list_sprites` takes the `sprite_id` they return.

`apply_ops` runs a batch of operations as one undo step and can return a preview in the same call. Previews come back as `image/png` content. Exports (`aseprite`, `png`, `gif`, `sheet`, `svg`) are written to the exports folder and returned as local paths. Engine errors are tool results with `isError: true` whose text is the error JSON (`code`, `message`, `op_index`, `details`), so the model can read and fix them.

What the tools do to help a model draw well:

- `apply_ops` lists every operation with its fields, enum values, and object shapes, generated from the schema, and a wrong field is answered with the JSON it accepts.
- `describe` finds operations, tools, and recipes by plain words ("circle" finds `ellipse`).
- Operations with a `target` also take `layer` and `frame` directly, and `rect` and `ellipse` take `x`, `y`, `w`, `h` in place of `from` and `to`.
- A preview scale over 16, or one that would pass 2048 px, is reduced to the largest that fits, and the result says so.
- `create_sprite` can preview or export a blank sprite, with no operations.
- In a sprite sheet export, `json: false` writes only the image.
- Every edit reports what it changed (each cel, the pixel count, and the bounding box) and notes likely mistakes: colors outside the palette, a cel mostly overwritten, stray single pixels, a selection left active.
- A sprite has no palette until you choose one, so any color can be used. Give `create_sprite` a preset or your own colors and it returns the palette by index; indexed mode and `palette_lock` use `endesga-32` when none is given. `palette_lock` (or the `set_palette_lock` operation) snaps everything drawn to the nearest palette color, measured in OKLab; `snap_to_palette` recolors existing pixels.
- The `finish` operation shades every flat part into a rounded form and outlines it, on every frame, for fast drafts and small icons.
- Previews have two styles: `"inspect"` (pixel grid, checkerboard, and rulers labeled with sprite coordinates) and `"clean"` (flat background, no overlays, at most 4x) for judging the art.
- `read_sprite` with `include: ["lint"]` checks the rendered sprite for off-palette colors, near-duplicate colors, isolated pixels, and partly transparent pixels.
- `import_file` with a `sprite_id` adds a file, or another sprite (`from_sprite_id`), to an existing sprite as a new layer. Importing a `.gpl`, `.pal`, or `.hex` file with `spec.format` set to `palette_gpl`, `palette_pal`, or `palette_hex` and a `sprite_id` replaces that sprite's palette.
- Drawing operations take `target.frames` to repeat on several frames, `text` draws a built-in pixel font, `pixels_grid` has a `"replace"` mode that also erases, `gradient` refuses to cover existing pixels without `overwrite: true`, and `scale_sprite` has a `"dominant"` method that shrinks without inventing colors.

Request and result types are defined in `schema/engine.schema.json`, generated from the Rust types with `cargo run -p sprite-engine --bin gen_schema > schema/engine.schema.json`. A test fails when the committed file is stale.

## Limits

| Limit | Value |
| --- | --- |
| Width and height | 1 to 1024 px |
| Frames | 512 |
| Layers | 256 |
| Pixel data per sprite (RGBA bytes across all cels) | 32 MB |
| Undo steps per sprite | 100, oldest dropped first |
| Operations per `apply_ops` batch | 1000 |
| File import (`import_file.path`) | 25 MB |
| Inline `data_base64` import | 256 KB decoded |
| Export size (all files of one export) | 64 MB |

Errors that hit a limit are `limit_exceeded` and name the limit.

## Tests

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

`node scripts/bench-vs-aseprite.ts` (Node 22.18 or later) benchmarks a release build of `sprite-mcp`, over real MCP stdio, against the Aseprite CLI.

### Aseprite compatibility suites (local only)

Three suites compare our output against a locally installed Aseprite 1.3.x, which is a test reference only:

- `compat_read`: our render of each `.aseprite` file matches `aseprite -b <file> --save-as frame{frame}.png` pixel for pixel.
- `compat_write`: files we write, rendered by Aseprite, match our render, and tags, durations, layer names and slices survive.
- `compat_sheet`: our sprite sheet PNG and JSON match `aseprite -b --sheet --data` for the same options.

```bash
cargo test -p sprite-core --test compat_read --test compat_write --test compat_sheet
```

They find Aseprite at `$ASEPRITE`, then `aseprite` on the `PATH`, and skip (pass) when it is missing. Each Aseprite call is stopped after 60 seconds (`ASEPRITE_TIMEOUT_SECS` changes this) and the test fails naming the command. The fixtures in `crates/sprite-core/tests/fixtures` are committed. The suites also read a local corpus of real files in place (not committed) from `$SPRITE_COMPAT_CORPUS` when it is set, and skip it when it is unset or the directory is missing.

## Known deviations from Aseprite

- **Hue and Saturation blend modes:** on rare inputs one channel can differ from Aseprite by 1 (2 of 65,536 random color pairs for Hue and 37 of 65,536 for Saturation). All other blend modes match exactly, and every committed fixture and corpus file matches.
- **Packed sprite sheets:** the `packed` layout uses our own packing, so frame positions differ from Aseprite's. The output is valid (no overlaps, correct frame rectangles, JSON that Aseprite-format importers accept). The strip, rows and columns layouts match Aseprite exactly.
- **GIF export size check:** the size estimate made before encoding is conservative, so a GIF that would compress well can still be refused with `limit_exceeded` (for example, many frames at a large scale). Export fewer frames or a smaller scale.

## Layout

- `crates/sprite-core`: document model, layers, cels, tags, blend modes, tilemaps, drawing, selections, effects, and the `.aseprite`, PNG, GIF, SVG, sprite sheet and `.spritestudio` codecs.
- `crates/sprite-engine`: the operation schema, session, preview, read, lint and export logic.
- `crates/sprite-mcp`: the stdio MCP server, its tool definitions, and the on-disk sprite store.
- `schema/engine.schema.json`: JSON Schema for every request and result, generated from the Rust types.
- `scripts/bench-vs-aseprite.ts`: the speed benchmark against the Aseprite CLI.

## License

MIT. See [LICENSE](LICENSE).
