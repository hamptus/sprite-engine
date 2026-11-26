# Acceptance run: real model draws a walk cycle

Date: 2026-11-26. Branch `feat/agent-sprite-engine` at `ceb25c9` plus the Task 16 changes. Result: **pass**. The model built the sprite using only the MCP tools, reviewed previews, fixed a problem it saw, and exported both files. The `.aseprite` file rendered by real Aseprite matches our render pixel for pixel on all four frames.

## Setup

- Server: `wrangler dev --local --ip 127.0.0.1 --port 8798` started the same way as `scripts/local-smoke.sh` (empty environment with only `PATH`, `HOME`, `WRANGLER_SEND_METRICS=false`; secrets from `.dev.vars.example` via `--env-file`; state in a temporary directory). Port 8798 was used because 8799 was held by an unrelated process.
- Client: Claude Code 2.1.332, model `claude-opus-5-5`, run non-interactively with a temporary MCP config so no user Claude config was changed:

```bash
command claude -p --strict-mcp-config --mcp-config <tmp>/mcp.json \
  --allowedTools "mcp__sprite-engine__*" \
  --output-format stream-json --verbose "<prompt>"
```

with `mcp.json`:

```json
{"mcpServers":{"sprite-engine":{"type":"http","url":"http://127.0.0.1:8798/mcp","headers":{"Authorization":"Bearer sk_dev_local_only_not_a_secret"}}}}
```

## Prompt

> Using only the sprite-engine MCP tools, draw a 32x32 pixel-art knight with a 4-frame walk cycle. Put the frames in a tag named walk. Review previews of your work as you go and fix anything that looks wrong. When you are happy with it, export an .aseprite file and a horizontal sprite sheet with hash JSON, then print the sprite id and every download URL.

## Tool calls

10 MCP tool calls (9 succeeded, 1 tool error), plus 1 `ToolSearch` call that Claude Code uses to load deferred tool schemas. 12 turns, 161 seconds, about 15,400 output tokens.

| # | Tool | What it did | Result |
| --- | --- | --- | --- |
| 1 | `create_sprite` | `{ width: 32, height: 32, name: "knight" }` | ok, `spr_iFvx_WiMMZsjivDLbhPXug` |
| 2 | `apply_ops` | 8 ops: `rename_layer` (Layer 1 to `legs`), `add_layer` (`body`), `pixels_grid`, 3 `line`, `pixels`, `pixels_grid`; preview at scale 12 | ok, preview |
| 3 | `apply_ops` | 6 ops starting with `erase` to redraw the sword | **error** `invalid_input`: `Operation 0 (erase): unknown field 'h', expected 'from' or 'to'` |
| 4 | `apply_ops` | same edit with `rect: { from, to }`; 5 ops | ok, preview |
| 5 | `read_sprite` | pixels of `body`, region 16x8 around the hand | ok |
| 6 | `apply_ops` | 2 `pixels` ops so the glove grips the sword | ok, preview |
| 7 | `apply_ops` | 12 ops: 3 `add_frame` (copy), `set_frame_duration` 150 ms, 2 `move` (body bob on frames 1 and 3), 3 `clear`, 3 `pixels_grid` (legs per frame); strip preview of all frames | ok, preview |
| 8 | `apply_ops` | `add_tag` `walk` 0..3 forward; strip preview of the tag with onion skin | ok, preview |
| 9 | `export` | `format: "aseprite"` | ok, `knight.aseprite` 2743 bytes |
| 10 | `export` | `format: "sheet"`, `sheet: { layout: "horizontal", json: "hash" }` | ok, `knight.png` 4961 bytes, `knight.json` 1447 bytes |

The model never called `render_preview`; it reviewed every edit through the `preview` option of `apply_ops`, which is the intended pattern. It used `read_sprite` once to check exact pixels before a small fix. It did not use `undo`. The model's own summary said that the first preview showed the sword floating next to the hand, and that it moved the grip and guard so they connect to the glove (calls 3 to 6).

### Tool errors and misuse

