// The JSON HTTP API under `/v1`. Routes are thin: they read the body (with size limits enforced while streaming), call the shared service layer, and map `EngineError` codes to HTTP statuses. Every route needs an API key except `GET /v1/files/:token`, whose signed token is the credential. The key is checked by the default-deny middleware in `app.ts`; this app also refuses any keyed route that reaches it without a key id.

import { Hono, type Context } from 'hono';
import type { AuthVariables } from './auth';
import { EngineError, REQUEST_SIZE_LIMIT, requestTooLarge } from './engine';
import { publicError } from './errors';
import { bytesToBase64 } from './encoding';
import { MAX_UPLOAD_BYTES, putUpload, safeFileName, uploadTooLarge, verifyFileToken } from './files';
import * as service from './service';

/** Largest JSON request body (8 MB): room for a batch of full-canvas pixel grids. */
export const MAX_JSON_BYTES = 8 * 1024 * 1024;

type AppEnv = { Bindings: Env; Variables: AuthVariables };

/** HTTP status for an error. `limit_exceeded` is 413 for a request too large to accept and 422 for every engine limit. Engine errors not listed here are 400. */
export function statusFor(err: EngineError): 400 | 401 | 403 | 404 | 411 | 413 | 422 | 500 {
  switch (err.code) {
    case 'invalid_input':
      return 422;
    case 'sprite_not_found':
    case 'upload_not_found':
    case 'not_found':
      return 404;
    case 'limit_exceeded':
      return (err.details as { what?: unknown } | undefined)?.what === REQUEST_SIZE_LIMIT ? 413 : 422;
    case 'unauthorized':
      return 401;
    case 'forbidden':
      return 403;
    case 'length_required':
      return 411;
    case 'internal':
      return 500;
    default:
      return 400;
  }
}

