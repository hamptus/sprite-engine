import { env, exports } from 'cloudflare:workers';
import { describe, expect, it } from 'vitest';
import engineSchema from '../../../schema/engine.schema.json';
import { createApp } from '../app';
import { signFileUrl } from '../files';
import { CreateSpecSchema, ExportOptionsSchema, ImportSpecSchema, PreviewOptionsSchema, ReadRequestSchema } from '../schema';
import { BASE, TOKEN_A, authed } from './keys';

const fetchWorker = (path: string, init?: RequestInit) => exports.default.fetch(path.startsWith('http') ? path : `${BASE}${path}`, init);
const PNG_SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

/** `durations.aseprite` from the sprite-core fixtures: 8x8, 3 frames with different durations. */
const DURATIONS_ASEPRITE_BASE64 =
  'fQQAAOClAwAIAAgAIAABAAAACgAAAAAAAAAAAAAAAAAAAQEBAAAAABAAEAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAB8AwAA+vEEAAoAAAAEAAAAFgAAAAcgAQAAAAAAAAAAAAAAAAAAAAoDAAAEAAEAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAfAAAABCADAAAAAAAAAAAAAAD/AAAABwBMYXllciAxLQAAAAUgAAAAAAAA/wIAAAAAAAAAAAgACAB4nPsfwPCfgQD4P4zVAABD/xJxQAAAAPrxAQBkAAAAAQAAADAAAAAFIAAAAAAAAP8CAAAAAAAAAAAIAAgAeJxjYGBg+L+A4T8DATBc1QAANmsSU0EAAAD68QEA//8AAAEAAAAxAAAABSAAAAAAAAD/AgAAAAAAAAAACAAIAHicY2CAgP8fGP4zEABDUQ0hAADDYBGV';

const fromBase64 = (b64: string) => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));

async function createSprite(spec: object = { width: 8, height: 8 }): Promise<string> {
  const res = await fetchWorker('/v1/sprites', authed(TOKEN_A, { json: spec }));
  expect(res.status).toBe(201);
  return ((await res.json()) as { sprite_id: string }).sprite_id;
}

async function listIds(): Promise<string[]> {
  const res = await fetchWorker('/v1/sprites', authed(TOKEN_A));
  expect(res.status).toBe(200);
  return ((await res.json()) as { sprites: { sprite_id: string }[] }).sprites.map((s) => s.sprite_id);
}

interface Exported {
  name: string;
  mime: string;
  size: number;
  url: string;
  expires_at: string;
}