- One error (call 3): the model wrote `erase`'s `rect` as `{ x, y, w, h }`. Op rectangles (`RectArea`) are `{ from: [x, y], to: [x, y] }` (inclusive corners), while `read_sprite`'s `pixels.region` is `{ x, y, w, h }` (`Bounds`). The error message named the expected fields and the model fixed it on the next call. No other misuse.

## Compatibility check

The three download links were fetched with `curl` (HTTP 200, `application/x-aseprite`, `image/png`, `application/json`). Then:

- `aseprite -b knight.aseprite --save-as f{frame}.png` (Aseprite 1.3.18) produced four 32x32 frames.
- `POST /v1/sprites/spr_iFvx_WiMMZsjivDLbhPXug/preview` with `{ frames: N, scale: 1, checkerboard: false }` produced our render of each frame.
- A small PNG decoder compared them pixel for pixel (fully transparent pixels compare equal regardless of color).

| Comparison | Result |
| --- | --- |
| Our frame 0..3 vs Aseprite's render of our `.aseprite` | 0 differing pixels in each (337, 333, 337, 333 opaque pixels) |
| Our frame N vs our exported sheet `knight.png` at x = 32N | 0 differing pixels |
| Our sheet `knight.png` vs `aseprite -b --sheet` of our `.aseprite` | 0 differing pixels (128x32) |
| Our `knight.json` vs `aseprite -b --data --format json-hash --list-tags --list-layers --list-slices` | equal apart from `meta.app`, `meta.version`, `meta.image` |

Aseprite also read back the `walk` tag (frames 0 to 3, forward), both layers (`legs`, `body`), and 150 ms durations on all four frames. By eye the knight reads clearly: steel great helm with a red plume, blue tabard, kite shield with a gold cross, sword angled forward, and alternating contact and passing leg poses with a 1 px body bob.

Files saved next to this note:

- `2026-11-25-walk-cycle-strip.png`: our strip preview of the `walk` tag at scale 4 with frame labels (`render_preview` options `{ frames: { tag: "walk" }, layout: "strip", scale: 4, grid: false, checkerboard: false }`).
- `2026-11-25-walk-cycle-aseprite-f0.png` to `-f3.png`: Aseprite's render of each frame of the exported `.aseprite` at scale 1.

![Strip preview](2026-11-25-walk-cycle-strip.png)

## Follow-ups

1. **Rectangle shapes are inconsistent and the signature hides them.** Op rectangles are `{ from, to }`, but `read_sprite` regions are `{ x, y, w, h }`, and the `apply_ops` signature line shows only `erase(target, rect?, ...)`. Either show the shape in the signature (for example `rect?: {from:[x,y], to:[x,y]}`) or accept both forms. This caused the only error in the run. **Resolved in the Task 16 follow-up:** `erase`'s `rect` now accepts both forms, and the signature reads `rect?: {x,y,w,h} | {from,to}`.
2. **Preview PNGs are poorly compressed.** The scale 4 strip (512x128) is 30 KB from our encoder and 1 KB after `oxipng`. Previews go to the model on every `apply_ops` call, so a higher deflate level or palette PNGs for small color counts would cut transport size. **Resolved:** previews are now written as indexed PNGs at the best deflate level when they have at most 256 colors (the walk-cycle strip at scale 4 went from 198,111 to 1,401 bytes); exports are unchanged.
3. **`wrangler dev` logs handled engine errors as uncaught.** The `invalid_input` from call 3 was returned to the model correctly, but the dev log printed `Uncaught EngineError` with a stack, because the error crosses the Durable Object RPC boundary as a throw. Returning errors as values from the Durable Object would keep logs clean.
4. **Sheet JSON `meta.app` says `SpriteStudio`**, the old project name. **Resolved:** it is now `sprite-engine` (the compat suite already ignores `meta.app`).
5. **Wrangler checks npm for updates** at startup (`update available` in the log). That request comes from the wrangler CLI, not the Worker, and its failure does not affect local mode, but a fully offline smoke run will print a warning.
