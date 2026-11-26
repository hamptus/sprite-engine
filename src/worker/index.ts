import { DurableObject } from 'cloudflare:workers';
import { Hono } from 'hono';

export class SpriteSession extends DurableObject<Env> {}

export class KeyIndex extends DurableObject<Env> {}

const app = new Hono<{ Bindings: Env }>();

app.get('/api/health', (c) => c.json({ service: 'sprite-engine', status: 'ok' }));

export default {
  fetch: app.fetch,
} satisfies ExportedHandler<Env>;
