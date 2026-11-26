// Files in R2 (binding `FILES`):
//   uploads/<keyId>/<uploadId>                         raw uploads, read only by the same key
//   exports/<keyId>/<spriteId>/<exportId>/<name>       export files, downloaded by signed URL
// Paths are built only from the authenticated key id and validated ids, so a key can never name another key's objects. Export files are written by the sprite's Durable Object (named from the authenticated key id), and the Worker signs a URL only for paths under the caller's own key. R2 lifecycle rules (README) delete uploads after 1 day and exports after 7 days; signed URLs expire after 7 days on their own. Previews are never stored.
//
// A download token is `<base64url(path)>.<expires_at unix seconds>.<base64url(HMAC-SHA256)>`, where the HMAC (keyed with `FILE_URL_SECRET`) covers `path|expires_at`.

import { EngineError, requestTooLarge } from './engine';
import { base64UrlDecode, base64UrlEncode, randomId } from './encoding';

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

/**
 * Streams an upload of exactly `length` bytes (its declared `Content-Length`) into R2 and returns its id, so the file is never buffered in the Worker. Over `MAX_UPLOAD_BYTES` fails with `limit_exceeded` before reading anything; a body that is shorter or longer than `length` fails with `invalid_input` and stores nothing.
 */
export async function putUpload(env: Pick<Env, 'FILES'>, keyId: string, body: ReadableStream<Uint8Array> | null, length: number): Promise<string> {
  if (length > MAX_UPLOAD_BYTES) throw uploadTooLarge();
  const uploadId = randomId('upl_');
  const path = uploadPath(keyId, uploadId);
  const options = { customMetadata: { key_id: keyId } };
  if (!body || length === 0) {
    if (length !== 0) throw lengthMismatch();
    await env.FILES.put(path, new Uint8Array(0), options);
    return uploadId;
  }
  // R2 needs a stream of known length; FixedLengthStream also fails the write if the body runs long or short.
  const { readable, writable } = new FixedLengthStream(length);
  let received = 0;
  let bodyEnded = false;
  const counter = new TransformStream<Uint8Array, Uint8Array>({
    transform(chunk, controller) {
      received += chunk.byteLength;
      controller.enqueue(chunk);
    },
    flush() {
      bodyEnded = true;
    },
  });
  const abort = new AbortController();
  const put = env.FILES.put(path, readable, options);
  // If R2 gives up first, stop reading the body instead of waiting on a stream nobody reads.
  put.catch(() => abort.abort());
  const [stored, piped] = await Promise.allSettled([put, body.pipeThrough(counter).pipeTo(writable, { signal: abort.signal })]);
  if (stored.status === 'fulfilled' && piped.status === 'fulfilled') return uploadId;
  if (received > length || (bodyEnded && received !== length)) {
    await env.FILES.delete(path).catch(() => {});
    throw lengthMismatch();
  }
  throw stored.status === 'rejected' ? stored.reason : (piped as PromiseRejectedResult).reason;
}

