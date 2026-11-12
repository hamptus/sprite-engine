import { Hono } from 'hono';

export interface PaletteCatalogEntry {
  id: string;
  name: string;
  colorCount: number;
  author: string;
  description: string;
}

const PALETTE_CATALOG: readonly PaletteCatalogEntry[] = [
  {
    id: 'endesga-32',
    name: 'ENDESGA 32',
    colorCount: 32,
    author: 'ENDESGA',
    description: 'Versatile vibrant 32-color palette tailored for modern pixel art characters and environments.',
  },
  {
    id: 'pico-8',
    name: 'PICO-8',
    colorCount: 16,
    author: 'Lexaloffle',
    description: 'Iconic 16-color fantasy console palette with punchy primaries and warm neutrals.',
  },
  {
    id: 'sweetie-16',
    name: 'Sweetie 16',
    colorCount: 16,
    author: 'GrafxKid',
    description: 'Balanced pastel-infused 16-color ramp palette ideal for compact game sprites.',
  },
  {
    id: 'db16',
    name: 'DawnBringer 16',
    colorCount: 16,
    author: 'DawnBringer',
    description: 'Classic low-saturation 16-color pixel art master palette.',
  },
  {
    id: 'db32',
    name: 'DawnBringer 32',
    colorCount: 32,
    author: 'DawnBringer',
    description: 'Extended 32-color general-purpose pixel art palette.',
  },
  {
    id: 'gameboy',
    name: 'DMG-01 Game Boy',
    colorCount: 4,
    author: 'Nintendo / Dot Matrix',
    description: 'Classic 4-shade olive LCD monochrome ramp.',
  },
  {
    id: 'grayscale-16',
    name: 'Linear Grayscale 16',
    colorCount: 16,
    author: 'SpriteStudio',
    description: 'Evenly stepped 16-value luminance ramp for value studies and heightmaps.',
  },
] as const;

function applySecurityHeaders(headers: Headers, pathname: string): void {
  headers.set('X-Content-Type-Options', 'nosniff');
  headers.set('Referrer-Policy', 'strict-origin-when-cross-origin');
  headers.set('X-Frame-Options', 'SAMEORIGIN');
  headers.set('Permissions-Policy', 'camera=(), microphone=(), geolocation=()');

  if (pathname.endsWith('.wasm')) {
    headers.set('Content-Type', 'application/wasm');
    if (!headers.has('Cache-Control')) {
      headers.set('Cache-Control', 'public, max-age=31536000, immutable');
    }
  } else if (pathname === '/sw.js') {
    headers.set('Content-Type', 'application/javascript; charset=utf-8');
    headers.set('Service-Worker-Allowed', '/');
    headers.set('Cache-Control', 'no-cache, no-store, must-revalidate');
  } else if (pathname === '/manifest.webmanifest') {
    headers.set('Content-Type', 'application/manifest+json; charset=utf-8');
  }
}

const app = new Hono<{ Bindings: Env }>();

app.use('*', async (c, next) => {
  const startedAt = Date.now();
  const url = new URL(c.req.url);
  try {
    await next();
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    console.error(
      JSON.stringify({
        level: 'error',
        service: 'spritestudio-worker',
        method: c.req.method,
        path: url.pathname,
        error: message,
        durationMs: Date.now() - startedAt,
      })
    );
    return c.json(
      {
        error: 'Internal Worker Error',
        message: 'Unexpected error while handling request',
      },
      500
    );
  }

  applySecurityHeaders(c.res.headers, url.pathname);
  if (url.pathname.startsWith('/api/')) {
    console.log(
      JSON.stringify({
        level: 'info',
        service: 'spritestudio-worker',
        method: c.req.method,
        path: url.pathname,
        status: c.res.status,
        durationMs: Date.now() - startedAt,
      })
    );
  }
});

app.get('/api/health', (c) => {
  return c.json({
    status: 'ok',
    name: 'SpriteStudio',
    engine: 'rust-wasm',
    offlineCapable: true,
    formats: ['aseprite', 'ase', 'spritestudio', 'png', 'gif', 'svg', 'gpl', 'pal', 'hex'],
  });
});

app.get('/api/presets/palettes', (c) => {
  return c.json({
    palettes: PALETTE_CATALOG,
  });
});

app.all('/api/*', (c) => {
  return c.json(
    {
      error: 'Not Found',
      path: new URL(c.req.url).pathname,
    },
    404
  );
});

app.all('*', async (c) => {
  const url = new URL(c.req.url);
  if (!c.env?.ASSETS) {
    return c.text('Static assets binding (ASSETS) is not configured.', 503);
  }

  const assetResponse = await c.env.ASSETS.fetch(c.req.raw);
  const headers = new Headers(assetResponse.headers);
  applySecurityHeaders(headers, url.pathname);

  return new Response(assetResponse.body, {
    status: assetResponse.status,
    statusText: assetResponse.statusText,
    headers,
  });
});

export default {
  fetch: app.fetch,
} satisfies ExportedHandler<Env>;
