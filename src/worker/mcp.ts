// The MCP server: how AI agents use the sprite engine. Stateless streamable HTTP at `/mcp`: each POST gets a fresh server bound to the caller's key id, and the sprite ids are the only state between calls.
//
// The low-level SDK `Server` is used instead of `McpServer` because `McpServer` needs zod input schemas and would answer invalid arguments and thrown errors with its own text. Here the tool input schemas are the engine's own JSON Schema definitions, and every failure is a tool result (`isError: true`) whose text is the `EngineError` JSON, so the model can read it and fix its call.

import { Server } from '@modelcontextprotocol/sdk/server/index.js';
import { WebStandardStreamableHTTPServerTransport } from '@modelcontextprotocol/sdk/server/webStandardStreamableHttp.js';
import { CallToolRequestSchema, ErrorCode, ListToolsRequestSchema, McpError, type CallToolResult, type Tool } from '@modelcontextprotocol/sdk/types.js';
import { CfWorkerJsonSchemaValidator } from '@modelcontextprotocol/sdk/validation/cfworker';
import engineSchema from '../../schema/engine.schema.json';
import { EngineError } from './engine';
import { bytesToBase64 } from './encoding';
import { publicError } from './errors';
import type { ExportedFile } from './files';
import { MAX_JSON_BYTES } from './http';
import { MAX_LABEL_CHARS, MAX_OPS } from './schema';
import * as service from './service';
import type { EditReport, SpriteSummary } from './sprite-session';

export const SERVER_NAME = 'sprite-engine';
const SERVER_VERSION = '1.0.0';

export const TOOL_NAMES = ['create_sprite', 'import_file', 'apply_ops', 'render_preview', 'read_sprite', 'undo', 'redo', 'export', 'list_sprites', 'delete_sprite'] as const;
export type ToolName = (typeof TOOL_NAMES)[number];

/** Every operation, grouped for the `apply_ops` description. A test keeps this in step with the `Op` variants in `schema/engine.schema.json`. */
export const OP_FAMILIES: readonly (readonly [family: string, ops: readonly string[], hint: string])[] = [
  ['layers', ['add_layer', 'rename_layer', 'delete_layer', 'move_layer', 'set_layer', 'duplicate_layer', 'merge_down', 'flatten'], 'index 0 is the bottom layer; merge_down merges a layer into the one below'],
  ['frames and cels', ['add_frame', 'delete_frame', 'set_frame_duration', 'link_cels', 'unlink_cel', 'set_cel', 'clear_cel'], 'add_frame copy: true duplicates the previous frame; link_cels makes frames share one image'],
  ['tags and metadata', ['add_tag', 'remove_tag', 'set_user_data'], 'from and to are inclusive frame indexes'],
  ['drawing', ['pixels', 'pixels_grid', 'line', 'rect', 'ellipse', 'polygon', 'curve', 'fill', 'gradient', 'text', 'erase'], 'pixels_grid draws text rows through a legend (mode "replace" also erases under blank cells); filled fills rect, ellipse, and polygon; gradient fills the whole cel or the selection and refuses to cover existing pixels without overwrite: true; text draws a built-in pixel font (ASCII; "5x7" is 6 px per character and 9 px per line, "3x5" is 4 px per character and 6 px per line, capitals and digits only)'],
  ['selection', ['select', 'deselect', 'invert_selection', 'grow_selection', 'shrink_selection'], 'the color shape selects like a magic wand'],
  ['transforms', ['move', 'copy_to', 'flip', 'rotate', 'scale', 'clear'], 'act on the selection, or the whole cel when nothing is selected; with nothing selected, rotate and scale work on the drawn area and keep its center in place, so a part turns or resizes where it stands (scale with a selection keeps its top-left corner)'],
  ['effects', ['outline', 'brightness_contrast', 'hsv', 'invert', 'replace_color', 'convolve', 'despeckle', 'shade', 'finish'], 'touch opaque pixels only'],
  ['palette', ['set_palette', 'set_palette_color', 'sort_palette', 'add_ramp', 'quantize_palette', 'snap_to_palette', 'set_palette_lock'], 'presets endesga-32, pico-8, sweetie-16, db16, db32, gameboy, grayscale-16; add_ramp appends a blend between two colors and skips colors the palette already has; snap_to_palette recolors existing pixels to the nearest palette color; set_palette_lock snaps everything drawn from then on; with the lock on, set_palette, set_palette_color, and quantize_palette also recolor the existing art'],
  ['whole sprite', ['resize_canvas', 'scale_sprite', 'set_color_mode', 'add_slice', 'remove_slice'], 'scale_sprite method "dominant" shrinks without inventing colors; slices mark hitboxes and 9-slices'],
];

type JsonSchema = { [key: string]: unknown };
const definitions = (engineSchema as unknown as { definitions: Record<string, JsonSchema> }).definitions;

/** Op names in the schema, in schema order. */
export function schemaOpNames(): string[] {
  return ((definitions.Op as { oneOf: { properties: { op: { enum: string[] } } }[] }).oneOf ?? []).map((v) => v.properties.op.enum[0]);
}

/** Fields listed first in signatures, in this order; the rest follow in schema order. */
const FIELD_ORDER = ['target', 'layer', 'object', 'kind', 'name', 'frame', 'frames', 'x', 'y', 'w', 'h', 'size', 'shape', 'from', 'to', 'control', 'points', 'rect', 'at', 'rows', 'legend', 'color', 'colors', 'width', 'height'];

type OpVariant = { required?: string[]; properties: Record<string, JsonSchema> };