function lengthMismatch(): EngineError {
  return new EngineError('invalid_input', 'The upload body did not match its Content-Length header. Send the file bytes exactly as declared.');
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

/** One export file stored in R2, before its download URL is signed. */
export interface StoredExportFile {
  name: string;
  mime: string;
  /** Size in bytes. */
  size: number;
  /** R2 path: `exports/<keyId>/<spriteId>/<exportId>/<name>`. */
  path: string;
}

/**
 * Stores the files of one export in R2 under a new export id, one at a time, so the caller can make and drop each file before the next. The sprite's Durable Object uses it, so export bytes never cross Workers RPC (whose messages are capped at 32 MiB).
 */
export class ExportWriter {
  readonly exportId = randomId('exp_', 12);
  readonly stored: StoredExportFile[] = [];
  private readonly used = new Set<string>();

  constructor(
    private readonly env: Pick<Env, 'FILES'>,
    private readonly keyId: string,
    private readonly spriteId: string,
  ) {}

  /** Stores one whole file and returns its metadata. */
  async put(file: { name: string; mime: string; bytes: Uint8Array }): Promise<StoredExportFile> {
    const { name, path } = this.place(file.name);
    await this.env.FILES.put(path, file.bytes, this.options(file.mime));
    return this.record({ name, mime: file.mime, size: file.bytes.byteLength, path });
  }

  /**
   * Stores a file of exactly `size` bytes read from `nextPiece` (which returns undefined at the end), streaming each piece to R2 as it is made, so the file is never held whole. A piece count that does not add up to `size` fails the write.
   */
  async putPieces(file: { name: string; mime: string; size: number }, nextPiece: () => Uint8Array | undefined): Promise<StoredExportFile> {
    const { name, path } = this.place(file.name);
    const { readable, writable } = new FixedLengthStream(file.size);
    const put = this.env.FILES.put(path, readable, this.options(file.mime));
    const writer = writable.getWriter();
    let pieceFailed = false;
    const make = (): Uint8Array | undefined => {
      try {
        return nextPiece();
      } catch (e) {
        pieceFailed = true;
        throw e;
      }
    };
    const write = (async () => {
      try {
        for (let piece = make(); piece; piece = make()) await writer.write(piece);
        await writer.close();
      } catch (e) {
        // Fail the R2 write too, or it would wait forever for the rest of the file.
        await writer.abort(e).catch(() => {});
        throw e;
      }
    })();
    // If R2 fails first, stop making pieces nobody reads.
    put.catch((e: unknown) => writer.abort(e).catch(() => {}));
    const [stored, written] = await Promise.allSettled([put, write]);
    // Report the cause: a piece that could not be made, else R2 itself.
    if (written.status === 'rejected' && pieceFailed) throw written.reason;
    if (stored.status === 'rejected') throw stored.reason;
    if (written.status === 'rejected') throw written.reason;
    return this.record({ name, mime: file.mime, size: file.size, path });
  }

  private place(requested: string): { name: string; path: string } {
    const name = uniqueName(safeFileName(requested), this.used);
    return { name, path: `${exportPrefix(this.keyId)}${this.spriteId}/${this.exportId}/${name}` };
  }

  private options(mime: string): R2PutOptions {
    return { httpMetadata: { contentType: mime }, customMetadata: { key_id: this.keyId, sprite_id: this.spriteId } };
  }

  private record(stored: StoredExportFile): StoredExportFile {
    this.stored.push(stored);
    return stored;
  }

  /** Deletes the files stored so far, after a failed export. Failures are logged; lifecycle rules delete leftovers. */
  async discard(): Promise<void> {
    if (this.stored.length === 0) return;
    try {
      await this.env.FILES.delete(this.stored.map((f) => f.path));
    } catch (e) {
      console.error(JSON.stringify({ event: 'export_discard_failed', export_id: this.exportId, message: String(e) }));
    }
  }
}

/**
 * Signs download URLs on `origin` (such as `https://sprites.example.com`), valid for `EXPORT_TTL_MS`, for files stored by `ExportWriter`. Every path must belong to `keyId`, so a key can never get a link to another key's files.
 */
export async function signExport(env: Pick<Env, 'FILE_URL_SECRET'>, keyId: string, files: StoredExportFile[], origin: string): Promise<ExportedFile[]> {
  // Whole seconds, so the ISO time equals the signed value.
  const expiresAt = new Date(Math.floor((Date.now() + EXPORT_TTL_MS) / 1000) * 1000);
  const prefix = exportPrefix(keyId);
  return Promise.all(
    files.map(async (file) => {
      if (!file.path.startsWith(prefix)) throw new EngineError('internal', 'An export file is stored outside this API key.');
      return { name: file.name, mime: file.mime, size: file.size, url: await signFileUrl(env, file.path, expiresAt, origin), expires_at: expiresAt.toISOString() };
    }),
  );
}

function exportPrefix(keyId: string): string {
  return `exports/${keyId}/`;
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
  return requestTooLarge(`Uploads may be at most ${MAX_UPLOAD_BYTES} bytes (25 MB).`, MAX_UPLOAD_BYTES);
}
