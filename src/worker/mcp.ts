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
import type { SpriteSummary } from './sprite-session';

export const SERVER_NAME = 'sprite-engine';
const SERVER_VERSION = '1.0.0';

export const TOOL_NAMES = ['create_sprite', 'import_file', 'apply_ops', 'render_preview', 'read_sprite', 'undo', 'redo', 'export', 'list_sprites', 'delete_sprite'] as const;
export type ToolName = (typeof TOOL_NAMES)[number];

/** Every operation, grouped for the `apply_ops` description. A test keeps this in step with the `Op` variants in `schema/engine.schema.json`. */
export const OP_FAMILIES: readonly (readonly [family: string, ops: readonly string[], hint: string])[] = [
  ['layers', ['add_layer', 'rename_layer', 'delete_layer', 'move_layer', 'set_layer', 'duplicate_layer', 'merge_down', 'flatten'], 'kinds image, group, tilemap; set_layer changes visible, locked, opacity, blend_mode'],
  ['frames and cels', ['add_frame', 'delete_frame', 'set_frame_duration', 'link_cels', 'unlink_cel', 'set_cel', 'clear_cel'], 'frames is an index, a list, {"from", "to"}, {"tag"}, or "all"; add_frame copy: true duplicates the previous frame'],
  ['tags and metadata', ['add_tag', 'remove_tag', 'set_user_data'], 'from and to are inclusive; direction is forward, reverse, ping_pong, or ping_pong_reverse'],
  ['drawing', ['pixels', 'pixels_grid', 'line', 'rect', 'ellipse', 'polygon', 'curve', 'fill', 'gradient', 'erase'], 'pixels_grid draws text rows through a legend; filled fills rect, ellipse, and polygon'],
  ['selection', ['select', 'deselect', 'invert_selection', 'grow_selection', 'shrink_selection'], 'shapes rect, ellipse, polygon, color, all; modes replace, add, subtract, intersect'],
  ['transforms', ['move', 'copy_to', 'flip', 'rotate', 'scale', 'clear'], 'act on the selection, or the whole cel when nothing is selected'],
  ['effects', ['outline', 'brightness_contrast', 'hsv', 'invert', 'replace_color', 'convolve', 'despeckle'], 'touch opaque pixels only'],
  ['palette', ['set_palette', 'set_palette_color', 'sort_palette', 'add_ramp', 'quantize_palette'], 'presets endesga-32, pico-8, sweetie-16, db16, db32, gameboy, grayscale-16'],
  ['whole sprite', ['resize_canvas', 'scale_sprite', 'set_color_mode', 'add_slice', 'remove_slice'], 'color modes rgba, indexed, grayscale; slices mark hitboxes and 9-slices'],
];

type JsonSchema = { [key: string]: unknown };
const definitions = (engineSchema as unknown as { definitions: Record<string, JsonSchema> }).definitions;

/** Op names in the schema, in schema order. */
export function schemaOpNames(): string[] {
  return ((definitions.Op as { oneOf: { properties: { op: { enum: string[] } } }[] }).oneOf ?? []).map((v) => v.properties.op.enum[0]);
}

/** Fields listed first in signatures, in this order; the rest follow in schema order. */
const FIELD_ORDER = ['target', 'layer', 'object', 'name', 'frames', 'x', 'y', 'from', 'to', 'control', 'points', 'rect', 'at', 'rows', 'legend', 'color', 'colors', 'width', 'height'];

/** Shapes spelled out in signatures for fields whose type is one of these definitions, because a model cannot guess them from the field name. */
const SHAPE_HINTS: Record<string, string> = { RectArea: '{x,y,w,h} | {from,to}' };

type OpVariant = { required?: string[]; properties: Record<string, { enum?: string[]; $ref?: string; anyOf?: { $ref?: string }[] }> };

/** The shape hint for a field, when its schema refers (directly or through `anyOf`, as optional fields do) to a definition in `SHAPE_HINTS`. */
function shapeHint(field: OpVariant['properties'][string]): string | undefined {
  const refs = [field.$ref, ...(field.anyOf ?? []).map((a) => a.$ref)].filter((r): r is string => typeof r === 'string');
  for (const ref of refs) {
    const hint = SHAPE_HINTS[ref.replace('#/definitions/', '')];
    if (hint) return hint;
  }
  return undefined;
}

