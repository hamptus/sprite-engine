import { env, exports } from 'cloudflare:workers';
import { describe, expect, it } from 'vitest';
import engineSchema from '../../../schema/engine.schema.json';
import { McpHttpClient, PROTOCOL_VERSION, STRIP_PREVIEW, pngSize, runWalkCycle, textOf, type ToolResult } from '../../../scripts/walk-cycle';
import { WasmSession, initEngine } from '../engine';
import { OP_FAMILIES, TOOL_NAMES } from '../mcp';
import { BASE, TOKEN_A, TOKEN_B } from './keys';

const fetchWorker = (input: string, init?: RequestInit) => exports.default.fetch(input.startsWith('http') ? input : `${BASE}${input}`, init);
const client = (token = TOKEN_A) => new McpHttpClient(`${BASE}/mcp`, token, fetchWorker);
const PNG_SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

const EXPECTED_TOOLS = ['create_sprite', 'import_file', 'apply_ops', 'render_preview', 'read_sprite', 'undo', 'redo', 'export', 'list_sprites', 'delete_sprite'];

const schemaOpNames = (): string[] =>
  (engineSchema.definitions.Op.oneOf as { properties: { op: { enum: string[] } } }[]).map((v) => v.properties.op.enum[0]);

interface ListedTool {
  name: string;
  description: string;
  inputSchema: { type: string; properties?: Record<string, any>; required?: string[] };
}

async function listTools(): Promise<ListedTool[]> {
  const c = client();
  await c.request('initialize', { protocolVersion: PROTOCOL_VERSION, capabilities: {}, clientInfo: { name: 'test', version: '1' } });
  return ((await c.request('tools/list')) as { tools: ListedTool[] }).tools;
}

async function createSprite(c = client(), spec: object = { width: 8, height: 8 }): Promise<string> {
  const text = textOf(await c.callTool('create_sprite', spec));
  return /spr_[A-Za-z0-9_-]{22}/.exec(text)![0];
}

function errorOf(result: ToolResult): { code: string; message: string; op_index?: number; details?: any } {
  expect(result.isError).toBe(true);
  return JSON.parse(result.content[0].text!);
}