const SCALAR_FORMS = new Set(['int', 'num', 'str', 'bool', 'any']);

/** Definitions written as one word in signatures, because the tool description explains them once in prose. */
const FORM_ALIASES: Record<string, string> = { ColorRef: 'color', LayerRef: 'layer', FrameSel: 'frames' };
const ALIAS_FORMS = new Set(Object.values(FORM_ALIASES));

const fieldRank = (field: string) => (FIELD_ORDER.includes(field) ? FIELD_ORDER.indexOf(field) : FIELD_ORDER.length);
const isRange = (form: string) => /^-?\d+\.\.-?\d+$/.test(form);

/** The JSON a schema accepts, written compactly: `"square"|"round"`, `{size: 1..64, shape?: "square"|"round"}`, `[int, int]`. Objects nested deeper than one level are `{...}`. */
export function schemaForm(schema: unknown, depth = 0): string {
  if (typeof schema !== 'object' || schema === null) return 'any';
  let node = schema as JsonSchema;
  if (typeof node.$ref === 'string') {
    const name = node.$ref.replace('#/definitions/', '');
    if (FORM_ALIASES[name]) return FORM_ALIASES[name];
    node = definitions[name] ?? {};
  }
  if (Array.isArray(node.enum)) return node.enum.map((v) => JSON.stringify(v)).join('|');
  for (const key of ['oneOf', 'anyOf'] as const) {
    const alts = node[key];
    if (Array.isArray(alts)) {
      const forms = [...new Set(alts.filter((a) => (a as JsonSchema).type !== 'null').map((a) => schemaForm(a, depth)))];
      return forms.join(forms.every((f) => f.startsWith('"')) ? '|' : ' | ');
    }
  }
  if (Array.isArray(node.allOf) && node.allOf.length === 1) return schemaForm(node.allOf[0], depth);
  const type = Array.isArray(node.type) ? (node.type as string[]).find((t) => t !== 'null') : node.type;
  switch (type) {
    case 'integer':
    case 'number': {
      const { minimum, maximum } = node as { minimum?: number; maximum?: number };
      return typeof minimum === 'number' && typeof maximum === 'number' ? `${minimum}..${maximum}` : type === 'integer' ? 'int' : 'num';
    }
    case 'string':
      return 'str';
    case 'boolean':
      return 'bool';
    case 'array': {
      if (Array.isArray(node.items)) return `[${node.items.map((item) => schemaForm(item, depth + 1)).join(', ')}]`;
      if (!node.items) return '[...]';
      const item = schemaForm(node.items, depth + 1);
      // A fixed-length list, such as a point.
      const length = node.minItems === node.maxItems && typeof node.minItems === 'number' && node.minItems <= 4 ? node.minItems : 0;
      return length > 0 ? `[${Array(length).fill(item).join(', ')}]` : `[${item}, ...]`;
    }
    case 'object': {
      const props = node.properties as Record<string, JsonSchema> | undefined;
      if (!props) return typeof node.additionalProperties === 'object' ? `{<key>: ${schemaForm(node.additionalProperties, depth + 1)}}` : '{...}';
      if (depth >= 2) return '{...}';
      const required = new Set((node.required as string[] | undefined) ?? []);
      // Required fields first, then in the usual order. A plain value shows only its name.
      const keys = Object.keys(props).sort((a, b) => Number(required.has(b)) - Number(required.has(a)) || fieldRank(a) - fieldRank(b));
      return `{${keys
        .map((key) => {
          const form = schemaForm(props[key], depth + 1);
          const plain = SCALAR_FORMS.has(form) || ALIAS_FORMS.has(form) || form === '[int, int]';
          return `${key}${required.has(key) ? '' : '?'}${plain ? '' : `: ${form}`}`;
        })
        .join(', ')}}`;
    }
    default:
      return 'any';
  }
}

const opVariants = (): OpVariant[] => (definitions.Op as { oneOf: OpVariant[] }).oneOf ?? [];

/** The form of one field of one op, or undefined for plain values (a number, a string, a flag) and points, which need no explaining. */
function fieldForm(schema: JsonSchema): string | undefined {
  const form = schemaForm(schema);
  // A range is worth showing unless it is only the limit of the number type.
  if (isRange(form)) return /^(0|1|-32768)\.\.(65535|32767|4294967295)$/.test(form) ? undefined : form;
  if (SCALAR_FORMS.has(form) || ALIAS_FORMS.has(form) || form === '[int, int]' || form === '[[int, int], ...]' || form === '[color, ...]') return undefined;
  return form;
}

let sharedCache: Map<string, string> | undefined;

/** Fields that have the same non-obvious form in two or more ops, such as `brush` or `target`. They are explained once in the tool description instead of in every signature. */
export function sharedFieldForms(): Map<string, string> {
  if (sharedCache) return sharedCache;
  const seen = new Map<string, Map<string, number>>();
  for (const variant of opVariants()) {
    for (const [field, schema] of Object.entries(variant.properties)) {
      const form = field === 'op' ? undefined : fieldForm(schema);
      if (!form) continue;
      const forms = seen.get(field) ?? new Map<string, number>();
      forms.set(form, (forms.get(form) ?? 0) + 1);
      seen.set(field, forms);
    }
  }
  sharedCache = new Map();
  for (const [field, forms] of seen) {
    const [form, count] = [...forms.entries()].sort((a, b) => b[1] - a[1])[0];
    if (count >= 2) sharedCache.set(field, form);
  }
  return sharedCache;
}