/** A compact call signature for one op from its schema variant, such as `add_tag(name, from, to, color?, direction?, repeat?)`. Required fields are plain, optional ones end in `?`, and fields with a non-obvious shape show it, as in `rect?: {x,y,w,h} | {from,to}`. */
export function opSignature(name: string): string {
  const variants = (definitions.Op as { oneOf: OpVariant[] }).oneOf;
  const variant = variants.find((v) => v.properties.op?.enum?.[0] === name);
  if (!variant) return `${name}()`;
  const rank = (field: string) => (FIELD_ORDER.includes(field) ? FIELD_ORDER.indexOf(field) : FIELD_ORDER.length);
  const fields = Object.keys(variant.properties).filter((f) => f !== 'op');
  const required = new Set(variant.required ?? []);
  const ordered = (list: string[]) => [...list].sort((a, b) => rank(a) - rank(b));
  const label = (field: string, mark: string) => {
    const hint = shapeHint(variant.properties[field]);
    return hint ? `${field}${mark}: ${hint}` : `${field}${mark}`;
  };
  const parts = [...ordered(fields.filter((f) => required.has(f))).map((f) => label(f, '')), ...ordered(fields.filter((f) => !required.has(f))).map((f) => label(f, '?'))];
  return `${name}(${parts.join(', ')})`;
}