/** Builds the `/v1` app. Mount it with `app.route('/v1', createV1())`. */
export function createV1(): Hono<AppEnv> {
  const v1 = new Hono<AppEnv>();

  v1.onError((err, c) => {
    // The route pattern, not the path, goes in the log: a file path holds a download token.
    const e = publicError(err, c.req.routePath);
    return c.json(e.toJSON(), statusFor(e));
  });
  v1.notFound((c) => c.json(new EngineError('not_found', `No route ${c.req.method} ${c.req.path}.`).toJSON(), 404));

  // Public: the signed token is the credential.
  v1.get('/files/:token', async (c) => {
    const token = await verifyFileToken(c.env, c.req.param('token'));
    if (!token) {
      return c.json(new EngineError('forbidden', 'This download link is invalid or has expired. Export the sprite again for a new link.').toJSON(), 403);
    }
    const object = await c.env.FILES.get(token.path);
    if (!object) return c.json(new EngineError('not_found', 'This file no longer exists. Export the sprite again.').toJSON(), 404);
    const name = safeFileName(token.path.slice(token.path.lastIndexOf('/') + 1));
    return new Response(object.body, {
      headers: {
        'content-type': object.httpMetadata?.contentType ?? 'application/octet-stream',
        'content-length': String(object.size),
        'content-disposition': `attachment; filename="${name}"`,
        'cache-control': 'private, no-transform',
        'x-content-type-options': 'nosniff',
      },
    });
  });

  // Everything else needs the key id set by the authentication middleware in `app.ts`.
  v1.use('*', async (c, next) => {
    if (!c.var.keyId) return c.json(new EngineError('unauthorized', 'Missing API key. Send it as "Authorization: Bearer <token>".').toJSON(), 401, { 'www-authenticate': 'Bearer' });
    await next();
  });

  // Streamed straight into R2, so the declared length is required: it sets the R2 object size and lets an oversized file be refused before any of it is read.
  v1.post('/uploads', async (c) => {
    const length = declaredLength(c.req.raw);
    if (length === undefined) {
      throw new EngineError('length_required', `Uploads need a Content-Length header giving the file size in bytes (at most ${MAX_UPLOAD_BYTES}).`, undefined, { max_bytes: MAX_UPLOAD_BYTES });
    }
    if (length > MAX_UPLOAD_BYTES) throw uploadTooLarge();
    const uploadId = await service.call(() => putUpload(c.env, c.var.keyId, c.req.raw.body, length));
    return c.json({ upload_id: uploadId, size: length }, 201);
  });

  v1.post('/sprites', async (c) => c.json(await service.createSprite(c.env, c.var.keyId, await readJson(c)), 201));
  v1.get('/sprites', async (c) => c.json({ sprites: await service.listSprites(c.env, c.var.keyId) }));
  v1.post('/sprites/import', async (c) => c.json(await service.importSprite(c.env, c.var.keyId, await readJson(c)), 201));

  v1.delete('/sprites/:id', async (c) => {
    const spriteId = c.req.param('id');
    await service.deleteSprite(c.env, c.var.keyId, spriteId);
    return c.json({ sprite_id: spriteId, deleted: true });
  });

  v1.post('/sprites/:id/ops', async (c) => {
    const outcome = await service.applyOps(c.env, c.var.keyId, c.req.param('id'), await readJson(c));
    const { preview, ...rest } = outcome;
    return c.json({ ...rest, ...(preview && { preview: { png_base64: bytesToBase64(preview.png), width: preview.width, height: preview.height, scale: preview.scale, frames: preview.frames } }) });
  });

  v1.post('/sprites/:id/undo', async (c) => c.json(await service.undo(c.env, c.var.keyId, c.req.param('id'))));
  v1.post('/sprites/:id/redo', async (c) => c.json(await service.redo(c.env, c.var.keyId, c.req.param('id'))));

  v1.post('/sprites/:id/preview', async (c) => {
    const image = await service.preview(c.env, c.var.keyId, c.req.param('id'), await readJson(c));
    return new Response(image.png, {
      headers: {
        'content-type': 'image/png',
        'cache-control': 'no-store',
        'x-image-width': String(image.width),
        'x-image-height': String(image.height),
        'x-image-scale': String(image.scale),
        'x-image-frames': image.frames.join(','),
      },
    });
  });

  v1.post('/sprites/:id/read', async (c) => c.json(await service.read(c.env, c.var.keyId, c.req.param('id'), await readJson(c))));

  v1.post('/sprites/:id/export', async (c) => {
    const files = await service.exportSprite(c.env, c.var.keyId, c.req.param('id'), await readJson(c), new URL(c.req.url).origin);
    return c.json({ files });
  });

  return v1;
}

/** The request's `Content-Length` as a whole number of bytes, or undefined when it is missing or malformed. */
function declaredLength(req: Request): number | undefined {
  const header = req.headers.get('content-length');
  if (header === null || !/^\d{1,16}$/.test(header.trim())) return undefined;
  return Number(header.trim());
}

/** Reads a JSON body of at most `MAX_JSON_BYTES`. An empty body is `{}`. */
async function readJson(c: Context<AppEnv>): Promise<unknown> {
  const bytes = await readBody(c.req.raw, MAX_JSON_BYTES, () => requestTooLarge(`JSON request bodies may be at most ${MAX_JSON_BYTES} bytes.`, MAX_JSON_BYTES));
  const text = new TextDecoder().decode(bytes);
  if (text.trim() === '') return {};
  try {
    return JSON.parse(text);
  } catch {
    throw new EngineError('invalid_input', 'The request body is not valid JSON.');
  }
}

/**
 * Reads a request body, refusing it once it passes `max` bytes: up front from `Content-Length` when sent, otherwise while streaming, so an oversized body is never fully buffered.
 */
async function readBody(req: Request, max: number, tooLarge: () => EngineError): Promise<Uint8Array> {
  const declared = Number(req.headers.get('content-length'));
  if (Number.isFinite(declared) && declared > max) throw tooLarge();
  if (!req.body) return new Uint8Array(0);
  const reader = req.body.getReader();
  const parts: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > max) {
      await reader.cancel();
      throw tooLarge();
    }
    parts.push(value);
  }
  const out = new Uint8Array(total);
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.byteLength;
  }
  return out;
}