/** A compact call signature for one op from its schema variant, such as `add_tag(name, from, to, color?, direction?: "forward"|"reverse"|"ping_pong"|"ping_pong_reverse", repeat?)`. Required fields are plain, optional ones end in `?`, and a field whose value is not a plain number, string, flag, or point shows its JSON form unless `sharedFieldForms` explains it. */
export function opSignature(name: string): string {
  const variant = opVariants().find((v) => (v.properties.op as { enum?: string[] } | undefined)?.enum?.[0] === name);
  if (!variant) return `${name}()`;
  const shared = sharedFieldForms();
  const rank = fieldRank;
  const fields = Object.keys(variant.properties).filter((f) => f !== 'op');
  const required = new Set(variant.required ?? []);
  const ordered = (list: string[]) => [...list].sort((a, b) => rank(a) - rank(b));
  const label = (field: string, mark: string) => {
    const form = fieldForm(variant.properties[field]);
    return form && shared.get(field) !== form ? `${field}${mark}: ${form}` : `${field}${mark}`;
  };
  const parts = [...ordered(fields.filter((f) => required.has(f))).map((f) => label(f, '')), ...ordered(fields.filter((f) => !required.has(f))).map((f) => label(f, '?'))];
  return `${name}(${parts.join(', ')})`;
}

/** The family lines for `apply_ops`, with each op's signature. An op the families do not list still appears, under "other", so the list cannot silently drift from the schema. */
function opFamilyLines(): string[] {
  const listed = new Set(OP_FAMILIES.flatMap(([, ops]) => ops));
  const lines = OP_FAMILIES.map(([family, ops, hint]) => `- ${family}: ${ops.map(opSignature).join(', ')}. ${/^\w+_/.test(hint) ? hint : hint[0].toUpperCase() + hint.slice(1)}.`);
  const other = schemaOpNames().filter((name) => !listed.has(name));
  if (other.length > 0) lines.push(`- other: ${other.map(opSignature).join(', ')}.`);
  return lines;
}

/** One line giving the form of every field `sharedFieldForms` lists. */
function sharedFormsLine(): string {
  return `Shared fields: ${[...sharedFieldForms()].map(([field, form]) => `${field}: ${form}`).join('; ')}.`;
}

/** Inlines every `#/definitions/...` reference. Sibling keys (such as a field's own `description` or `default`) win over the referenced definition's. */
function deref(node: unknown, stack: readonly string[] = []): unknown {
  if (Array.isArray(node)) return node.map((item) => deref(item, stack));
  if (node === null || typeof node !== 'object') return node;
  const record = node as JsonSchema;
  let base: JsonSchema = {};
  if (typeof record.$ref === 'string') {
    const name = record.$ref.replace('#/definitions/', '');
    if (stack.includes(name)) throw new Error(`Schema cycle through ${name}`);
    const target = definitions[name];
    if (!target) throw new Error(`Unknown schema definition ${name}`);
    base = deref(target, [...stack, name]) as JsonSchema;
  }
  const out: JsonSchema = {};
  for (const [key, value] of Object.entries(record)) if (key !== '$ref') out[key] = deref(value, stack);
  return { ...base, ...out };
}

const def = (name: string): JsonSchema => deref({ $ref: `#/definitions/${name}` }) as JsonSchema;

const SPRITE_ID_PROPERTY = { type: 'string', description: 'The sprite id ("spr_" followed by 22 characters) returned by create_sprite or import_file. list_sprites lists them.' };

/** An input schema of `sprite_id` plus the properties of an engine definition. */
function withSpriteId(name: string, extraRequired: string[] = []): Tool['inputSchema'] {
  const schema = def(name);
  return {
    type: 'object',
    properties: { sprite_id: SPRITE_ID_PROPERTY, ...(schema.properties as Record<string, object>) },
    required: ['sprite_id', ...extraRequired],
    additionalProperties: false,
  };
}

const ONLY_SPRITE_ID: Tool['inputSchema'] = { type: 'object', properties: { sprite_id: SPRITE_ID_PROPERTY }, required: ['sprite_id'], additionalProperties: false };

const lines = (...parts: string[]) => parts.join('\n');

