// Files in R2 (binding `FILES`):
//   uploads/<keyId>/<uploadId>                         raw uploads, read only by the same key
//   exports/<keyId>/<spriteId>/<exportId>/<name>       export files, downloaded by signed URL
// Paths are built only from the authenticated key id and validated ids, so a key can never name another key's objects. R2 lifecycle rules (README) delete uploads after 1 day and exports after 7 days; signed URLs expire after 7 days on their own. Previews are never stored.
//
// A download token is `<base64url(path)>.<expires_at unix seconds>.<base64url(HMAC-SHA256)>`, where the HMAC (keyed with `FILE_URL_SECRET`) covers `path|expires_at`.

import { EngineError } from './engine';
import { base64UrlDecode, base64UrlEncode, randomId } from './encoding';
import type { ExportFile } from './sprite-session';

/** Largest upload, in bytes (25 MB). */
export const MAX_UPLOAD_BYTES = 25 * 1024 * 1024;
/** Signed export URLs expire this long after the export (7 days). */
export const EXPORT_TTL_MS = 7 * 24 * 60 * 60 * 1000;
/** `upl_` + 16 random bytes in URL-safe base64. */
export const UPLOAD_ID_PATTERN = /^upl_[A-Za-z0-9_-]{22}$/;

/** One stored export file, as returned to callers. */
export interface ExportedFile {
  name: string;
  mime: string;
  /** Size in bytes. */
  size: number;
  /** Signed download URL; needs no API key. */
  url: string;
  /** ISO time after which `url` stops working. */
  expires_at: string;
}

/** A verified download token. */
export interface FileToken {
  path: string;
  expiresAt: Date;
}

/** Stores an upload and returns its id. Over `MAX_UPLOAD_BYTES` fails with `limit_exceeded`. */
export async function putUpload(env: Pick<Env, 'FILES'>, keyId: string, bytes: Uint8Array): Promise<string> {
  if (bytes.byteLength > MAX_UPLOAD_BYTES) throw uploadTooLarge();
  const uploadId = randomId('upl_');
  await env.FILES.put(uploadPath(keyId, uploadId), bytes, { customMetadata: { key_id: keyId } });
  return uploadId;
}

/** Reads one of this key's uploads. Another key's upload, an unknown id, or an expired one gives `upload_not_found`. */
export async function takeUpload(env: Pick<Env, 'FILES'>, keyId: string, uploadId: string): Promise<Uint8Array> {
  const object = UPLOAD_ID_PATTERN.test(uploadId) ? await env.FILES.get(uploadPath(keyId, uploadId)) : null;
  if (!object) {
    throw new EngineError('upload_not_found', `No upload "${uploadId}" for this API key. Uploads last 1 day; upload the file again with POST /v1/uploads.`);
  }
  return new Uint8Array(await object.arrayBuffer());
}

/** Deletes one of this key's uploads (after it has been imported). Unknown ids are ignored. */
export async function deleteUpload(env: Pick<Env, 'FILES'>, keyId: string, uploadId: string): Promise<void> {
  if (UPLOAD_ID_PATTERN.test(uploadId)) await env.FILES.delete(uploadPath(keyId, uploadId));
}

/**
 * Stores export files under a new export id and returns them with signed download URLs on `origin` (such as `https://sprites.example.com`), valid for `EXPORT_TTL_MS`.
 */
export async function putExport(
  env: Pick<Env, 'FILES' | 'FILE_URL_SECRET'>,
  keyId: string,
  spriteId: string,
  files: ExportFile[],
  origin: string,
): Promise<ExportedFile[]> {
  const exportId = randomId('exp_', 12);
  // Whole seconds, so the ISO time equals the signed value.
  const expiresAt = new Date(Math.floor((Date.now() + EXPORT_TTL_MS) / 1000) * 1000);
  const used = new Set<string>();
  return Promise.all(
    files.map(async (file) => {
      const name = uniqueName(safeFileName(file.name), used);
      const path = `exports/${keyId}/${spriteId}/${exportId}/${name}`;
      await env.FILES.put(path, file.bytes, { httpMetadata: { contentType: file.mime }, customMetadata: { key_id: keyId, sprite_id: spriteId } });
      return { name, mime: file.mime, size: file.bytes.byteLength, url: await signFileUrl(env, path, expiresAt, origin), expires_at: expiresAt.toISOString() };
    }),
  );
}

