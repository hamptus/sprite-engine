// The Worker's Hono app. Authentication is default deny under `/v1` and `/mcp`: every request there needs an API key except the public routes in `isPublicRoute`, so a route added later is protected without anyone remembering to protect it. A test walks every registered route and expects 401 without a token, so a new route outside these prefixes fails it until it is protected or listed as public.

import { Hono } from 'hono';
import { apiKeyAuth, type AuthVariables } from './auth';
import { EngineError, initEngine } from './engine';
import { publicError } from './errors';
import { createV1, statusFor } from './http';
import { handleMcpRequest } from './mcp';

/** Shortest `FILE_URL_SECRET` the Worker accepts. */
export const MIN_FILE_URL_SECRET_LENGTH = 32;

type AppEnv = { Bindings: Env; Variables: AuthVariables };

/** The routes that need no API key: the health check, and file downloads (their signed token is the credential). */
export function isPublicRoute(method: string, path: string): boolean {
  if (method !== 'GET' && method !== 'HEAD') return false;
  return path === '/api/health' || /^\/v1\/files\/[^/]+$/.test(path);
}

/** True for every request under `/v1` or `/mcp` except the public routes. */
export function needsKey(method: string, path: string): boolean {
  const guarded = path === '/v1' || path.startsWith('/v1/') || path === '/mcp' || path.startsWith('/mcp/');
  return guarded && !isPublicRoute(method, path);
}

export function createApp(): Hono<AppEnv> {
  const app = new Hono<AppEnv>();

  app.onError((err, c) => {
    const e = publicError(err, c.req.routePath);
    return c.json(e.toJSON(), statusFor(e.code));
  });

  // A short signing secret would make download links forgeable, so nothing is served until it is fixed.
  app.use('*', async (c, next) => {
    const secret = c.env.FILE_URL_SECRET;
    if (typeof secret !== 'string' || secret.length < MIN_FILE_URL_SECRET_LENGTH) {
      console.error(JSON.stringify({ event: 'file_url_secret_too_short', message: `FILE_URL_SECRET must be at least ${MIN_FILE_URL_SECRET_LENGTH} characters; refusing every request until it is set.` }));
      return c.json(new EngineError('internal', 'The server is misconfigured and cannot handle requests right now.').toJSON(), 500);
    }
    await next();
  });

  const auth = apiKeyAuth();
  app.use('*', async (c, next) => (needsKey(c.req.method, c.req.path) ? auth(c, next) : next()));

  // Instantiating the engine here makes a broken WASM bundle fail the health check.
  app.get('/api/health', (c) => {
    initEngine();
    return c.json({ service: 'sprite-engine', status: 'ok' });
  });

  app.route('/v1', createV1());

  // Stateless streamable HTTP: every JSON-RPC request is a POST that gets a JSON response. There is no server-to-client stream, so GET and DELETE are 405.
  app.all('/mcp', async (c) => {
    if (c.req.method !== 'POST') {
      return c.json({ jsonrpc: '2.0', id: null, error: { code: -32000, message: 'Method not allowed. Send MCP JSON-RPC messages with POST.' } }, 405, { allow: 'POST' });
    }
    return handleMcpRequest(c.req.raw, { env: c.env, keyId: c.var.keyId, origin: new URL(c.req.url).origin });
  });

  app.notFound((c) => c.json(new EngineError('not_found', `No route ${c.req.method} ${c.req.path}.`).toJSON(), 404));

  return app;
}