/** Tool descriptions: what the model reads, cold, before its first call. */
const DESCRIPTIONS: Record<ToolName, () => string> = {
  create_sprite: () =>
    lines(
      'Creates a new sprite and returns its sprite_id, which every other tool takes. Start here, or with import_file to start from an existing file.',
      'The sprite starts with one frame (frame 0) and one image layer named "Layer 1".',
      'Fields: width and height (required, 1 to 1024 px), name, color_mode ("rgba" default, "indexed", "grayscale"), palette (a preset or a list of hex colors), palette_lock (true snaps everything drawn to the nearest palette color, so the sprite cannot drift off its palette), background (fills frame 0 of the bottom layer, which is renamed "Background").',
      'The result lists the palette colors by index. Pick a small palette and draw only with its colors: 16x16 to 64x64 px and 4 to 16 colors suit most game sprites.',
      'Palette presets: "endesga-32" (default), "pico-8", "sweetie-16", "db16", "db32", "gameboy", "grayscale-16".',
      'Colors everywhere are "#rgb", "#rrggbb", "#rrggbbaa", "transparent", or a palette entry {"index": n}.',
      'Gotcha: in indexed mode a transparent entry is put at index 0 when the first palette color is opaque, so every palette color shifts up by one ({"index": 1} is then the first color). Check transparent_index in the summary before using index colors, or use hex colors. An indexed sprite holds palette entries only: any other color becomes the nearest entry, and a partly transparent pixel becomes opaque or clear.',
      'Sprites belong to your API key and are deleted after 30 days without use.',
      'Example: {"width": 32, "height": 32, "color_mode": "rgba", "palette": "pico-8", "palette_lock": true, "background": "#1d2b53", "name": "hero"}',
    ),
  import_file: () =>
    lines(
      'Brings in a file: .aseprite or .ase, PNG, GIF, or a PNG sprite sheet cut into equal frames. Without sprite_id it creates a new sprite. With sprite_id it adds the file to that sprite as a new top layer (one undo step), flattened, placed by as_layer {"name", "frame", "x", "y"}. Returns the sprite_id, a summary, and warnings for data that could not be kept. Pass preview (true, or render_preview options) to also get a PNG of the result.',
      `Give exactly one source: data_base64 (the file in base64, at most ${service.MAX_INLINE_BYTES / 1024} KB decoded), upload_id for files up to 25 MB (POST the raw bytes, with a Content-Length header, to /v1/uploads on this server with the same bearer token; the JSON response holds upload_id), or from_sprite_id to copy another of your sprites into sprite_id as a layer (for reusing a character, prop, or tile across sprites).`,
      'spec.filename names the sprite (folders and extension are dropped). spec.format: "auto" (default, detected from the bytes), "aseprite", "png", "gif", or {"sheet": {"frame_width", "frame_height", "padding", "spacing", "columns", "rows", "max_frames"}}.',
      'A sheet is read left to right, then top to bottom. padding is the border around the whole sheet and spacing the gap between frames, both in pixels.',
      'Gotcha: a PNG imports as a single frame. To split a strip or grid into frames, use the sheet format.',
      'A source with several frames lands on as_layer.frame and the frames after it; frames that do not fit are left out and reported, so add frames first. Pixels outside the canvas are cut off.',
      'Palette files: spec.format "palette_gpl", "palette_pal", or "palette_hex" together with sprite_id replaces that sprite\'s palette as one undo step and adds no layer.',
      'Example: {"data_base64": "<base64 of coin.png>", "spec": {"format": {"sheet": {"frame_width": 8, "frame_height": 8, "padding": 2, "spacing": 1}}, "filename": "coin.png"}}',
    ),
  apply_ops: () =>
    lines(
      'Edits a sprite: applies a batch of operations as one undo step. The batch is atomic (if any operation fails, none apply) and runs in order, so later operations see the frames and layers earlier ones made.',
      'Each item is {"op": "<name>", ...fields}. Points are [x, y] from the top left (0, 0). A color is a hex string, "transparent", or {"index": n}. A layer is its id or exact name. frames is an index, a list, {"from", "to"}, {"tag"}, or "all". A target with "frames" in place of "frame" (default 0) repeats the operation on each of those frames.',
      'Operations by family, as op(fields): required fields are plain, optional ones end in ?, and a field that is not a plain number, string, flag, or point shows its JSON form:',
      ...opFamilyLines(),
      sharedFormsLine(),
      'Check your work: pass preview (true, or render_preview options such as {"frames": "all", "scale": 4}) to get a PNG of the result from the same call. Request one with every batch. The text result also says what changed (each cel, how many pixels, and their bounding box as [x, y, w, h]) and notes likely mistakes: colors outside the palette, a cel mostly overwritten, stray single pixels, a selection left active.',
      'Gotchas: drawing on a hidden or locked layer (or one inside a hidden or locked group) fails until set_layer makes it visible and unlocked. In pixels_grid, "." and space leave the pixel unchanged unless mode is "replace". In indexed mode palette indexes may be shifted by one (see transparent_index). While a selection exists, drawing, effects, and transforms only touch selected pixels; deselect when done.',
      `Errors are {"code", "message", "op_index", "details"}: op_index is the failing operation and the message names the field path and the accepted forms. Nothing was applied, so fix that operation and send the batch again. At most ${MAX_OPS} operations per batch.`,
      'Example: {"sprite_id": "spr_...", "ops": [{"op": "add_layer", "name": "sky", "index": 0}, {"op": "gradient", "target": {"layer": "sky"}, "from": [0, 0], "to": [0, 15], "colors": ["#1d2b53", "#7e2553"], "dither": "bayer4"}, {"op": "pixels_grid", "target": {"layer": "Layer 1"}, "x": 4, "y": 4, "rows": [".yyyy.", "yykyky", "yyyyyy", "ykyyky", ".ykky."], "legend": {"y": "#ffec27", "k": "#000000"}}, {"op": "line", "target": {"layer": "Layer 1"}, "from": [2, 12], "to": [11, 12], "color": "#000000", "brush": {"size": 2, "shape": "circle"}}], "label": "sky and face", "preview": {"scale": 8}}',
    ),
  render_preview: () =>
    lines(
      'Renders the sprite to a PNG you can look at: one frame, a strip, or a grid of frames, scaled up with nearest neighbor. Previews are how you check your work: after edits, to compare animation frames side by side, or to look at one layer. They are not stored.',
      'Two styles. "inspect" (default) is for editing: a pixel grid, a checkerboard behind transparency, and rulers along the top and left whose ticks give the sprite x and y of the pixel under them, so you can read coordinates off the image. "clean" is for judging the art as a viewer sees it: no grid or rulers, a flat background, each frame sized to about 256 px. Look at a clean preview before calling a sprite finished.',
      'Fields: frames (an index, a list, {"from", "to"}, {"tag": "walk"}, or "all"; default frame 0), layout ("single", "strip", "grid"; default single for one frame, grid for several), scale (1 to 16; default fits the image within 512 px), style, background (a hex color behind transparent pixels in place of the checkerboard), rulers (default on in "inspect"), grid (default on at scale 4 and up in "inspect"), checkerboard, frame_labels, layers (render only these), include_hidden, onion ({"prev": n, "next": n} faint neighboring frames).',
      'Returns the image, then a line with the frames shown, the image size, and a one-line sprite summary.',
      'Gotcha: rulers add a dark margin, and frame_labels (default true in strip and grid) add a band with each frame index above every frame and 1 px separators, so the image is larger than frames x width x scale. Set both to false for exact sizes.',
      'Example: {"sprite_id": "spr_...", "frames": {"tag": "bounce"}, "layout": "strip", "scale": 8, "style": "inspect", "rulers": true, "grid": true, "onion": {"prev": 1, "next": 0}, "frame_labels": true}',
    ),
  read_sprite: () =>
    lines(
      'Reads a sprite as data: its structure (size, color mode, frames, layers with ids and visible and locked flags, tags, selection), its palette, the pixels of one region, or its undo history.',
      'Use it to find layer ids and names before editing, to check the palette and transparent_index, or to get exact pixels. To judge how the sprite looks, render_preview is better.',
      'Fields: include (any of "structure", "palette", "pixels", "lint", "history"; default ["structure"]); pixels: {"target": {"layer", "frame"}, "region": {"x", "y", "w", "h"}, "composite"} where composite true reads the flattened frame instead of one layer.',
      '"history" returns the undo steps: {"labels" (oldest first, at most 100), "cursor" (how many are applied; labels[cursor - 1] is what undo would undo), "can_undo", "can_redo"}.',
      '"lint" checks the sprite as it renders and returns counts, examples, and advice: colors outside the palette, pairs of colors too close to tell apart, isolated single pixels, single-pixel bumps and notches on straight edges (jaggies), bands of color that line up exactly (banding), and partly transparent pixels. Run it before exporting.',
      'Regions are at most 64x64 px and default to the whole sprite when it is at most 64x64.',
      'Pixels come back as text rows plus a legend mapping each character to a color, with "." for transparent: the form pixels_grid accepts, so you can edit rows and draw them back with mode "replace" (in the default mode "." does not erase).',
      'Example: {"sprite_id": "spr_...", "include": ["structure", "palette", "pixels"], "pixels": {"target": {"layer": "Layer 1", "frame": 0}, "region": {"x": 4, "y": 4, "w": 6, "h": 5}, "composite": false}}',
    ),
  undo: () =>
    lines(
      'Undoes the newest step on a sprite: one apply_ops batch (or one palette import) per call, so a batch comes back as a whole.',
      'Use it to back out a batch that looked wrong in its preview instead of drawing over it, then send a corrected batch.',
      'Returns the label of the step undone, the sprite summary, and the palette as it is now. With nothing left to undo it says so; that is not an error.',
      'Redo with redo. Applying a new batch after undoing discards the steps that could have been redone.',
      'Example: {"sprite_id": "spr_..."}',
    ),
  redo: () =>
    lines(
      'Redoes the step most recently undone with undo, restoring that whole batch.',
      'Returns the label of the step redone, the sprite summary, and the palette as it is now. With nothing to redo it says so; that is not an error.',
      'Redo only works until the next apply_ops: a new batch discards the undone steps.',
      'Example: {"sprite_id": "spr_..."}',
    ),
  export: () =>
    lines(
      'Exports a sprite as files and returns their download links, as text and as resource links. Links need no token and expire after 7 days; anyone with a link can download its file.',
      'Formats: "aseprite" (the whole sprite; opens in Aseprite and imports back here), "png" (one PNG per frame), "gif" (one animation), "sheet" (a sprite sheet PNG plus JSON data identical to Aseprite --sheet --data), "svg" (one per frame).',
      'Fields: format (required), filename (base name without extension; default the sprite name), frames (an index, a list, {"from", "to"}, {"tag": "walk"}, or "all"), layers (render only these), scale (1 to 16), and sheet for the "sheet" format.',
      'sheet fields: layout ("horizontal" default, "vertical", {"rows": {"columns": n}}, {"columns": {"rows": n}}, "packed"), json ("hash" default, or "array"), border_padding, shape_padding, inner_padding, trim, extrude, split_layers, split_tags, filename_format.',
      'Gotcha: "aseprite" always holds every frame and layer at scale 1, so leave frames, layers, and scale out for it.',
      'Example: {"sprite_id": "spr_...", "format": "sheet", "frames": {"tag": "blink"}, "scale": 2, "sheet": {"layout": {"rows": {"columns": 2}}, "trim": true, "border_padding": 1, "shape_padding": 1, "json": "array", "filename_format": "{tag}_{frame}"}}',
    ),
  list_sprites: () =>
    lines(
      'Lists the sprites of your API key, most recently used first: sprite_id, name, width, height, frames, number of layers, created_at, and last_used_at.',
      'Use it to find a sprite_id from an earlier session, or to pick sprites to delete. Sprites unused for 30 days are deleted automatically.',
      'Example: {}',
    ),
  delete_sprite: () =>
    lines(
      'Permanently deletes a sprite and its undo history. This cannot be undone.',
      'Files already exported stay downloadable until their links expire. Export first if you want to keep the sprite.',
      'Example: {"sprite_id": "spr_..."}',
    ),
};

