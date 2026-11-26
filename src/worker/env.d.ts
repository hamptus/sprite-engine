// Secrets the Worker reads. They are not in `wrangler.jsonc`, so `wrangler types` does not see them. Set them with `wrangler secret put` in production and in `.dev.vars` locally.

interface WorkerSecrets {
  /** JSON object mapping each API key id to the SHA-256 hex digest of its token. */
  API_KEYS: string;
  /** Secret for signing file download URLs (HMAC-SHA256). */
  FILE_URL_SECRET: string;
}

interface Env extends WorkerSecrets {}

declare namespace Cloudflare {
  interface Env extends WorkerSecrets {}
}
