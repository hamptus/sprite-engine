// API key authentication. `API_KEYS` is a JSON object that maps a stable key id to the SHA-256 hex digest of that key's token, so the secret holds no usable token and a key's value can be rotated without changing its id (sprites belong to the id). Tokens are never logged or echoed.

import type { MiddlewareHandler } from 'hono';
import { EngineError } from './engine';

/** Hono variables set by `apiKeyAuth`. */
export interface AuthVariables {
  /** The authenticated key id. Every sprite, upload, and export is scoped to it. */
  keyId: string;
}

/** Key ids are used in Durable Object names and R2 paths, so they are kept to a safe alphabet. */
export const KEY_ID_PATTERN = /^[A-Za-z0-9_-]{1,64}$/;
/**
 * SHA-256 of the public local development token `sk_dev_local_only_not_a_secret` documented in `.dev.vars.example`. A key with this hash is refused unless `LOCAL_DEV` is `"1"`, so a copied example config can never open a deployed Worker.
 */
export const DEV_KEY_HASH = '6d42405be5fe2cf52660e9d8b718487af6874685ebea3c4d9500b8b693553030';
const DEV_KEY_BYTES = hexToBytes(DEV_KEY_HASH);

/** Longer tokens are refused before hashing. */
const MAX_TOKEN_LENGTH = 512;

interface KeyEntry {
  id: string;
  hash: Uint8Array;
}

let cachedSource: string | undefined;
let cachedKeys: KeyEntry[] = [];

/** Parses `API_KEYS`. Throws `internal` (without the secret's contents) when it is malformed. */
export function parseApiKeys(source: string | undefined): KeyEntry[] {
  if (source === cachedSource) return cachedKeys;
  let keys: KeyEntry[] = [];
  if (source !== undefined && source.trim() !== '') {
    let value: unknown;
    try {
      value = JSON.parse(source);
    } catch {
      throw misconfigured('API_KEYS is not valid JSON');
    }
    if (typeof value !== 'object' || value === null || Array.isArray(value)) throw misconfigured('API_KEYS must be a JSON object');
    keys = Object.entries(value).map(([id, hash]) => {
      if (!KEY_ID_PATTERN.test(id)) throw misconfigured('an API_KEYS key id has characters outside A-Z, a-z, 0-9, _ and -');
      if (typeof hash !== 'string' || !/^[0-9a-fA-F]{64}$/.test(hash)) throw misconfigured(`API_KEYS entry "${id}" is not a SHA-256 hex digest`);
      return { id, hash: hexToBytes(hash) };
    });
  }
  cachedSource = source;
  cachedKeys = keys;
  return keys;
}

/** SHA-256 of a token. */
export async function hashToken(token: string): Promise<Uint8Array> {
  return new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(token)));
}

/**
 * Returns the key id whose hash matches `token`, or undefined. Every configured key is compared in constant time and the loop never stops early, so timing does not reveal which entry matched. The documented dev key (`DEV_KEY_HASH`) only matches when `LOCAL_DEV` is `"1"`.
 */
export async function resolveKeyId(env: Pick<Env, 'API_KEYS' | 'LOCAL_DEV'>, token: string): Promise<string | undefined> {
  const keys = parseApiKeys(env.API_KEYS);
  const digest = await hashToken(token);
  const allowDevKey = env.LOCAL_DEV === '1';
  let found: string | undefined;
  let refusedDevKey = false;
  for (const key of keys) {
    const matches = crypto.subtle.timingSafeEqual(digest, key.hash);
    if (matches && !allowDevKey && crypto.subtle.timingSafeEqual(key.hash, DEV_KEY_BYTES)) {
      refusedDevKey = true;
    } else if (matches && found === undefined) {
      found = key.id;
    }
  }
  if (refusedDevKey) {
    console.error(JSON.stringify({ event: 'dev_key_refused', message: 'The public local dev token was used but LOCAL_DEV is not "1". Remove its hash from API_KEYS.' }));
  }
  return found;
}

/**
 * Reads `Authorization: Bearer <token>` and sets `c.var.keyId`. A missing, malformed, or unknown token gets 401 `{ code: "unauthorized" }`.
 */
export function apiKeyAuth(): MiddlewareHandler<{ Bindings: Env; Variables: AuthVariables }> {
  return async (c, next) => {
    const header = c.req.header('authorization') ?? '';
    const match = /^Bearer[ ]+(\S+)\s*$/i.exec(header);
    const token = match?.[1];
    let keyId: string | undefined;
    if (token && token.length <= MAX_TOKEN_LENGTH) {
      try {
        keyId = await resolveKeyId(c.env, token);
      } catch (e) {
        const err = e instanceof EngineError ? e : misconfigured('API_KEYS could not be read');
        console.error(JSON.stringify({ event: 'api_keys_invalid', message: err.message }));
        return c.json(err.toJSON(), 500);
      }
    }
    if (!keyId) {
      const message = token
        ? 'The API key is not valid. Send a key issued for this service as "Authorization: Bearer <token>".'
        : 'Missing API key. Send it as "Authorization: Bearer <token>".';
      return c.json(new EngineError('unauthorized', message).toJSON(), 401, { 'www-authenticate': 'Bearer' });
    }
    c.set('keyId', keyId);
    await next();
  };
}

function misconfigured(why: string): EngineError {
  return new EngineError('internal', `Server misconfiguration: ${why}.`);
}

function hexToBytes(hex: string): Uint8Array {
  const out = new Uint8Array(hex.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16);
  return out;
}