const INSTRUCTIONS = lines(
  'Sprite Engine makes pixel art sprites and animations, saved as real Aseprite files.',
  'Typical session: create_sprite (or import_file), then apply_ops in small batches with preview set so you see each result, read_sprite when you need layer ids or exact pixels, undo when a batch looks wrong, and export for download links (aseprite, png, gif, sheet, svg).',
  'Making good pixel art: choose a small palette first and draw only with its colors (palette_lock enforces this). Block in the silhouette as flat shapes with pixels_grid, check that it reads at 1x, then add shading. Use one light direction and two or three shades per material from a ramp (add_ramp), not gradients or blur. Put parts on separate layers (body, face, weapon, shadow) so they can be fixed and animated apart. Keep outlines one pixel wide and one consistent color choice. For animation, finish frame 0, copy it with add_frame copy: true, and change only what moves; compare frames in a strip or with onion.',
  'Before you finish: render_preview with style "clean", read_sprite with include ["lint"], and fix what they show.',
  'Every tool except create_sprite, import_file, and list_sprites takes the sprite_id they return. Errors are tool results with code, message, and op_index: fix the call and retry.',
);

let toolCache: Tool[] | undefined;

/** The tool list with descriptions and dereferenced input schemas, built once per isolate. */
export function tools(): Tool[] {
  if (toolCache) return toolCache;
  const preview = def('PreviewOptions');
  const importSpec = def('ImportSpec');
  const importFormat = (importSpec.properties as Record<string, JsonSchema>).format;
  const inputSchemas: Record<ToolName, Tool['inputSchema']> = {
    create_sprite: { ...(def('CreateSpec') as Tool['inputSchema']), type: 'object' },
    import_file: {
      type: 'object',
      properties: {
        data_base64: { type: 'string', description: `The file in standard or URL-safe base64, at most ${service.MAX_INLINE_BYTES} bytes once decoded.` },
        upload_id: { type: 'string', description: 'An upload id ("upl_...") from POST /v1/uploads, for files over 256 KB. Give this or data_base64, not both.' },
        spec: {
          ...importSpec,
          properties: {
            ...(importSpec.properties as Record<string, JsonSchema>),
            format: {
              description: `${String(importFormat.description)} Or "palette_gpl", "palette_pal", "palette_hex" with sprite_id to replace that sprite's palette.`,
              anyOf: [{ ...importFormat, description: undefined }, { type: 'string', enum: Object.keys(service.PALETTE_IMPORT_FORMATS) }],
            },
          },
        },
        from_sprite_id: { ...SPRITE_ID_PROPERTY, description: 'Another sprite of yours to copy into sprite_id as a new layer, in place of a file.' },
        sprite_id: { ...SPRITE_ID_PROPERTY, description: 'An existing sprite to add to: the source becomes a new top layer (or, with a palette format, replaces its palette). Omit to create a new sprite.' },
        as_layer: { ...def('PasteSpec'), description: 'With sprite_id: the new layer\'s name, the frame the source\'s first frame lands on, and the canvas x and y of its top-left corner. All optional.' },
        preview: {
          description: 'true for a default preview of the sprite after the import, or an object of render_preview options.',
          anyOf: [{ type: 'boolean' }, { type: 'object', properties: Object.fromEntries(Object.keys(preview.properties as object).map((key) => [key, {}])), additionalProperties: false }],
        },
      },
      additionalProperties: false,
    },
    apply_ops: {
      type: 'object',
      properties: {
        sprite_id: SPRITE_ID_PROPERTY,
        ops: { type: 'array', minItems: 1, maxItems: MAX_OPS, description: 'Operations, applied in order as one undo step. See the tool description for every op name.', items: { type: 'object' } },
        label: { type: 'string', maxLength: MAX_LABEL_CHARS, description: 'A name for this undo step, such as "draw sword".' },
        preview: {
          description: 'true for a default preview, or an object of render_preview options (frames, layout, scale, style, background, rulers, grid, checkerboard, frame_labels, layers, include_hidden, onion). Recommended on every batch.',
          anyOf: [{ type: 'boolean' }, { type: 'object', properties: Object.fromEntries(Object.keys(preview.properties as object).map((key) => [key, {}])), additionalProperties: false }],
        },
      },
      required: ['sprite_id', 'ops'],
      additionalProperties: false,
    },
    render_preview: withSpriteId('PreviewOptions'),
    read_sprite: withSpriteId('ReadRequest'),
    undo: ONLY_SPRITE_ID,
    redo: ONLY_SPRITE_ID,
    export: withSpriteId('ExportOptions', ['format']),
    list_sprites: { type: 'object', properties: {}, additionalProperties: false },
    delete_sprite: ONLY_SPRITE_ID,
  };
  const readOnly = new Set<ToolName>(['render_preview', 'read_sprite', 'list_sprites']);
  toolCache = TOOL_NAMES.map((name) => ({
    name,
    description: DESCRIPTIONS[name](),
    inputSchema: JSON.parse(JSON.stringify(inputSchemas[name])) as Tool['inputSchema'],
    annotations: { readOnlyHint: readOnly.has(name), destructiveHint: name === 'delete_sprite', openWorldHint: false },
  }));
  return toolCache;
}