describe('MCP server', () => {
  it('initialize_and_list_tools', async () => {
    const c = client();
    const init = await c.request('initialize', { protocolVersion: PROTOCOL_VERSION, capabilities: {}, clientInfo: { name: 'test', version: '1' } });
    expect(init.serverInfo.name).toBe('sprite-engine');
    expect(init.capabilities.tools).toBeDefined();
    expect(typeof init.instructions).toBe('string');

    const tools = await listTools();
    expect(tools.map((t) => t.name).sort()).toEqual([...EXPECTED_TOOLS].sort());
    expect([...TOOL_NAMES].sort()).toEqual([...EXPECTED_TOOLS].sort());
    for (const tool of tools) {
      expect(tool.inputSchema.type).toBe('object');
      expect(tool.description.length).toBeGreaterThan(80);
      // Descriptions stay short (about 15 lines), carry one JSON example, and follow the writing rules.
      // apply_ops carries a signature list for every op, so it gets its own cap.
      expect(tool.description.split('\n').length, tool.name).toBeLessThanOrEqual(tool.name === 'apply_ops' ? 70 : 16);
      expect(tool.description, tool.name).toMatch(/Example: \{/);
      expect(tool.description, tool.name).not.toMatch(/[–—]/);
      expect(tool.description, tool.name).not.toMatch(/\p{Extended_Pictographic}/u);
      const example = /Example: (\{.*\})\s*$/m.exec(tool.description)![1];
      expect(() => JSON.parse(example), tool.name).not.toThrow();
    }
  });

  it('apply_ops_description_names_every_op_by_family', async () => {
    const apply = (await listTools()).find((t) => t.name === 'apply_ops')!;
    const familyOps = OP_FAMILIES.flatMap(([, ops]) => ops);
    expect([...familyOps].sort()).toEqual(schemaOpNames().sort());
    expect(new Set(familyOps).size).toBe(familyOps.length);
    for (const name of schemaOpNames()) expect(apply.description).toMatch(new RegExp(`\\b${name}\\b`));
    for (const [family] of OP_FAMILIES) expect(apply.description).toContain(`${family}:`);
    // The gotchas a model needs before its first batch.
    expect(apply.description).toMatch(/op_index/);
    expect(apply.description).toMatch(/hidden or locked/i);
    expect(apply.description).toMatch(/preview/);
    expect(apply.inputSchema.required).toEqual(expect.arrayContaining(['sprite_id', 'ops']));

    // Each op has a signature naming its fields: required ones plain, optional ones with "?", derived from the schema.
    const variants = engineSchema.definitions.Op.oneOf as unknown as { required?: string[]; properties: Record<string, { enum?: string[] }> }[];
    for (const variant of variants) {
      const name = variant.properties.op.enum![0];
      const match = new RegExp(`\\b${name}\\(([^)]*)\\)`).exec(apply.description);
      expect(match, name).not.toBeNull();
      // A field may carry a shape after a colon, as in `rect?: {x,y,w,h} | {from,to}`; compare names only.
      const fields = match![1] === '' ? [] : match![1].split(', ').map((f) => f.split(':')[0]);
      const required = (variant.required ?? []).filter((f) => f !== 'op');
      const optional = Object.keys(variant.properties).filter((f) => f !== 'op' && !required.includes(f));
      expect([...fields].sort(), name).toEqual([...required, ...optional.map((f) => `${f}?`)].sort());
    }
    expect(apply.description).toContain('add_tag(name, from, to, color?, direction?, repeat?)');
    expect(apply.description).toContain('pixels_grid(target, x, y, rows, legend, brush?, ink?, symmetry?, tiled?)');
    expect(apply.description).toContain('erase(target, points?, rect?: {x,y,w,h} | {from,to}, brush?, symmetry?, tiled?)');
    expect(apply.inputSchema.properties!.ops.items).toEqual({ type: 'object' });
  });

  it('small_tools_embed_engine_schemas', async () => {
    const tools = Object.fromEntries((await listTools()).map((t) => [t.name, t]));
    const defs = engineSchema.definitions as unknown as Record<string, { properties: Record<string, unknown>; required?: string[] }>;
    const props = (name: string) => Object.keys(tools[name].inputSchema.properties ?? {}).sort();
    expect(props('create_sprite')).toEqual(Object.keys(defs.CreateSpec.properties).sort());
    expect(props('render_preview')).toEqual(['sprite_id', ...Object.keys(defs.PreviewOptions.properties)].sort());
    expect(props('read_sprite')).toEqual(['sprite_id', ...Object.keys(defs.ReadRequest.properties)].sort());
    expect(props('export')).toEqual(['sprite_id', ...Object.keys(defs.ExportOptions.properties)].sort());
    expect(props('import_file')).toEqual(['data_base64', 'spec', 'sprite_id', 'upload_id']);
    expect(tools.export.inputSchema.required).toEqual(expect.arrayContaining(['sprite_id', 'format']));
    // Dereferenced: no `$ref` is left for clients to resolve.
    for (const tool of Object.values(tools)) expect(JSON.stringify(tool.inputSchema), tool.name).not.toContain('$ref');
    // Real field help reaches the client.
    expect(JSON.stringify(tools.create_sprite.inputSchema)).toContain('pico-8');
  });

  it('apply_ops_with_preview_returns_image_content', async () => {
    const c = client();
    const spriteId = await createSprite(c);
    const result = await c.callTool('apply_ops', {
      sprite_id: spriteId,
      ops: [{ op: 'rect', target: { layer: 'Layer 1' }, from: [1, 1], to: [6, 6], color: '#ff004d', filled: true }],
      label: 'red box',
      preview: { scale: 4 },
    });
    expect(result.isError).toBeFalsy();
    const [image, text] = result.content;
    expect(image.type).toBe('image');
    expect(image.mimeType).toBe('image/png');
    const png = Uint8Array.from(atob(image.data!), (ch) => ch.charCodeAt(0));
    expect([...png.slice(0, 8)]).toEqual(PNG_SIGNATURE);
    expect(pngSize(png)).toEqual({ width: 32, height: 32 });
    expect(text.type).toBe('text');
    expect(text.text).toMatch(/Applied 1 operation/);
    expect(text.text).toMatch(/32x32/);
    expect(text.text).toMatch(/8x8/);

    // preview: true uses the default options; no preview means no image.
    const plain = await c.callTool('apply_ops', { sprite_id: spriteId, ops: [{ op: 'add_frame' }] });
    expect(plain.content.map((x) => x.type)).toEqual(['text']);
    const defaults = await c.callTool('apply_ops', { sprite_id: spriteId, ops: [{ op: 'add_frame' }], preview: true });
    expect(defaults.content[0].type).toBe('image');
  });

  it('render_preview_undo_redo_list_delete', async () => {
    const c = client();
    const spriteId = await createSprite(c, { width: 16, height: 8, name: 'bar' });
    await c.callTool('apply_ops', { sprite_id: spriteId, ops: [{ op: 'add_frame' }, { op: 'add_tag', name: 'all', from: 0, to: 1 }] });

    const preview = await c.callTool('render_preview', { sprite_id: spriteId, frames: 'all', layout: 'strip', scale: 2, frame_labels: false });
    expect(preview.content[0].type).toBe('image');
    expect(preview.content[1].text).toMatch(/frames 0, 1/);
    expect(preview.content[1].text).toMatch(/64x16/);
    expect(preview.content[1].text).toMatch(/16x8/);

    const undone = textOf(await c.callTool('undo', { sprite_id: spriteId }));
    expect(undone).toMatch(/Undid/);
    expect(undone).toMatch(/1 frame\b/);
    expect(textOf(await c.callTool('redo', { sprite_id: spriteId }))).toMatch(/Redid/);
    const nothing = textOf(await c.callTool('redo', { sprite_id: spriteId }));
    expect(nothing).toMatch(/Nothing to redo/);

    const listed = JSON.parse(textOf(await c.callTool('list_sprites', {}))) as { sprites: { sprite_id: string }[] };
    expect(listed.sprites.map((s) => s.sprite_id)).toContain(spriteId);
    expect(textOf(await c.callTool('delete_sprite', { sprite_id: spriteId }))).toMatch(/Deleted/);
    const after = JSON.parse(textOf(await c.callTool('list_sprites'))) as { sprites: { sprite_id: string }[] };
    expect(after.sprites.map((s) => s.sprite_id)).not.toContain(spriteId);
  });

  it('import_file_inline_base64', async () => {
    const c = client();
    const spriteId = await createSprite(c);
    const exported = await c.callTool('export', { sprite_id: spriteId, format: 'png' });
    const link = exported.content.find((x) => x.type === 'resource_link')!;
    const bytes = new Uint8Array(await (await fetchWorker(link.uri!)).arrayBuffer());
    let binary = '';
    for (const b of bytes) binary += String.fromCharCode(b);
    const imported = await c.callTool('import_file', { data_base64: btoa(binary), spec: { filename: 'box.png' } });
    expect(textOf(imported)).toMatch(/Imported .*spr_[A-Za-z0-9_-]{22}/);
    expect(textOf(imported)).toMatch(/8x8/);
  });

  it('engine_error_is_tool_error_not_protocol_error', async () => {
    const c = client();
    const spriteId = await createSprite(c);

    // A bad field in the second operation: a tool result naming the op and the field, never a JSON-RPC error.
    const bad = await c.callTool('apply_ops', {
      sprite_id: spriteId,
      ops: [{ op: 'add_layer', name: 'ink' }, { op: 'rect', target: { layer: 'ink' }, from: [0, 0], to: 'nope', color: '#000' }],
    });
    const err = errorOf(bad);
    expect(err.code).toBe('invalid_input');
    expect(err.op_index).toBe(1);
    expect(err.message).toMatch(/to/);

    // Engine-level errors keep their codes.
    expect(errorOf(await c.callTool('apply_ops', { sprite_id: spriteId, ops: [{ op: 'rect', target: { layer: 'missing' }, from: [0, 0], to: [1, 1], color: '#000' }] })).code).toBe('layer_not_found');
    expect(errorOf(await c.callTool('read_sprite', { sprite_id: 'spr_doesnotexist' })).code).toBe('sprite_not_found');
    expect(errorOf(await c.callTool('render_preview', { sprite_id: spriteId, frames: 9 })).code).toBe('frame_out_of_range');
    expect(errorOf(await c.callTool('undo', {})).code).toBe('invalid_input');
    expect(errorOf(await c.callTool('create_sprite', { width: 0, height: 8 })).code).toBe('invalid_input');
    expect(errorOf(await c.callTool('export', { sprite_id: spriteId, format: 'bmp' })).code).toBe('invalid_input');

    // Another key's sprite does not exist for this key.
    expect(errorOf(await client(TOKEN_B).callTool('read_sprite', { sprite_id: spriteId })).code).toBe('sprite_not_found');
  });

  it('internal_failure_is_generic_tool_error', async () => {
    // Exports are stored by the sprite's Durable Object, so the failure is injected into its stub.
    const bind = <T extends object>(target: T, prop: string | symbol) => {
      const value = Reflect.get(target, prop) as unknown;
      return typeof value === 'function' ? value.bind(target) : value;
    };
    const brokenSessions = new Proxy(env.SPRITE_SESSION, {
      get(target, prop) {
        if (prop !== 'get') return bind(target, prop);
        return (id: DurableObjectId) =>
          new Proxy(target.get(id), {
            get(stub, name) {
              if (name === 'exportFiles') return () => Promise.reject(new Error('r2 exploded at bucket internals'));
              // RPC stub members are remote calls; call through instead of binding them.
              return (...args: unknown[]) => (stub as unknown as Record<string | symbol, (...a: unknown[]) => unknown>)[name]!(...args);
            },
          });
      },
    });
    const { createApp } = await import('../app');
    const app = createApp();
    const brokenEnv = { ...env, SPRITE_SESSION: brokenSessions };
    const fetchBroken = async (input: string, init?: RequestInit) => app.fetch(new Request(input, init), brokenEnv, { waitUntil() {}, passThroughOnException() {}, props: {} } as unknown as ExecutionContext);
    const c = new McpHttpClient(`${BASE}/mcp`, TOKEN_A, fetchBroken);
    const spriteId = await createSprite(c);
    const err = errorOf(await c.callTool('export', { sprite_id: spriteId, format: 'png' }));
    expect(err.code).toBe('internal');
    expect(JSON.stringify(err)).not.toContain('exploded');
  });

  it('read_sprite_returns_history', async () => {
    const c = client();
    const spriteId = await createSprite(c);
    textOf(await c.callTool('apply_ops', { sprite_id: spriteId, ops: [{ op: 'add_layer', name: 'ink' }], label: 'add ink' }));
    textOf(await c.callTool('apply_ops', { sprite_id: spriteId, ops: [{ op: 'add_layer', name: 'shade' }] }));
    textOf(await c.callTool('undo', { sprite_id: spriteId }));
    const read = JSON.parse(textOf(await c.callTool('read_sprite', { sprite_id: spriteId, include: ['history'] })));
    expect(read).toEqual({ history: { labels: ['add ink', 'add_layer'], cursor: 1, can_undo: true, can_redo: true } });
    const tools = await listTools();
    expect(tools.find((t) => t.name === 'read_sprite')!.description).toMatch(/"history"/);
    // import_file states exactly when it creates a sprite and when it changes one.
    const importDescription = tools.find((t) => t.name === 'import_file')!.description;
    expect(importDescription).toMatch(/always create a new sprite/);
    expect(importDescription).toMatch(/Palette files are the one exception/);
  });

  it('unauthenticated_mcp_401', async () => {
    const body = JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list', params: {} });
    const headers = { 'content-type': 'application/json', accept: 'application/json, text/event-stream' };
    const missing = await fetchWorker('/mcp', { method: 'POST', headers, body });
    expect(missing.status).toBe(401);
    expect(missing.headers.get('www-authenticate')).toBe('Bearer');
    const wrong = await fetchWorker('/mcp', { method: 'POST', headers: { ...headers, authorization: 'Bearer sk_nope' }, body });
    expect(wrong.status).toBe(401);
    const get = await fetchWorker('/mcp', { method: 'GET' });
    expect(get.status).toBe(401);
  });

  it('scripted_walk_cycle_session', async () => {
    const r = await runWalkCycle(BASE, TOKEN_A, fetchWorker);
    expect(r.serverName).toBe('sprite-engine');
    expect(r.tools.sort()).toEqual([...EXPECTED_TOOLS].sort());

    // The batch applied with a preview of the walk tag.
    expect(r.applied.content[0].type).toBe('image');
    expect(textOf(r.applied)).toMatch(/4 frames/);

    // The strip shows the four frames of `walk` side by side.
    expect(r.strip.content[0].mimeType).toBe('image/png');
    expect(r.stripSize).toEqual({ width: 4 * 32 * STRIP_PREVIEW.scale, height: 32 * STRIP_PREVIEW.scale });
    expect(r.strip.content[1].text).toMatch(/frames 0, 1, 2, 3/);

    // Frame 2 of the hero layer reads back as a 32x32 grid with the character in it.
    const pixels = r.frame2Read.pixels!;
    expect(pixels).toMatchObject({ x: 0, y: 0, w: 32, h: 32 });
    expect(pixels.rows).toHaveLength(32);
    expect(pixels.rows!.join('').replace(/[. ]/g, '').length).toBeGreaterThan(50);

    // The .aseprite download decodes to the same animation.
    expect(r.aseprite.status).toBe(200);
    expect(r.aseprite.name).toMatch(/\.aseprite$/);
    initEngine();
    const imported = WasmSession.import(r.aseprite.bytes, JSON.stringify({ filename: r.aseprite.name }));
    try {
      const summary = JSON.parse(imported.session.summary()) as { frames: number; tags: { name: string }[]; width: number };
      expect(summary.frames).toBe(4);
      expect(summary.width).toBe(32);
      expect(summary.tags.map((t) => t.name)).toEqual(['walk']);
    } finally {
      imported.session.free();
    }

    // The horizontal sheet and its hash JSON.
    expect(r.sheetPng.status).toBe(200);
    expect([...r.sheetPng.bytes.slice(0, 8)]).toEqual(PNG_SIGNATURE);
    expect(pngSize(r.sheetPng.bytes)).toEqual({ width: 4 * 32, height: 32 });
    const json = JSON.parse(new TextDecoder().decode(r.sheetJson.bytes)) as { frames: Record<string, unknown>; meta: { frameTags: { name: string }[] } };
    expect(Array.isArray(json.frames)).toBe(false);
    expect(Object.keys(json.frames)).toHaveLength(4);
    expect(json.meta.frameTags[0].name).toBe('walk');

    // Export results carry the URLs as text too.
    expect(textOf(r.asepriteExport)).toContain(r.aseprite.url);
  });
});
