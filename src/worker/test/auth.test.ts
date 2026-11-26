import { env, exports } from 'cloudflare:workers';
import { Hono } from 'hono';
import { describe, expect, it } from 'vitest';
import { apiKeyAuth, type AuthVariables } from '../auth';
import { BASE, TOKEN_A, TOKEN_B, authed } from './keys';

const fetchWorker = (path: string, init?: RequestInit) => exports.default.fetch(`${BASE}${path}`, init);

describe('apiKeyAuth', () => {
  it('missing_token_401', async () => {
    const res = await fetchWorker('/v1/sprites');
    expect(res.status).toBe(401);
    expect(await res.json()).toMatchObject({ code: 'unauthorized' });

    const notBearer = await fetchWorker('/v1/sprites', { headers: { authorization: 'Basic abc' } });
    expect(notBearer.status).toBe(401);
  });

  it('wrong_token_401', async () => {
    const res = await fetchWorker('/v1/sprites', authed('sk_test_wrong'));
    expect(res.status).toBe(401);
    const body = (await res.json()) as { code: string; message: string };
    expect(body.code).toBe('unauthorized');
    // The token is never echoed back.
    expect(body.message).not.toContain('sk_test_wrong');
  });

  it('valid_token_sets_key_id', async () => {
    const app = new Hono<{ Bindings: Env; Variables: AuthVariables }>();
    app.use('*', apiKeyAuth());
    app.get('/whoami', (c) => c.json({ keyId: c.var.keyId }));

    const a = await app.request('/whoami', authed(TOKEN_A), env);
    expect(a.status).toBe(200);
    expect(await a.json()).toEqual({ keyId: 'key_a' });
    const b = await app.request('/whoami', { headers: { authorization: `bearer ${TOKEN_B}` } }, env);
    expect(await b.json()).toEqual({ keyId: 'key_b' });
  });

  it('key_isolation', async () => {
    const created = await fetchWorker('/v1/sprites', authed(TOKEN_A, { json: { width: 8, height: 8, name: 'mine' } }));
    expect(created.status).toBe(201);
    const { sprite_id } = (await created.json()) as { sprite_id: string };

    // Key A sees it.
    const listA = (await (await fetchWorker('/v1/sprites', authed(TOKEN_A))).json()) as { sprites: { sprite_id: string }[] };
    expect(listA.sprites.map((s) => s.sprite_id)).toContain(sprite_id);

    // Key B cannot read, edit, export, list, or delete it.
    const readB = await fetchWorker(`/v1/sprites/${sprite_id}/read`, authed(TOKEN_B, { json: {} }));
    expect(readB.status).toBe(404);
    expect(await readB.json()).toMatchObject({ code: 'sprite_not_found' });
    const opsB = await fetchWorker(`/v1/sprites/${sprite_id}/ops`, authed(TOKEN_B, { json: { ops: [{ op: 'add_layer', name: 'x' }] } }));
    expect(opsB.status).toBe(404);
    const exportB = await fetchWorker(`/v1/sprites/${sprite_id}/export`, authed(TOKEN_B, { json: { format: 'png' } }));
    expect(exportB.status).toBe(404);
    const deleteB = await fetchWorker(`/v1/sprites/${sprite_id}`, authed(TOKEN_B, { method: 'DELETE' }));
    expect(deleteB.status).toBe(404);
    const listB = (await (await fetchWorker('/v1/sprites', authed(TOKEN_B))).json()) as { sprites: { sprite_id: string }[] };
    expect(listB.sprites.map((s) => s.sprite_id)).not.toContain(sprite_id);

    // Key B cannot import key A's upload either.
    const upload = await fetchWorker('/v1/uploads', authed(TOKEN_A, { body: new Uint8Array([1, 2, 3]) }));
    const { upload_id } = (await upload.json()) as { upload_id: string };
    const importB = await fetchWorker('/v1/sprites/import', authed(TOKEN_B, { json: { upload_id } }));
    expect(importB.status).toBe(404);
    expect(await importB.json()).toMatchObject({ code: 'upload_not_found' });

    // Still there for key A.
    const readA = await fetchWorker(`/v1/sprites/${sprite_id}/read`, authed(TOKEN_A, { json: {} }));
    expect(readA.status).toBe(200);
  });
});
