import { env, exports } from 'cloudflare:workers';
import { describe, expect, it, vi } from 'vitest';
import { createApp, isPublicRoute } from '../app';
import { DEV_KEY_HASH } from '../auth';
import { publicError } from '../errors';
import { EngineError } from '../engine';
import { BASE, TOKEN_A, authed } from './keys';

const DEV_TOKEN = 'sk_dev_local_only_not_a_secret';
const ctx = { waitUntil() {}, passThroughOnException() {}, props: {} } as unknown as ExecutionContext;
const fetchWith = (overrides: Partial<Env>, path: string, init?: RequestInit) => createApp().fetch(new Request(`${BASE}${path}`, init), { ...env, ...overrides }, ctx);

describe('security', () => {
  it('every_non_exempt_route_needs_a_token', async () => {
    const routes = createApp().routes;
    const paths = new Set<string>();
    for (const route of routes) {
      // Concrete routes only; middleware patterns end in `*`.
      if (route.path.includes('*')) continue;
      paths.add(`${route.method} ${route.path}`);
    }
    expect(paths.size).toBeGreaterThan(10);
    const checked: string[] = [];
    for (const entry of paths) {
      const [method, pattern] = entry.split(' ');
      const path = pattern.replace(':id', 'spr_AAAAAAAAAAAAAAAAAAAAAA').replace(':token', 'abc.123.def');
      const verb = method === 'ALL' ? 'POST' : method;
      if (isPublicRoute(verb, path)) {
        expect(['/api/health', '/v1/files/abc.123.def']).toContain(path);
        continue;
      }
      const res = await exports.default.fetch(`${BASE}${path}`, { method: verb, headers: { 'content-type': 'application/json' }, body: verb === 'GET' || verb === 'HEAD' ? undefined : '{}' });
      expect(res.status, entry).toBe(401);
      checked.push(entry);
    }
    expect(checked).toEqual(expect.arrayContaining(['POST /v1/sprites', 'GET /v1/sprites', 'POST /v1/uploads', 'ALL /mcp']));
    // Unknown paths under /v1 are denied too, before any 404.
    expect((await exports.default.fetch(`${BASE}/v1/nope`)).status).toBe(401);
    expect((await exports.default.fetch(`${BASE}/v1/files`)).status).toBe(401);
    expect((await exports.default.fetch(`${BASE}/v1/files/a/b`)).status).toBe(401);
    expect((await exports.default.fetch(`${BASE}/mcp/anything`, { method: 'POST' })).status).toBe(401);
    // The exempt routes work without one.
    expect((await exports.default.fetch(`${BASE}/api/health`)).status).toBe(200);
    expect((await exports.default.fetch(`${BASE}/v1/files/abc.123.def`)).status).toBe(403);
  });

  it('short_file_url_secret_refuses_requests', async () => {
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      for (const secret of [undefined, '', 'x'.repeat(31)]) {
        const res = await fetchWith({ FILE_URL_SECRET: secret as unknown as string }, '/api/health');
        expect(res.status).toBe(500);
        const body = (await res.json()) as { code: string; message: string };
        expect(body.code).toBe('internal');
        expect(body.message).not.toContain('x'.repeat(8));
      }
      expect(log.mock.calls.some(([line]) => String(line).includes('file_url_secret_too_short'))).toBe(true);
      expect((await fetchWith({ FILE_URL_SECRET: 'y'.repeat(32) }, '/api/health')).status).toBe(200);
    } finally {
      log.mockRestore();
    }
  });

  it('dev_key_refused_without_local_dev', async () => {
    const apiKeys = JSON.stringify({ dev: DEV_KEY_HASH });
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const refused = await fetchWith({ API_KEYS: apiKeys, LOCAL_DEV: undefined }, '/v1/sprites', authed(DEV_TOKEN));
      expect(refused.status).toBe(401);
      const prod = await fetchWith({ API_KEYS: apiKeys, LOCAL_DEV: '0' }, '/v1/sprites', authed(DEV_TOKEN));
      expect(prod.status).toBe(401);
      expect(log.mock.calls.some(([line]) => String(line).includes('dev_key_refused'))).toBe(true);
    } finally {
      log.mockRestore();
    }
    const allowed = await fetchWith({ API_KEYS: apiKeys, LOCAL_DEV: '1' }, '/v1/sprites', authed(DEV_TOKEN));
    expect(allowed.status).toBe(200);
    // The test config sets LOCAL_DEV=1, as .dev.vars.example does.
    expect(env.LOCAL_DEV).toBe('1');
  });

  it('public_error_hides_internal_details', () => {
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const raw = publicError(new Error('SQLITE_CORRUPT at /var/secret/path'), 'test');
      expect(raw.code).toBe('internal');
      expect(raw.message).not.toContain('SQLITE');
      expect(JSON.stringify(raw.toJSON())).not.toContain('secret');
      expect(log.mock.calls.some(([line]) => String(line).includes('SQLITE_CORRUPT'))).toBe(true);

      const wrapped = publicError(new EngineError('internal', 'The sprite engine trapped: unreachable', undefined, { trap: true }), 'test');
      expect(wrapped.message).not.toContain('unreachable');
      const unknownCode = publicError(JSON.stringify({ code: 'brand_new', message: 'engine detail' }), 'test');
      expect(unknownCode.code).toBe('internal');
      expect(unknownCode.message).not.toContain('engine detail');

      // Known non-internal codes pass through untouched.
      const known = new EngineError('layer_not_found', 'No layer "ink".', 2, { layers: [] });
      expect(publicError(known, 'test')).toBe(known);
    } finally {
      log.mockRestore();
    }
  });

  it('internal_failure_in_http_is_generic', async () => {
    const throwingFiles = new Proxy(env.FILES, {
      get(target, prop) {
        if (prop === 'put') return () => Promise.reject(new Error('r2 exploded at bucket internals'));
        return Reflect.get(target, prop);
      },
    });
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      // A Request built in process carries no Content-Length unless given one; real HTTP uploads send it.
      const res = await fetchWith({ FILES: throwingFiles }, '/v1/uploads', authed(TOKEN_A, { body: new Uint8Array([1, 2, 3]), headers: { 'content-length': '3' } }));
      expect(res.status).toBe(500);
      const text = await res.text();
      expect(text).not.toContain('exploded');
      expect(JSON.parse(text)).toMatchObject({ code: 'internal' });
      expect(log.mock.calls.some(([line]) => String(line).includes('exploded'))).toBe(true);
    } finally {
      log.mockRestore();
    }
  });

  it('internal_preview_error_is_generic', async () => {
    // A Durable Object whose edit succeeds but whose preview failed with an internal error carrying raw detail.
    const summary = { width: 8, height: 8, color_mode: 'rgba', frames: 1, layers: [], tags: [], palette_size: 32, cel_bytes: 0 };
    const outcome = { result: { applied: 1, summary, created: [] }, preview_error: { code: 'internal', message: 'png encoder panicked at src/render.rs:42' } };
    const fakeSessions = { idFromName: (name: string) => name, get: () => ({ apply: async () => outcome }) } as unknown as Env['SPRITE_SESSION'];
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const body = { ops: [{ op: 'add_frame' }], preview: true };
      const http = await fetchWith({ SPRITE_SESSION: fakeSessions }, '/v1/sprites/spr_AAAAAAAAAAAAAAAAAAAAAA/ops', authed(TOKEN_A, { json: body }));
      expect(http.status).toBe(200);
      const json = (await http.json()) as { result: { applied: number }; preview_error: { code: string; message: string; details: { error_id: string } } };
      expect(json.result.applied).toBe(1);
      expect(json.preview_error.code).toBe('internal');
      expect(json.preview_error.message).not.toContain('panicked');
      expect(json.preview_error.details.error_id).toMatch(/^err_/);

      const rpc = { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'apply_ops', arguments: { sprite_id: 'spr_AAAAAAAAAAAAAAAAAAAAAA', ...body } } };
      const mcp = await fetchWith({ SPRITE_SESSION: fakeSessions }, '/mcp', authed(TOKEN_A, { json: rpc, headers: { accept: 'application/json, text/event-stream' } }));
      const text = JSON.stringify(await mcp.json());
      expect(text).toContain('preview failed');
      expect(text).not.toContain('panicked');
      expect(log.mock.calls.some(([line]) => String(line).includes('panicked'))).toBe(true);
    } finally {
      log.mockRestore();
    }
  });

  it('file_token_expiry_with_leading_zero_403', async () => {
    const created = await exports.default.fetch(`${BASE}/v1/sprites`, authed(TOKEN_A, { json: { width: 4, height: 4 } }));
    const { sprite_id } = (await created.json()) as { sprite_id: string };
    const exported = await exports.default.fetch(`${BASE}/v1/sprites/${sprite_id}/export`, authed(TOKEN_A, { json: { format: 'png' } }));
    const { files } = (await exported.json()) as { files: { url: string }[] };
    const url = new URL(files[0].url);
    expect((await exports.default.fetch(url.href)).status).toBe(200);
    const [pathPart, expPart, sigPart] = url.pathname.split('/').pop()!.split('.');
    const padded = `${url.origin}/v1/files/${pathPart}.0${expPart}.${sigPart}`;
    expect((await exports.default.fetch(padded)).status).toBe(403);
  });
});