/** The download URL for `path`, valid until `expiresAt` (rounded down to a whole second). */
export async function signFileUrl(env: Pick<Env, 'FILE_URL_SECRET'>, path: string, expiresAt: Date, origin: string): Promise<string> {
  const expires = Math.floor(expiresAt.getTime() / 1000);
  const signature = new Uint8Array(await crypto.subtle.sign('HMAC', await hmacKey(env), signedText(path, expires)));
  const token = `${base64UrlEncode(new TextEncoder().encode(path))}.${expires}.${base64UrlEncode(signature)}`;
  return `${origin.replace(/\/+$/, '')}/v1/files/${token}`;
}

/**
 * Checks a download token. Returns its path when the signature is valid (compared in constant time by `crypto.subtle.verify`), the path is an export, and it has not expired; otherwise undefined.
 */
export async function verifyFileToken(env: Pick<Env, 'FILE_URL_SECRET'>, token: string, now = Date.now()): Promise<FileToken | undefined> {
  const parts = token.split('.');
  if (parts.length !== 3 || !/^[1-9]\d{0,11}$/.test(parts[1])) return undefined;
  const pathBytes = base64UrlDecode(parts[0]);
  const signature = base64UrlDecode(parts[2]);
  if (!pathBytes || !signature || signature.byteLength !== 32) return undefined;
  let path: string;
  try {
    path = new TextDecoder('utf-8', { fatal: true, ignoreBOM: false }).decode(pathBytes);
  } catch {
    return undefined;
  }
  const expires = Number(parts[1]);
  const valid = await crypto.subtle.verify('HMAC', await hmacKey(env), signature, signedText(path, expires));
  if (!valid || !path.startsWith('exports/') || expires * 1000 <= now) return undefined;
  return { path, expiresAt: new Date(expires * 1000) };
}

/**
 * A file name safe for an R2 path segment and a `Content-Disposition` header: letters, digits, `.`, `_`, `-`, and spaces, no leading dots, at most 128 characters.
 */
export function safeFileName(name: string): string {
  const cleaned = name
    .replace(/[^A-Za-z0-9._ -]/g, '_')
    .replace(/^[.\s]+/, '')
    .trim()
    .slice(0, 128);
  return cleaned === '' ? 'file' : cleaned;
}

function uniqueName(name: string, used: Set<string>): string {
  let candidate = name;
  for (let n = 2; used.has(candidate); n++) {
    const dot = name.lastIndexOf('.');
    candidate = dot > 0 ? `${name.slice(0, dot)}-${n}${name.slice(dot)}` : `${name}-${n}`;
  }
  used.add(candidate);
  return candidate;
}

function uploadPath(keyId: string, uploadId: string): string {
  return `uploads/${keyId}/${uploadId}`;
}

function signedText(path: string, expires: number): Uint8Array {
  return new TextEncoder().encode(`${path}|${expires}`);
}

let cachedSecret: string | undefined;
let cachedKey: Promise<CryptoKey> | undefined;

function hmacKey(env: Pick<Env, 'FILE_URL_SECRET'>): Promise<CryptoKey> {
  const secret = env.FILE_URL_SECRET;
  if (!secret) throw new EngineError('internal', 'Server misconfiguration: FILE_URL_SECRET is not set.');
  if (secret !== cachedSecret || !cachedKey) {
    cachedSecret = secret;
    cachedKey = crypto.subtle.importKey('raw', new TextEncoder().encode(secret), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign', 'verify']);
  }
  return cachedKey;
}

/** The `limit_exceeded` error for an upload over `MAX_UPLOAD_BYTES`. */
export function uploadTooLarge(): EngineError {
  return new EngineError('limit_exceeded', `Uploads may be at most ${MAX_UPLOAD_BYTES} bytes (25 MB).`, undefined, { max_bytes: MAX_UPLOAD_BYTES });
}
