// The project's success criterion as a script: an MCP client session that builds a 32x32 four-frame walk cycle, previews the `walk` tag as a strip, reads frame 2 back, exports an `.aseprite` file and a horizontal sprite sheet with hash JSON, and downloads both. It speaks raw JSON-RPC over streamable HTTP, so it needs nothing but `fetch`.
//
// The Vitest suite calls `runWalkCycle` against the Worker in workerd. Against a running server:
//   node scripts/walk-cycle.ts http://localhost:8787 sk_dev_local_only_not_a_secret

import walkCycle from '../crates/sprite-engine/tests/examples/walk_cycle_ops.json' with { type: 'json' };

export const PROTOCOL_VERSION = '2025-06-18';
/** The strip preview requested from `render_preview`. Without frame labels and rulers the strip is exactly `frames * 32 * scale` wide. */
export const STRIP_PREVIEW = { frames: { tag: 'walk' }, layout: 'strip', scale: 4, frame_labels: false, rulers: false } as const;

type FetchFn = (input: string, init?: RequestInit) => Promise<Response>;

export interface ToolContent {
  type: string;
  text?: string;
  data?: string;
  mimeType?: string;
  uri?: string;
  name?: string;
}

export interface ToolResult {
  content: ToolContent[];
  isError?: boolean;
}

export interface DownloadedFile {
  name: string;
  url: string;
  status: number;
  contentType: string | null;
  bytes: Uint8Array;
}

export interface WalkCycleResult {
  serverName: string;
  tools: string[];
  spriteId: string;
  created: ToolResult;
  applied: ToolResult;
  strip: ToolResult;
  /** Width and height read from the strip PNG's header. */
  stripSize: { width: number; height: number };
  frame2: ToolResult;
  /** The parsed `read_sprite` JSON for frame 2. */
  frame2Read: { pixels?: { x: number; y: number; w: number; h: number; rows?: string[]; legend?: Record<string, string> } };
  asepriteExport: ToolResult;
  sheetExport: ToolResult;
  aseprite: DownloadedFile;
  sheetPng: DownloadedFile;
  sheetJson: DownloadedFile;
}

/** An MCP client for one server. Each call is a separate stateless HTTP request. */
export class McpHttpClient {
  private nextId = 1;
  private readonly url: string;
  private readonly token: string;
  private readonly fetchFn: FetchFn;

  // Plain fields, not parameter properties, so Node can run this file by stripping types.
  constructor(url: string, token: string, fetchFn: FetchFn = (input, init) => fetch(input, init)) {
    this.url = url;
    this.token = token;
    this.fetchFn = fetchFn;
  }

  /** Sends a JSON-RPC request and returns its `result`. Throws on a JSON-RPC error. */
  async request(method: string, params: unknown = {}): Promise<any> {
    const id = this.nextId++;
    const res = await this.post({ jsonrpc: '2.0', id, method, params });
    if (!res.ok) throw new Error(`${method}: HTTP ${res.status} ${await res.text()}`);
    const message = await readMessage(res);
    if (message.error) throw new Error(`${method}: JSON-RPC error ${JSON.stringify(message.error)}`);
    return message.result;
  }

  /** Sends a JSON-RPC notification. */
  async notify(method: string, params: unknown = {}): Promise<void> {
    const res = await this.post({ jsonrpc: '2.0', method, params });
    if (res.status !== 202 && !res.ok) throw new Error(`${method}: HTTP ${res.status}`);
    await res.body?.cancel();
  }

  /** Calls a tool and returns its result (which may be a tool error with `isError: true`). */
  callTool(name: string, args: unknown = {}): Promise<ToolResult> {
    return this.request('tools/call', { name, arguments: args });
  }

  private post(body: unknown): Promise<Response> {
    return this.fetchFn(this.url, {
      method: 'POST',
      headers: {
        authorization: `Bearer ${this.token}`,
        'content-type': 'application/json',
        accept: 'application/json, text/event-stream',
        'mcp-protocol-version': PROTOCOL_VERSION,
      },
      body: JSON.stringify(body),
    });
  }
}

/** Reads one JSON-RPC message from a JSON or a server-sent events response. */
async function readMessage(res: Response): Promise<any> {
  const text = await res.text();
  if (!(res.headers.get('content-type') ?? '').includes('text/event-stream')) return JSON.parse(text);
  const data = text
    .split('\n')
    .filter((line) => line.startsWith('data:'))
    .map((line) => line.slice(5).trim())
    .filter((line) => line !== '');
  if (data.length === 0) throw new Error('The event stream held no message.');
  return JSON.parse(data[data.length - 1]);
}

/** The text of the first `text` item, or throws with the whole result when the tool failed. */
export function textOf(result: ToolResult): string {
  if (result.isError) throw new Error(`Tool error: ${result.content.map((c) => c.text).join('\n')}`);
  const item = result.content.find((c) => c.type === 'text');
  if (!item?.text) throw new Error(`No text content in ${JSON.stringify(result)}`);
  return item.text;
}

/** The download URLs a successful `export` returned, as `resource_link` items. */
export function linksOf(result: ToolResult): { name: string; uri: string }[] {
  if (result.isError) throw new Error(`Tool error: ${textOf(result)}`);
  return result.content.filter((c) => c.type === 'resource_link').map((c) => ({ name: c.name ?? '', uri: c.uri ?? '' }));
}

