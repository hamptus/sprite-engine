import { Hono } from 'hono';
import { initEngine } from './engine';
import { createV1 } from './http';

export { KeyIndex } from './key-index';
export { SpriteSession } from './sprite-session';

const app = new Hono<{ Bindings: Env }>();

// Instantiating the engine here makes a broken WASM bundle fail the health check. No auth.
app.get('/api/health', (c) => {
  initEngine();
  return c.json({ service: 'sprite-engine', status: 'ok' });
});

app.route('/v1', createV1());

export default {
  fetch: app.fetch,
} satisfies ExportedHandler<Env>;