/** What a tool call needs to reach the caller's sprites. */
export interface McpContext {
  env: Env;
  /** The authenticated key id. */
  keyId: string;
  /** The public origin of this service, for download links. */
  origin: string;
}

/** Handles one MCP HTTP request (already authenticated). */
export async function handleMcpRequest(request: Request, ctx: McpContext): Promise<Response> {
  const server = new Server(
    { name: SERVER_NAME, version: SERVER_VERSION },
    { capabilities: { tools: {} }, instructions: INSTRUCTIONS, jsonSchemaValidator: new CfWorkerJsonSchemaValidator() },
  );
  server.setRequestHandler(ListToolsRequestSchema, () => ({ tools: tools() }));
  server.setRequestHandler(CallToolRequestSchema, async (req) => {
    const name = req.params.name;
    if (!(TOOL_NAMES as readonly string[]).includes(name)) {
      throw new McpError(ErrorCode.InvalidParams, `Unknown tool "${name}". The tools are: ${TOOL_NAMES.join(', ')}.`);
    }
    return callTool(name as ToolName, req.params.arguments ?? {}, ctx);
  });
  const transport = new WebStandardStreamableHTTPServerTransport({ sessionIdGenerator: undefined, enableJsonResponse: true, maxRequestBodySize: MAX_JSON_BYTES });
  await server.connect(transport);
  try {
    return await transport.handleRequest(request);
  } finally {
    // JSON response mode: the response is complete by now.
    await server.close();
  }
}

