import { DurableObject } from 'cloudflare:workers';
import { Hono } from 'hono';
import { initEngine } from './engine';

export class SpriteSession extends DurableObject<Env> {}

export class KeyIndex extends DurableObject<Env> {}

const app = new Hono<{ Bindings: Env }>();

// Instantiating the engine here makes a broken WASM bundle fail the health check.
app.get('/api/health', (c) => {
  initEngine();
  return c.json({ service: 'sprite-engine', status: 'ok' });
});

export default {
  fetch: app.fetch,
} satisfies ExportedHandler<Env>;