/** The family lines for `apply_ops`, with each op's signature. An op the families do not list still appears, under "other", so the list cannot silently drift from the schema. */
function opFamilyLines(): string[] {
  const listed = new Set(OP_FAMILIES.flatMap(([, ops]) => ops));
  const lines = OP_FAMILIES.map(([family, ops, hint]) => `- ${family}: ${ops.map(opSignature).join(', ')}. ${hint[0].toUpperCase()}${hint.slice(1)}.`);
  const other = schemaOpNames().filter((name) => !listed.has(name));
  if (other.length > 0) lines.push(`- other: ${other.map(opSignature).join(', ')}.`);
  return lines;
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
      'Fields: width and height (required, 1 to 1024 px), name, color_mode ("rgba" default, "indexed", "grayscale"), palette (a preset or a list of hex colors), background (fills frame 0 of the bottom layer, which is renamed "Background").',
      'Palette presets: "endesga-32" (default), "pico-8", "sweetie-16", "db16", "db32", "gameboy", "grayscale-16".',
      'Colors everywhere are "#rgb", "#rrggbb", "#rrggbbaa", "transparent", or a palette entry {"index": n}.',
      'Gotcha: in indexed mode a transparent entry is put at index 0 when the first palette color is opaque, so every palette color shifts up by one ({"index": 1} is then the first color). Check transparent_index in the summary before using index colors, or use hex colors.',
      'Sprites belong to your API key and are deleted after 30 days without use.',
      'Example: {"width": 32, "height": 32, "color_mode": "rgba", "palette": "pico-8", "background": "#1d2b53", "name": "hero"}',
    ),
  import_file: () =>
    lines(
      'Creates a new sprite from a file: .aseprite or .ase, PNG, GIF, or a PNG sprite sheet cut into equal frames. These always create a new sprite; they never add to an existing one. Returns the sprite_id, a summary, and warnings for data that could not be kept.',
      `Give exactly one source: data_base64 (the file in base64, at most ${service.MAX_INLINE_BYTES / 1024} KB decoded), or upload_id for files up to 25 MB (POST the raw bytes, with a Content-Length header, to /v1/uploads on this server with the same bearer token; the JSON response holds upload_id).`,
      'spec.filename names the sprite (folders and extension are dropped). spec.format: "auto" (default, detected from the bytes), "aseprite", "png", "gif", or {"sheet": {"frame_width", "frame_height", "padding", "spacing", "columns", "rows", "max_frames"}}.',
      'A sheet is read left to right, then top to bottom. padding is the border around the whole sheet and spacing the gap between frames, both in pixels.',
      'Gotcha: a PNG imports as a single frame. To split a strip or grid into frames, use the sheet format.',
      'Palette files are the one exception: spec.format "palette_gpl", "palette_pal", or "palette_hex" together with sprite_id replaces that sprite\'s palette as one undo step and creates nothing. Nothing else is added to an existing sprite.',
      'Example: {"data_base64": "<base64 of coin.png>", "spec": {"format": {"sheet": {"frame_width": 8, "frame_height": 8, "padding": 2, "spacing": 1}}, "filename": "coin.png"}}',
    ),
  apply_ops: () =>
    lines(
      'Edits a sprite: applies a batch of operations as one undo step. The batch is atomic (if any operation fails, none apply) and runs in order, so later operations see the frames and layers earlier ones made.',
      'Each item is {"op": "<name>", ...fields}. Most take target {"layer": <id or exact name>, "frame": <index, default 0>}. Points are [x, y] from the top left (0, 0); colors are hex strings, "transparent", or {"index": n}.',
      'Operations by family, as op(fields): required fields are plain, optional ones end in ?:',
      ...opFamilyLines(),
      'Check your work: pass preview (true, or render_preview options such as {"frames": "all", "scale": 4}) to get a PNG of the result from the same call. Request one with every batch.',
      'Gotchas: drawing on a hidden or locked layer (or one inside a hidden or locked group) fails until set_layer makes it visible and unlocked. In pixels_grid, "." and space leave the pixel unchanged (they never erase); map a character to "transparent" to erase. In indexed mode palette indexes may be shifted by one (see transparent_index). While a selection exists, drawing, effects, and transforms only touch selected pixels; deselect when done.',
      `Errors are {"code", "message", "op_index", "details"}: op_index is the failing operation and the message names the field path and the accepted forms. Nothing was applied, so fix that operation and send the batch again. At most ${MAX_OPS} operations per batch.`,
      'Example: {"sprite_id": "spr_...", "ops": [{"op": "add_layer", "name": "sky", "index": 0}, {"op": "gradient", "target": {"layer": "sky"}, "from": [0, 0], "to": [0, 15], "colors": ["#1d2b53", "#7e2553"], "dither": "bayer4"}, {"op": "pixels_grid", "target": {"layer": "Layer 1"}, "x": 4, "y": 4, "rows": [".yyyy.", "yykyky", "yyyyyy", "ykyyky", ".ykky."], "legend": {"y": "#ffec27", "k": "#000000"}}], "label": "sky and face", "preview": {"scale": 8}}',
    ),
  render_preview: () =>
    lines(
      'Renders the sprite to a PNG you can look at: one frame, a strip, or a grid of frames, scaled up with nearest neighbor. Previews are how you check your work: after edits, to compare animation frames side by side, or to look at one layer. They are not stored.',
      'Fields: frames (an index, a list, {"from", "to"}, {"tag": "walk"}, or "all"; default frame 0), layout ("single", "strip", "grid"; default single for one frame, grid for several), scale (1 to 16; default fits the image within 512 px), checkerboard (behind transparency, default true), grid (pixel grid lines, default on at scale 4 and up), frame_labels, layers (render only these), include_hidden, onion ({"prev": n, "next": n} faint neighboring frames).',
      'Returns the image, then a line with the frames shown, the image size, and a one-line sprite summary.',
      'Gotcha: frame_labels (default true in strip and grid) adds a band with each frame index above every frame and 1 px separators, so the image is larger than frames x width x scale. Set frame_labels to false for exact sizes.',
      'Example: {"sprite_id": "spr_...", "frames": {"tag": "bounce"}, "layout": "strip", "scale": 8, "grid": true, "checkerboard": true, "onion": {"prev": 1, "next": 0}, "frame_labels": true}',
    ),
  read_sprite: () =>
    lines(
      'Reads a sprite as data: its structure (size, color mode, frames, layers with ids and visible and locked flags, tags, selection), its palette, the pixels of one region, or its undo history.',
      'Use it to find layer ids and names before editing, to check the palette and transparent_index, or to get exact pixels. To judge how the sprite looks, render_preview is better.',
      'Fields: include (any of "structure", "palette", "pixels", "history"; default ["structure"]); pixels: {"target": {"layer", "frame"}, "region": {"x", "y", "w", "h"}, "composite"} where composite true reads the flattened frame instead of one layer.',
      '"history" returns the undo steps: {"labels" (oldest first, at most 100), "cursor" (how many are applied; labels[cursor - 1] is what undo would undo), "can_undo", "can_redo"}.',
      'Regions are at most 64x64 px and default to the whole sprite when it is at most 64x64.',
      'Pixels come back as text rows plus a legend mapping each character to a color, with "." for transparent: the form pixels_grid accepts, so you can edit rows and draw them back. Gotcha: "." does not erase, so clear the area before drawing a grid back over existing pixels.',
      'Example: {"sprite_id": "spr_...", "include": ["structure", "palette", "pixels"], "pixels": {"target": {"layer": "Layer 1", "frame": 0}, "region": {"x": 4, "y": 4, "w": 6, "h": 5}, "composite": false}}',
    ),
  undo: () =>
    lines(
      'Undoes the newest step on a sprite: one apply_ops batch (or one palette import) per call, so a batch comes back as a whole.',
      'Use it to back out a batch that looked wrong in its preview instead of drawing over it, then send a corrected batch.',
      'Returns the label of the step undone and the sprite summary. With nothing left to undo it says so; that is not an error.',
      'Redo with redo. Applying a new batch after undoing discards the steps that could have been redone.',
      'Example: {"sprite_id": "spr_..."}',
    ),
  redo: () =>
    lines(
      'Redoes the step most recently undone with undo, restoring that whole batch.',
      'Returns the label of the step redone and the sprite summary. With nothing to redo it says so; that is not an error.',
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
        sprite_id: { ...SPRITE_ID_PROPERTY, description: 'Only with a palette format: the sprite whose palette to replace.' },
      },
      additionalProperties: false,
    },
    apply_ops: {
      type: 'object',
      properties: {
        sprite_id: SPRITE_ID_PROPERTY,
        ops: { type: 'array', minItems: 1, maxItems: MAX_OPS, description: 'Operations, applied in order as one undo step. See the tool description for every op name.', items: { type: 'object' } },
        label: { type: 'string', maxLength: MAX_LABEL_CHARS, description: 'A name for this undo step, such as "draw sword".' },
        preview: { description: 'true for a default preview, or render_preview options. Recommended on every batch.', anyOf: [{ type: 'boolean' }, preview] },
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
    return text(`Created sprite ${sprite_id}.`, `Sprite: ${summaryLine(summary)}`, 'Next: draw with apply_ops, with preview set to see the result.');
  },

  async import_file(args, { env, keyId }) {
    const result = await service.importSprite(env, keyId, args);
    const head = result.palette_replaced ? `Replaced the palette of sprite ${result.sprite_id} (one undo step).` : `Imported as sprite ${result.sprite_id}.`;
    const warnings = result.warnings.length > 0 ? `Warnings: ${result.warnings.join(' ')}` : undefined;
    return text(head, `Sprite: ${summaryLine(result.summary)}`, warnings);
  },

  async apply_ops(args, { env, keyId }) {
    const { sprite_id, ...input } = args;
    const outcome = await service.applyOps(env, keyId, spriteIdOf(sprite_id), input);
    const { applied, created, summary } = outcome.result;
    const label = typeof input.label === 'string' ? ` "${input.label}"` : '';
    const lines = [
      `Applied ${applied} operation${applied === 1 ? '' : 's'} as one undo step${label}.`,
      created.length > 0 ? `Created: ${JSON.stringify(created)}` : undefined,
      `Sprite: ${summaryLine(summary)}`,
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
    const read = await service.read(env, keyId, id, { include: ['structure'] });
    return {
      content: [
        { type: 'image', data: bytesToBase64(image.png), mimeType: 'image/png' },
        { type: 'text', text: `${previewLine(image)}\nSprite: ${read.summary ? summaryLine(read.summary) : 'unknown'}` },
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
    return text(head, `Sprite: ${summaryLine(outcome.summary)}`);
  },

  async redo(args, { env, keyId }) {
    const outcome = await service.redo(env, keyId, spriteIdOf(args.sprite_id));
    const head = outcome.undone ? `Redid "${outcome.label ?? ''}".` : 'Nothing to redo.';
    return text(head, `Sprite: ${summaryLine(outcome.summary)}`);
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

function previewLine(image: { width: number; height: number; scale: number; frames: number[] }): string {
  const frames = image.frames.length === 1 ? `frame ${image.frames[0]}` : `frames ${image.frames.join(', ')}`;
  return `Preview: ${frames} as a ${image.width}x${image.height} PNG at scale ${image.scale}.`;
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
    `palette ${s.palette_size} colors${s.transparent_index != null ? ` (transparent index ${s.transparent_index})` : ''}`,
  ];
  if (s.selection) parts.push(`selection ${s.selection.width}x${s.selection.height} at ${s.selection.x},${s.selection.y}`);
  return parts.join(', ');
}

function exportText(files: ExportedFile[]): string {
  const head = `Exported ${files.length} file${files.length === 1 ? '' : 's'}. The links need no token and expire at ${files[0]?.expires_at ?? 'unknown'}:`;
  return [head, ...files.map((f) => `- ${f.name} (${f.mime}, ${f.size} bytes): ${f.url}`)].join('\n');
}