/** Runs a tool. Every failure becomes a tool error whose text is the caller-safe `EngineError` JSON. */
export async function callTool(name: ToolName, args: unknown, ctx: McpContext): Promise<CallToolResult> {
  try {
    if (typeof args !== 'object' || args === null || Array.isArray(args)) throw new EngineError('invalid_input', 'Tool arguments must be a JSON object.');
    return await TOOLS[name](args as Record<string, unknown>, ctx);
  } catch (e) {
    const err = publicError(e, `mcp:${name}`);
    return { content: [{ type: 'text', text: JSON.stringify(err.toJSON()) }], isError: true };
  }
}

type Handler = (args: Record<string, unknown>, ctx: McpContext) => Promise<CallToolResult>;

const text = (...parts: (string | undefined)[]): CallToolResult => ({ content: [{ type: 'text', text: parts.filter((p) => p !== undefined).join('\n') }] });

const TOOLS: Record<ToolName, Handler> = {
  async create_sprite(args, { env, keyId }) {
    const { sprite_id, summary } = await service.createSprite(env, keyId, args);
    return text(`Created sprite ${sprite_id}.`, `Sprite: ${summaryLine(summary)}`, paletteLine(summary), 'Next: draw with apply_ops, with preview set to see the result.');
  },

  async import_file(args, { env, keyId }) {
    const { preview, ...input } = args;
    const result = await service.importSprite(env, keyId, input);
    const layer = result.pasted?.created.find((c) => c.kind === 'layer');
    const head = result.palette_replaced
      ? `Replaced the palette of sprite ${result.sprite_id} (one undo step).`
      : result.pasted
        ? `Added layer "${layer?.name ?? ''}" (id ${layer?.id ?? '?'}) to sprite ${result.sprite_id} (one undo step).`
        : `Imported as sprite ${result.sprite_id}.`;
    const warnings = result.warnings.length > 0 ? `Warnings: ${result.warnings.join(' ')}` : undefined;
    const lines = [head, `Sprite: ${summaryLine(result.summary)}`, ...(result.pasted ? reportLines(result.pasted.report) : []), result.pasted && !result.pasted.palette_changed ? undefined : paletteLine(result.summary), warnings];
    const content: CallToolResult['content'] = [];
    if (preview !== undefined && preview !== null && preview !== false) {
      // The import is done and saved, so a preview that fails is reported, not raised.
      try {
        const image = await service.preview(env, keyId, result.sprite_id, preview === true ? {} : preview);
        content.push({ type: 'image', data: bytesToBase64(image.png), mimeType: 'image/png' });
        lines.push(previewLine(image));
      } catch (e) {
        lines.push(`The import was applied, but the preview failed: ${JSON.stringify(publicError(e, 'mcp:import_file').toJSON())}`);
      }
    }
    content.push({ type: 'text', text: lines.filter((l) => l !== undefined).join('\n') });
    return { content };
  },

  async apply_ops(args, { env, keyId }) {
    const { sprite_id, ...input } = args;
    const outcome = await service.applyOps(env, keyId, spriteIdOf(sprite_id), input);
    const { applied, created, summary, report, palette_changed } = outcome.result;
    const label = typeof input.label === 'string' ? ` "${input.label}"` : '';
    const lines = [
      `Applied ${applied} operation${applied === 1 ? '' : 's'} as one undo step${label}.`,
      created.length > 0 ? `Created: ${JSON.stringify(created)}` : undefined,
      ...reportLines(report),
      `Sprite: ${summaryLine(summary)}`,
      palette_changed ? paletteLine(summary) : undefined,
    ];
    const content: CallToolResult['content'] = [];
    if (outcome.preview) {
      content.push({ type: 'image', data: bytesToBase64(outcome.preview.png), mimeType: 'image/png' });
      lines.push(previewLine(outcome.preview));
    } else if (outcome.preview_error) {
      lines.push(`The edit was applied, but the preview failed: ${JSON.stringify(outcome.preview_error)}`);
    } else {
      lines.push('No preview requested. Pass preview: true (or render_preview options) to see the result.');
    }
    content.push({ type: 'text', text: lines.filter((l) => l !== undefined).join('\n') });
    return { content };
  },

  async render_preview(args, { env, keyId }) {
    const { sprite_id, ...opts } = args;
    const id = spriteIdOf(sprite_id);
    const image = await service.preview(env, keyId, id, opts);
    return {
      content: [
        { type: 'image', data: bytesToBase64(image.png), mimeType: 'image/png' },
        { type: 'text', text: `${previewLine(image)}\nSprite: ${summaryLine(image.summary)}` },
      ],
    };
  },

  async read_sprite(args, { env, keyId }) {
    const { sprite_id, ...req } = args;
    return text(JSON.stringify(await service.read(env, keyId, spriteIdOf(sprite_id), req), null, 1));
  },

  async undo(args, { env, keyId }) {
    const outcome = await service.undo(env, keyId, spriteIdOf(args.sprite_id));
    const head = outcome.undone ? `Undid "${outcome.label ?? ''}".` : 'Nothing to undo.';
    return text(head, `Sprite: ${summaryLine(outcome.summary)}`, outcome.undone ? paletteLine(outcome.summary) : undefined);
  },

  async redo(args, { env, keyId }) {
    const outcome = await service.redo(env, keyId, spriteIdOf(args.sprite_id));
    const head = outcome.undone ? `Redid "${outcome.label ?? ''}".` : 'Nothing to redo.';
    return text(head, `Sprite: ${summaryLine(outcome.summary)}`, outcome.undone ? paletteLine(outcome.summary) : undefined);
  },

  async export(args, { env, keyId, origin }) {
    const { sprite_id, ...opts } = args;
    const files = await service.exportSprite(env, keyId, spriteIdOf(sprite_id), opts, origin);
    return {
      content: [
        { type: 'text', text: exportText(files) },
        ...files.map((f) => ({ type: 'resource_link' as const, uri: f.url, name: f.name, mimeType: f.mime, description: `${f.size} bytes, expires ${f.expires_at}` })),
      ],
    };
  },

  async list_sprites(_args, { env, keyId }) {
    return text(JSON.stringify({ sprites: await service.listSprites(env, keyId) }, null, 1));
  },

  async delete_sprite(args, { env, keyId }) {
    const id = spriteIdOf(args.sprite_id);
    await service.deleteSprite(env, keyId, id);
    return text(`Deleted sprite ${id}.`);
  },
};

