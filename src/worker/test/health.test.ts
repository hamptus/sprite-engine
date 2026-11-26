import { exports } from 'cloudflare:workers';
import { describe, expect, it } from 'vitest';

describe('health', () => {
  it('GET /api/health reports service status', async () => {
    const res = await exports.default.fetch('https://example.com/api/health');
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ service: 'sprite-engine', status: 'ok' });
  });
});
