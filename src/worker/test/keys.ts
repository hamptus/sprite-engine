// Test API tokens. `vitest.config.ts` configures `API_KEYS` with the SHA-256 of each.

export const TOKEN_A = 'sk_test_key_a';
export const TOKEN_B = 'sk_test_key_b';

export const BASE = 'https://sprites.example';

/** Request options with the given bearer token and an optional JSON body. */
export function authed(token: string, init: { method?: string; json?: unknown; body?: BodyInit; headers?: Record<string, string> } = {}): RequestInit {
  const headers: Record<string, string> = { authorization: `Bearer ${token}`, ...init.headers };
  let body = init.body;
  if (init.json !== undefined) {
    headers['content-type'] = 'application/json';
    body = JSON.stringify(init.json);
  }
  return { method: init.method ?? (body === undefined ? 'GET' : 'POST'), headers, body };
}