describe('HTTP API', () => {
  it('create_ops_preview_export_download', async () => {
    const created = await fetchWorker('/v1/sprites', authed(TOKEN_A, { json: { width: 8, height: 8, name: 'flow' } }));
    expect(created.status).toBe(201);
    const { sprite_id, summary } = (await created.json()) as { sprite_id: string; summary: { width: number } };
    expect(sprite_id).toMatch(/^spr_[A-Za-z0-9_-]{22}$/);
    expect(summary.width).toBe(8);

    const ops = [
      { op: 'add_layer', name: 'ink' },
      { op: 'pixels_grid', target: { layer: 'ink', frame: 0 }, x: 0, y: 0, rows: ['ab', 'ba'], legend: { a: '#ff0000', b: '#0000ff' } },
    ];
    const applied = await fetchWorker(`/v1/sprites/${sprite_id}/ops`, authed(TOKEN_A, { json: { ops, label: 'draw', preview: { scale: 2, rulers: false } } }));
    expect(applied.status).toBe(200);
    const outcome = (await applied.json()) as { result: { applied: number }; preview: { png_base64: string; width: number } };
    expect(outcome.result.applied).toBe(2);
    expect(outcome.preview.width).toBe(16);
    expect([...fromBase64(outcome.preview.png_base64).slice(0, 8)]).toEqual(PNG_SIGNATURE);

    const preview = await fetchWorker(`/v1/sprites/${sprite_id}/preview`, authed(TOKEN_A, { json: { scale: 4 } }));
    expect(preview.status).toBe(200);
    expect(preview.headers.get('content-type')).toBe('image/png');
    // 8 px at scale 4, plus the 7 px left ruler that is on by default from scale 4.
    expect(preview.headers.get('x-image-width')).toBe('39');
    const plain = await fetchWorker(`/v1/sprites/${sprite_id}/preview`, authed(TOKEN_A, { json: { scale: 4, rulers: false } }));
    expect(plain.headers.get('x-image-width')).toBe('32');
    expect([...new Uint8Array(await preview.arrayBuffer()).slice(0, 8)]).toEqual(PNG_SIGNATURE);

    const read = await fetchWorker(`/v1/sprites/${sprite_id}/read`, authed(TOKEN_A, { json: { include: ['structure'] } }));
    expect(read.status).toBe(200);
    expect(((await read.json()) as { summary: { layers: unknown[] } }).summary.layers.length).toBe(2);

    const undo = await fetchWorker(`/v1/sprites/${sprite_id}/undo`, authed(TOKEN_A, { method: 'POST' }));
    expect(await undo.json()).toMatchObject({ undone: true, label: 'draw' });
    const redo = await fetchWorker(`/v1/sprites/${sprite_id}/redo`, authed(TOKEN_A, { method: 'POST' }));
    expect(await redo.json()).toMatchObject({ undone: true, label: 'draw' });
    const history = await fetchWorker(`/v1/sprites/${sprite_id}/read`, authed(TOKEN_A, { json: { include: ['history'] } }));
    expect(await history.json()).toEqual({ history: { labels: ['draw'], cursor: 1, can_undo: true, can_redo: false } });

    const exported = await fetchWorker(`/v1/sprites/${sprite_id}/export`, authed(TOKEN_A, { json: { format: 'png' } }));
    expect(exported.status).toBe(200);
    const { files } = (await exported.json()) as { files: Exported[] };
    expect(files).toHaveLength(1);
    const [file] = files;
    expect(file.mime).toBe('image/png');
    expect(file.url.startsWith(`${BASE}/v1/files/`)).toBe(true);
    const expiresIn = Date.parse(file.expires_at) - Date.now();
    expect(expiresIn).toBeGreaterThan(7 * 24 * 3600 * 1000 - 60_000);
    expect(expiresIn).toBeLessThanOrEqual(7 * 24 * 3600 * 1000);

    // The download needs no API key and returns the exported bytes.
    const download = await fetchWorker(file.url);
    expect(download.status).toBe(200);
    expect(download.headers.get('content-type')).toBe('image/png');
    expect(download.headers.get('content-disposition')).toBe(`attachment; filename="${file.name}"`);
    const bytes = new Uint8Array(await download.arrayBuffer());
    expect(bytes.length).toBe(file.size);
    const stub = env.SPRITE_SESSION.get(env.SPRITE_SESSION.idFromName(`key_a:${sprite_id}`));
    // The Durable Object stores the files itself and returns only metadata: no bytes cross RPC.
    const direct = await stub.exportFiles({ format: 'png' });
    expect(Object.keys(direct[0]!).sort()).toEqual(['mime', 'name', 'path', 'size']);
    expect(direct[0]!.path.startsWith(`exports/key_a/${sprite_id}/exp_`)).toBe(true);
    const stored = await env.FILES.get(direct[0]!.path);
    expect(new Uint8Array(await stored!.arrayBuffer())).toEqual(bytes);
  });

  it('export_over_the_32_mib_rpc_cap_succeeds', async () => {
    // Two frames whose top 320 rows are 62-color noise: as SVG (one rect per run of one color)
    // each frame is about 21 MB, so the export totals over 32 MiB, Workers RPC's message cap, and
    // under the 64 MB export budget. Real sizes: no test-only threshold is involved.
    const id = await createSprite({ width: 1024, height: 1024 });
    const alphabet = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789';
    const legend = Object.fromEntries([...alphabet].map((c, i) => [c, `#${(i * 4).toString(16).padStart(2, '0')}${(255 - i * 3).toString(16).padStart(2, '0')}${(i * 2 + 7).toString(16).padStart(2, '0')}`]));
    let seed = 99;
    const ops: object[] = [{ op: 'add_frame' }];
    for (let frame = 0; frame < 2; frame++) {
      for (let strip = 0; strip < 5; strip++) {
        const rows: string[] = [];
        for (let y = 0; y < 64; y++) {
          const codes = new Array<number>(1024);
          for (let x = 0; x < 1024; x++) {
            seed = (seed * 1103515245 + 12345) & 0x7fffffff;
            codes[x] = alphabet.charCodeAt(seed % alphabet.length);
          }
          rows.push(String.fromCharCode(...codes));
        }
        ops.push({ op: 'pixels_grid', target: { layer: 'Layer 1', frame }, x: 0, y: strip * 64, rows, legend });
      }
    }
    expect((await fetchWorker(`/v1/sprites/${id}/ops`, authed(TOKEN_A, { json: { ops } }))).status).toBe(200);

    const exported = await fetchWorker(`/v1/sprites/${id}/export`, authed(TOKEN_A, { json: { format: 'svg' } }));
    expect(exported.status).toBe(200);
    const { files } = (await exported.json()) as { files: Exported[] };
    expect(files.map((f) => f.name)).toEqual(['Sprite0.svg', 'Sprite1.svg']);
    const total = files.reduce((n, f) => n + f.size, 0);
    expect(total).toBeGreaterThan(32 * 1024 * 1024);
    expect(total).toBeLessThan(64 * 1024 * 1024);
    for (const file of files) {
      const download = await fetchWorker(file.url);
      expect(download.status).toBe(200);
      expect((await download.arrayBuffer()).byteLength).toBe(file.size);
    }
  }, 120_000);

  it('export_over_budget_stores_nothing', async () => {
    // Three such frames pass the 64 MB budget on the third file; the two stored first are deleted.
    const id = await createSprite({ width: 1024, height: 1024 });
    const alphabet = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789';
    const legend = Object.fromEntries([...alphabet].map((c, i) => [c, `#${(i * 4).toString(16).padStart(2, '0')}${(255 - i * 3).toString(16).padStart(2, '0')}${(i * 2 + 7).toString(16).padStart(2, '0')}`]));
    let seed = 7;
    const ops: object[] = [{ op: 'add_frame' }, { op: 'add_frame' }];
    for (let frame = 0; frame < 3; frame++) {
      for (let strip = 0; strip < 6; strip++) {
        const rows: string[] = [];
        for (let y = 0; y < 64; y++) {
          const codes = new Array<number>(1024);
          for (let x = 0; x < 1024; x++) {
            seed = (seed * 1103515245 + 12345) & 0x7fffffff;
            codes[x] = alphabet.charCodeAt(seed % alphabet.length);
          }
          rows.push(String.fromCharCode(...codes));
        }
        ops.push({ op: 'pixels_grid', target: { layer: 'Layer 1', frame }, x: 0, y: strip * 64, rows, legend });
      }
    }
    expect((await fetchWorker(`/v1/sprites/${id}/ops`, authed(TOKEN_A, { json: { ops } }))).status).toBe(200);
    const exported = await fetchWorker(`/v1/sprites/${id}/export`, authed(TOKEN_A, { json: { format: 'svg' } }));
    expect(exported.status).toBe(422);
    expect(await exported.json()).toMatchObject({ code: 'limit_exceeded', details: { what: 'export bytes' } });
    const left = await env.FILES.list({ prefix: `exports/key_a/${id}/` });
    expect(left.objects).toHaveLength(0);
  }, 120_000);

  it('expired_file_token_403', async () => {
    const id = await createSprite();
    const exported = await fetchWorker(`/v1/sprites/${id}/export`, authed(TOKEN_A, { json: { format: 'png' } }));
    const { files } = (await exported.json()) as { files: Exported[] };
    const path = atob(new URL(files[0].url).pathname.split('/').pop()!.split('.')[0].replace(/-/g, '+').replace(/_/g, '/'));
    expect(path.startsWith(`exports/key_a/${id}/`)).toBe(true);

    const expired = await signFileUrl(env, path, new Date(Date.now() - 1000), BASE);
    const res = await fetchWorker(expired);
    expect(res.status).toBe(403);
    expect(await res.json()).toMatchObject({ code: 'forbidden' });
  });

  it('tampered_file_token_403', async () => {
    const id = await createSprite();
    const exported = await fetchWorker(`/v1/sprites/${id}/export`, authed(TOKEN_A, { json: { format: 'png' } }));
    const { files } = (await exported.json()) as { files: Exported[] };
    const url = files[0].url;
    const [pathPart, expPart, sigPart] = new URL(url).pathname.split('/').pop()!.split('.');

    // A changed signature character.
    const flipped = sigPart.slice(0, -2) + (sigPart.at(-2) === 'A' ? 'B' : 'A') + sigPart.at(-1);
    expect((await fetchWorker(`${BASE}/v1/files/${pathPart}.${expPart}.${flipped}`)).status).toBe(403);
    // A later expiry with the old signature.
    expect((await fetchWorker(`${BASE}/v1/files/${pathPart}.${Number(expPart) + 3600}.${sigPart}`)).status).toBe(403);
    // Another path with the old signature.
    const other = btoa(`exports/key_b/${id}/x/Sprite.png`).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    expect((await fetchWorker(`${BASE}/v1/files/${other}.${expPart}.${sigPart}`)).status).toBe(403);
    // Garbage.
    expect((await fetchWorker(`${BASE}/v1/files/not-a-token`)).status).toBe(403);
    // The untouched URL still works.
    expect((await fetchWorker(url)).status).toBe(200);
  });

  it('import_refuses_project_files', async () => {
    // A stored project (magic "SPST") or raw project JSON is the service's storage format, not an import format.
    for (const text of ['SPST\x01not-really-zlib', '{"name":"Sprite","width":4}']) {
      const res = await fetchWorker('/v1/sprites/import', authed(TOKEN_A, { json: { data_base64: btoa(text) } }));
      expect(res.status).toBe(422);
      const body = (await res.json()) as { code: string; message: string; details: { supported: string[] } };
      expect(body.code).toBe('invalid_input');
      expect(body.message).toContain('Supported formats');
      expect(body.details.supported).toContain('aseprite');
    }
  });

  it('upload_then_import_aseprite_fixture', async () => {
    const upload = await fetchWorker('/v1/uploads', authed(TOKEN_A, { body: fromBase64(DURATIONS_ASEPRITE_BASE64), headers: { 'content-type': 'application/octet-stream' } }));
    expect(upload.status).toBe(201);
    const { upload_id, size } = (await upload.json()) as { upload_id: string; size: number };
    expect(upload_id).toMatch(/^upl_[A-Za-z0-9_-]{22}$/);
    expect(size).toBe(fromBase64(DURATIONS_ASEPRITE_BASE64).length);

    const imported = await fetchWorker('/v1/sprites/import', authed(TOKEN_A, { json: { upload_id, spec: { filename: 'durations.aseprite', format: 'aseprite' } } }));
    expect(imported.status).toBe(201);
    const body = (await imported.json()) as { sprite_id: string; summary: { width: number; height: number; frames: number }; warnings: string[] };
    expect(body.summary).toMatchObject({ width: 8, height: 8, frames: 3 });
    expect(Array.isArray(body.warnings)).toBe(true);
    const list = (await (await fetchWorker('/v1/sprites', authed(TOKEN_A))).json()) as { sprites: { sprite_id: string; name: string }[] };
    expect(list.sprites.find((s) => s.sprite_id === body.sprite_id)?.name).toBe('durations');

    // Inline base64 works too.
    const inline = await fetchWorker('/v1/sprites/import', authed(TOKEN_A, { json: { data_base64: DURATIONS_ASEPRITE_BASE64 } }));
    expect(inline.status).toBe(201);
    expect(((await inline.json()) as { summary: { frames: number } }).summary.frames).toBe(3);
  });

  it('palette_file_import_replaces_palette_of_existing_sprite', async () => {
    const id = await createSprite();
    const data_base64 = btoa('ff0000\n00ff00\n0000ff\n');
    const res = await fetchWorker('/v1/sprites/import', authed(TOKEN_A, { json: { data_base64, sprite_id: id, spec: { format: 'palette_hex' } } }));
    expect(res.status).toBe(201);
    expect(await res.json()).toMatchObject({ sprite_id: id, palette_replaced: true, summary: { palette_size: 3 } });
    const undo = await fetchWorker(`/v1/sprites/${id}/undo`, authed(TOKEN_A, { method: 'POST' }));
    expect(await undo.json()).toMatchObject({ undone: true, label: 'import palette' });

    // A palette format needs a sprite, and cannot be placed as a layer.
    const noSprite = await fetchWorker('/v1/sprites/import', authed(TOKEN_A, { json: { data_base64, spec: { format: 'palette_hex' } } }));
    expect(noSprite.status).toBe(422);
    const asLayer = await fetchWorker('/v1/sprites/import', authed(TOKEN_A, { json: { data_base64, sprite_id: id, spec: { format: 'palette_hex' }, as_layer: {} } }));
    expect(asLayer.status).toBe(422);
  });

  it('import_into_existing_sprite_adds_a_layer', async () => {
    const id = await createSprite();
    const res = await fetchWorker('/v1/sprites/import', authed(TOKEN_A, { json: { data_base64: DURATIONS_ASEPRITE_BASE64, sprite_id: id, as_layer: { name: 'pasted', x: 1, y: 1 } } }));
    expect(res.status).toBe(201);
    const body = (await res.json()) as { sprite_id: string; summary: { layers: { name: string }[] }; pasted: { created: { kind: string; name: string }[] } };
    expect(body.sprite_id).toBe(id);
    expect(body.summary.layers.map((l) => l.name)).toEqual(['Layer 1', 'pasted']);
    expect(body.pasted.created).toMatchObject([{ kind: 'layer', name: 'pasted' }]);
    const undo = await fetchWorker(`/v1/sprites/${id}/undo`, authed(TOKEN_A, { method: 'POST' }));
    expect(await undo.json()).toMatchObject({ undone: true, label: 'paste layer' });

    // Copying one sprite into another, and the ways that call can be wrong.
    const other = await createSprite();
    const copy = await fetchWorker('/v1/sprites/import', authed(TOKEN_A, { json: { from_sprite_id: other, sprite_id: id } }));
    expect(copy.status).toBe(201);
    expect(((await copy.json()) as { summary: { layers: unknown[] } }).summary.layers).toHaveLength(2);
    for (const bad of [{ from_sprite_id: other }, { from_sprite_id: id, sprite_id: id }, { from_sprite_id: other, sprite_id: id, data_base64: DURATIONS_ASEPRITE_BASE64 }, { data_base64: DURATIONS_ASEPRITE_BASE64, as_layer: {} }]) {
      expect((await fetchWorker('/v1/sprites/import', authed(TOKEN_A, { json: bad }))).status, JSON.stringify(Object.keys(bad))).toBe(422);
    }
  });

  it('inline_base64_over_256kb_413', async () => {
    const big = new Uint8Array(256 * 1024 + 1);
    let binary = '';
    for (let i = 0; i < big.length; i += 0x8000) binary += String.fromCharCode(...big.subarray(i, i + 0x8000));
    const res = await fetchWorker('/v1/sprites/import', authed(TOKEN_A, { json: { data_base64: btoa(binary) } }));
    expect(res.status).toBe(413);
    expect(await res.json()).toMatchObject({ code: 'limit_exceeded', details: { what: 'request size', max_bytes: 256 * 1024 } });

    // Exactly 256 KB is allowed through to the engine (which then fails to decode zeros).
    const atLimit = await fetchWorker('/v1/sprites/import', authed(TOKEN_A, { json: { data_base64: btoa(binary.slice(0, -1)) } }));
    expect(atLimit.status).not.toBe(413);
  });

  it('upload_over_25mb_413', async () => {
    const res = await fetchWorker('/v1/uploads', authed(TOKEN_A, { body: new Uint8Array(25 * 1024 * 1024 + 1) }));
    expect(res.status).toBe(413);
    expect(await res.json()).toMatchObject({ code: 'limit_exceeded', details: { what: 'request size' } });
    // Refused from the declared length alone, before any of the body is read.
    let pulled = 0;
    const endless = new ReadableStream<Uint8Array>({
      pull(controller) {
        pulled += 1;
        controller.enqueue(new Uint8Array(1024));
      },
    });
    const declared = await createApp().fetch(
      new Request(`${BASE}/v1/uploads`, { ...authed(TOKEN_A, { headers: { 'content-length': String(25 * 1024 * 1024 + 1) } }), method: 'POST', body: endless, duplex: 'half' } as RequestInit),
      env,
      { waitUntil() {}, passThroughOnException() {}, props: {} } as unknown as ExecutionContext,
    );
    expect(declared.status).toBe(413);
    expect(pulled).toBeLessThanOrEqual(1);
  });

  it('upload_streams_into_r2_and_needs_a_length', async () => {
    const bytes = new Uint8Array(3 * 1024 * 1024).map((_, i) => (i * 7) & 0xff);
    const res = await fetchWorker('/v1/uploads', authed(TOKEN_A, { body: bytes }));
    expect(res.status).toBe(201);
    const { upload_id, size } = (await res.json()) as { upload_id: string; size: number };
    expect(size).toBe(bytes.byteLength);
    const stored = await env.FILES.get(`uploads/key_a/${upload_id}`);
    expect(new Uint8Array(await stored!.arrayBuffer())).toEqual(bytes);

    // No Content-Length (a chunked body): 411.
    const ctx = { waitUntil() {}, passThroughOnException() {}, props: {} } as unknown as ExecutionContext;
    const chunked = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new Uint8Array([1, 2, 3]));
        controller.close();
      },
    });
    const missing = await createApp().fetch(new Request(`${BASE}/v1/uploads`, { ...authed(TOKEN_A), method: 'POST', body: chunked, duplex: 'half' } as RequestInit), env, ctx);
    expect(missing.status).toBe(411);
    expect(await missing.json()).toMatchObject({ code: 'length_required' });

    // A body shorter than its declared length is refused and nothing is kept.
    const before = (await env.FILES.list({ prefix: 'uploads/key_a/' })).objects.length;
    const short = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new Uint8Array([1, 2, 3]));
        controller.close();
      },
    });
    const mismatch = await createApp().fetch(
      new Request(`${BASE}/v1/uploads`, { ...authed(TOKEN_A, { headers: { 'content-length': '10' } }), method: 'POST', body: short, duplex: 'half' } as RequestInit),
      env,
      ctx,
    );
    expect(mismatch.status).toBe(422);
    expect(await mismatch.json()).toMatchObject({ code: 'invalid_input' });
    expect((await env.FILES.list({ prefix: 'uploads/key_a/' })).objects.length).toBe(before);
  });

  it('engine_limits_are_422_and_request_size_is_413', async () => {
    const id = await createSprite({ width: 128, height: 128 });
    // An engine limit (a read region over 64x64): the request was fine, the content is not.
    const region = await fetchWorker(`/v1/sprites/${id}/read`, authed(TOKEN_A, { json: { include: ['pixels'], pixels: { target: { layer: 'Layer 1' }, region: { x: 0, y: 0, w: 65, h: 1 } } } }));
    expect(region.status).toBe(422);
    expect(await region.json()).toMatchObject({ code: 'limit_exceeded' });
    const frames = await fetchWorker(`/v1/sprites/${id}/ops`, authed(TOKEN_A, { json: { ops: Array.from({ length: 512 }, () => ({ op: 'add_frame' })) } }));
    expect(frames.status).toBe(422);
    expect(await frames.json()).toMatchObject({ code: 'limit_exceeded', details: { what: 'frames' } });
    // A JSON body over 8 MB is a request too large to accept.
    const big = await fetchWorker(`/v1/sprites/${id}/ops`, authed(TOKEN_A, { body: `{"ops":[],"label":"${'x'.repeat(8 * 1024 * 1024)}"}`, headers: { 'content-type': 'application/json' } }));
    expect(big.status).toBe(413);
    expect(await big.json()).toMatchObject({ code: 'limit_exceeded', details: { what: 'request size', max_bytes: 8 * 1024 * 1024 } });
  });

  it('invalid_op_422_with_op_index', async () => {
    const id = await createSprite();
    const res = await fetchWorker(`/v1/sprites/${id}/ops`, authed(TOKEN_A, { json: { ops: [{ op: 'add_layer', name: 'ok' }, { op: 'no_such_op' }] } }));
    expect(res.status).toBe(422);
    const body = (await res.json()) as { code: string; op_index: number; message: string };
    expect(body.code).toBe('invalid_input');
    expect(body.op_index).toBe(1);

    // Envelope problems are 422 too, with no op index.
    const empty = await fetchWorker(`/v1/sprites/${id}/ops`, authed(TOKEN_A, { json: { ops: [] } }));
    expect(empty.status).toBe(422);
    const notJson = await fetchWorker(`/v1/sprites/${id}/ops`, authed(TOKEN_A, { body: '{oops', headers: { 'content-type': 'application/json' } }));
    expect(notJson.status).toBe(422);
    const badId = await fetchWorker('/v1/sprites/nope/read', authed(TOKEN_A, { json: {} }));
    expect(badId.status).toBe(404);
  });

  it('delete_removes_from_list', async () => {
    const id = await createSprite();
    expect(await listIds()).toContain(id);
    const res = await fetchWorker(`/v1/sprites/${id}`, authed(TOKEN_A, { method: 'DELETE' }));
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ sprite_id: id, deleted: true });
    expect(await listIds()).not.toContain(id);
    const again = await fetchWorker(`/v1/sprites/${id}`, authed(TOKEN_A, { method: 'DELETE' }));
    expect(again.status).toBe(404);
  });
});

describe('schema envelopes', () => {
  type Definition = { properties: Record<string, unknown>; required?: string[] };
  const definitions = (engineSchema as unknown as { definitions: Record<string, Definition> }).definitions;
  const cases = [
    ['CreateSpec', CreateSpecSchema],
    ['ImportSpec', ImportSpecSchema],
    ['PreviewOptions', PreviewOptionsSchema],
    ['ReadRequest', ReadRequestSchema],
    ['ExportOptions', ExportOptionsSchema],
  ] as const;

  it.each(cases)('zod_%s_matches_json_schema', (name, schema) => {
    const def = definitions[name];
    expect(Object.keys(schema.shape).sort()).toEqual(Object.keys(def.properties).sort());
    const shape = schema.shape as Record<string, { safeParse(v: unknown): { success: boolean } }>;
    const required = Object.keys(shape).filter((k) => !shape[k].safeParse(undefined).success);
    expect(required.sort()).toEqual([...(def.required ?? [])].sort());
  });
});
