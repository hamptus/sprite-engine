import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import worker from './index';

function createMockEnv(): Env {
  return {
    ASSETS: {
      fetch: async (input: RequestInfo | URL) => {
        const url = typeof input === 'string' ? input : input instanceof URL ? input.toString() : input.url;
        if (url.endsWith('.wasm')) {
          return new Response(new Uint8Array([0x00, 0x61, 0x73, 0x6d]), {
            status: 200,
            headers: { 'Content-Type': 'application/octet-stream' },
          });
        }
        return new Response('<!doctype html><html><body>SpriteStudio</body></html>', {
          status: 200,
          headers: { 'Content-Type': 'text/html; charset=utf-8' },
        });
      },
    } as unknown as Fetcher,
  };
}

describe('SpriteStudio Hono Cloudflare Worker', () => {
  it('serves /api/health with engine metadata and security headers', async () => {
    const req = new Request('https://spritestudio.example/api/health');
    const res = await worker.fetch(req, createMockEnv(), {
      waitUntil: () => {},
      passThroughOnException: () => {},
    } as unknown as ExecutionContext);

    expect(res.status).toBe(200);
    expect(res.headers.get('X-Content-Type-Options')).toBe('nosniff');
    expect(res.headers.get('X-Frame-Options')).toBe('SAMEORIGIN');
    expect(res.headers.get('Permissions-Policy')).toContain('camera=()');
    const body = (await res.json()) as { status: string; offlineCapable: boolean; engine: string };
    expect(body.status).toBe('ok');
    expect(body.offlineCapable).toBe(true);
    expect(body.engine).toBe('rust-wasm');
  });

  it('serves /api/presets/palettes catalog', async () => {
    const req = new Request('https://spritestudio.example/api/presets/palettes');
    const res = await worker.fetch(req, createMockEnv(), {
      waitUntil: () => {},
      passThroughOnException: () => {},
    } as unknown as ExecutionContext);

    expect(res.status).toBe(200);
    const body = (await res.json()) as { palettes: Array<{ id: string; name: string }> };
    expect(body.palettes.some((p) => p.id === 'pico-8')).toBe(true);
    expect(body.palettes.some((p) => p.id === 'endesga-32')).toBe(true);
  });

  it('delegates static assets and enforces application/wasm MIME type on .wasm files', async () => {
    const req = new Request('https://spritestudio.example/assets/sprite_wasm_bg.wasm');
    const res = await worker.fetch(req, createMockEnv(), {
      waitUntil: () => {},
      passThroughOnException: () => {},
    } as unknown as ExecutionContext);

    expect(res.status).toBe(200);
    expect(res.headers.get('Content-Type')).toBe('application/wasm');
    expect(res.headers.get('Permissions-Policy')).toContain('microphone=()');
  });

  it('ships Cloudflare static asset _headers rules for edge-served bundles and WASM', () => {
    const headersFile = readFileSync(resolve(process.cwd(), 'public/_headers'), 'utf8');
    expect(headersFile).toContain('X-Content-Type-Options: nosniff');
    expect(headersFile).toContain('Permissions-Policy: camera=(), microphone=(), geolocation=()');
    expect(headersFile).toContain('Content-Type: application/wasm');
    expect(headersFile).toContain('Cache-Control: public, max-age=31536000, immutable');
  });
});