function spriteIdOf(value: unknown): string {
  if (typeof value !== 'string' || value === '') {
    throw new EngineError('invalid_input', 'sprite_id is required: the id ("spr_...") returned by create_sprite or import_file. list_sprites lists them.');
  }
  return value;
}

function previewLine(image: { width: number; height: number; scale: number; frames: number[]; rulers?: boolean }): string {
  const frames = image.frames.length === 1 ? `frame ${image.frames[0]}` : `frames ${image.frames.join(', ')}`;
  const rulers = image.rulers ? ' The rulers on the top and left label sprite x and y.' : '';
  return `Preview: ${frames} as a ${image.width}x${image.height} PNG at scale ${image.scale}.${rulers}`;
}

/** The palette by index, such as `Palette: 0 #000000, 1 #1d2b53`. Long palettes are cut at 64 entries; read_sprite returns all of them. */
export function paletteLine(s: SpriteSummary): string {
  const shown = s.palette.slice(0, 64).map((color, i) => `${i} ${color}`);
  const more = s.palette.length > shown.length ? `, and ${s.palette.length - shown.length} more (read_sprite with include ["palette"] lists all)` : '';
  return `Palette${s.palette_lock && s.color_mode === 'rgba' ? ' (locked: drawing snaps to these)' : ''}: ${shown.join(', ')}${more}`;
}

/** What a batch changed, in lines: the changed cels with pixel counts and bounding boxes, the color count, and the engine's notes. */
export function reportLines(report: EditReport | undefined): string[] {
  if (!report) return [];
  const lines: string[] = [];
  if (report.changes.length === 0) {
    lines.push('Changed: no pixels.');
  } else {
    const cels = report.changes.map((c) => `${c.layer_name} frame ${c.frame}: ${c.pixels_changed} px${c.bounds ? ` in [${c.bounds.join(', ')}]` : ''}`);
    const more = report.more_changes ? `; and ${report.more_changes} more cels` : '';
    lines.push(`Changed: ${cels.join('; ')}${more}. Colors in those cels: ${report.colors}.`);
  }
  for (const note of report.notes ?? []) lines.push(`Note: ${note}`);
  return lines;
}

/** One line describing a sprite, such as `32x32 rgba, 4 frames, layers: shadow (id 0), hero (id 1, hidden), tags: walk 0-3 forward, palette 16 colors`. */
export function summaryLine(s: SpriteSummary): string {
  const layers = s.layers
    .map((l) => {
      const flags = [`id ${l.id}`, l.kind !== 'image' ? l.kind : '', l.visible ? '' : 'hidden', l.locked ? 'locked' : ''].filter(Boolean);
      return `${l.name} (${flags.join(', ')})`;
    })
    .join(', ');
  const tags = s.tags.length > 0 ? s.tags.map((t) => `${t.name} ${t.from}-${t.to} ${t.direction}`).join(', ') : 'none';
  const parts = [
    `${s.width}x${s.height} ${s.color_mode}`,
    `${s.frames} frame${s.frames === 1 ? '' : 's'}`,
    `layers: ${layers}`,
    `tags: ${tags}`,
    `palette ${s.palette_size} colors${s.transparent_index != null ? ` (transparent index ${s.transparent_index})` : ''}${s.palette_lock ? ', locked' : ''}`,
  ];
  if (s.selection) parts.push(`selection ${s.selection.width}x${s.selection.height} at ${s.selection.x},${s.selection.y}`);
  return parts.join(', ');
}

function exportText(files: ExportedFile[]): string {
  const head = `Exported ${files.length} file${files.length === 1 ? '' : 's'}. The links need no token and expire at ${files[0]?.expires_at ?? 'unknown'}:`;
  return [head, ...files.map((f) => `- ${f.name} (${f.mime}, ${f.size} bytes): ${f.url}`)].join('\n');
}
