import { createHash } from 'node:crypto';
import { cloudflareTest } from '@cloudflare/vitest-plugin';
import { defineConfig } from 'vitest/config';

/** Test-only API tokens. Tests import the same values from `src/worker/test/keys.ts`. */
const sha256 = (text: string) => createHash('sha256').update(text).digest('hex');

export default defineConfig({
  plugins: [
    cloudflareTest({
      wrangler: { configPath: './wrangler.jsonc' },
      miniflare: {
        bindings: {
          API_KEYS: JSON.stringify({ key_a: sha256('sk_test_key_a'), key_b: sha256('sk_test_key_b') }),
          FILE_URL_SECRET: 'test-file-url-secret-not-for-production',
          LOCAL_DEV: '1',
        },
      },
    }),
  ],
  test: {
    include: ['src/worker/**/*.test.ts'],
    // Files run in parallel, and the memory and large export tests keep every core busy for a few
    // seconds, so a cold isolate's first request can take longer than Vitest's 5 s default.
    testTimeout: 30_000,
  },
});