function base64ToBytes(b64: string): Uint8Array {
  return Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
}

/** Width and height from a PNG's IHDR chunk. */
export function pngSize(png: Uint8Array): { width: number; height: number } {
  const view = new DataView(png.buffer, png.byteOffset, png.byteLength);
  return { width: view.getUint32(16), height: view.getUint32(20) };
}

async function download(link: { name: string; uri: string }, fetchFn: FetchFn): Promise<DownloadedFile> {
  const res = await fetchFn(link.uri);
  return { name: link.name, url: link.uri, status: res.status, contentType: res.headers.get('content-type'), bytes: new Uint8Array(await res.arrayBuffer()) };
}

/**
 * Runs the scripted walk-cycle session against `baseUrl` (such as `http://localhost:8787`) with a bearer `token`. `fetchFn` defaults to the global `fetch`; tests pass the Worker's own fetch. Throws if any tool fails.
 */
export async function runWalkCycle(baseUrl: string, token: string, fetchFn: FetchFn = (input, init) => fetch(input, init)): Promise<WalkCycleResult> {
  const client = new McpHttpClient(`${baseUrl.replace(/\/+$/, '')}/mcp`, token, fetchFn);

  const init = await client.request('initialize', {
    protocolVersion: PROTOCOL_VERSION,
    capabilities: {},
    clientInfo: { name: 'walk-cycle-script', version: '1.0.0' },
  });
  await client.notify('notifications/initialized');
  const listed = (await client.request('tools/list')) as { tools: { name: string }[] };

  const created = await client.callTool('create_sprite', walkCycle.create);
  const spriteId = /spr_[A-Za-z0-9_-]{22}/.exec(textOf(created))?.[0];
  if (!spriteId) throw new Error(`No sprite id in ${textOf(created)}`);

  const applied = await client.callTool('apply_ops', { sprite_id: spriteId, ops: walkCycle.ops, label: 'walk cycle', preview: walkCycle.preview });
  textOf(applied);

  const strip = await client.callTool('render_preview', { sprite_id: spriteId, ...STRIP_PREVIEW });
  const image = strip.content.find((c) => c.type === 'image');
  if (strip.isError || !image?.data) throw new Error(`No preview image: ${JSON.stringify(strip)}`);
  const stripSize = pngSize(base64ToBytes(image.data));

  const frame2 = await client.callTool('read_sprite', { sprite_id: spriteId, include: ['pixels'], pixels: { target: { layer: 'hero', frame: 2 } } });
  const frame2Read = JSON.parse(textOf(frame2));

  const asepriteExport = await client.callTool('export', { sprite_id: spriteId, format: 'aseprite' });
  const sheetExport = await client.callTool('export', { sprite_id: spriteId, format: 'sheet', sheet: { layout: 'horizontal', json: 'hash' } });

  const [asepriteLink] = linksOf(asepriteExport);
  const sheetLinks = linksOf(sheetExport);
  const pngLink = sheetLinks.find((l) => l.name.endsWith('.png'));
  const jsonLink = sheetLinks.find((l) => l.name.endsWith('.json'));
  if (!asepriteLink || !pngLink || !jsonLink) throw new Error(`Missing export links: ${JSON.stringify([asepriteExport, sheetExport])}`);

  return {
    serverName: init.serverInfo?.name,
    tools: listed.tools.map((t) => t.name),
    spriteId,
    created,
    applied,
    strip,
    stripSize,
    frame2,
    frame2Read,
    asepriteExport,
    sheetExport,
    aseprite: await download(asepriteLink, fetchFn),
    sheetPng: await download(pngLink, fetchFn),
    sheetJson: await download(jsonLink, fetchFn),
  };
}

// Command line: node scripts/walk-cycle.ts <base-url> <token>
const proc = (globalThis as { process?: { argv?: string[]; exitCode?: number } }).process;
const entry = proc?.argv?.[1];
if (entry && new URL(import.meta.url).pathname.endsWith(entry.replace(/^.*\//, '/')) && entry.endsWith('walk-cycle.ts')) {
  const [baseUrl = 'http://localhost:8787', token = 'sk_dev_local_only_not_a_secret'] = proc!.argv!.slice(2);
  runWalkCycle(baseUrl, token).then(
    (r) => {
      const json = JSON.parse(new TextDecoder().decode(r.sheetJson.bytes));
      console.log(`server: ${r.serverName}`);
      console.log(`tools: ${r.tools.join(', ')}`);
      console.log(`sprite: ${r.spriteId}`);
      console.log(`strip preview: ${r.stripSize.width}x${r.stripSize.height}`);
      console.log(`frame 2 rows: ${r.frame2Read.pixels?.rows?.length ?? 0}`);
      console.log(`aseprite: ${r.aseprite.name} ${r.aseprite.bytes.byteLength} bytes (HTTP ${r.aseprite.status})`);
      console.log(`sheet: ${r.sheetPng.name} ${r.sheetPng.bytes.byteLength} bytes, ${Object.keys(json.frames).length} frames, tag ${json.meta.frameTags[0]?.name}`);
    },
    (e) => {
      console.error(e instanceof Error ? e.message : e);
      proc!.exitCode = 1;
    },
  );
}
