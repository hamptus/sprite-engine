const CACHE_NAME = 'spritestudio-shell-v1';
const CORE_SHELL_URLS = ['/', '/index.html', '/manifest.webmanifest', '/icon.svg'];

self.addEventListener('install', (event) => {
  event.waitUntil(
    (async () => {
      const cache = await caches.open(CACHE_NAME);
      for (const url of CORE_SHELL_URLS) {
        try {
          const res = await fetch(url, { cache: 'reload' });
          if (res.ok) {
            await cache.put(url, res);
          }
        } catch {
          // Best-effort during install; PRECACHE_URLS completes bundle caching on boot
        }
      }
      await self.skipWaiting();
    })()
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      const keys = await caches.keys();
      await Promise.all(
        keys.filter((key) => key !== CACHE_NAME).map((staleKey) => caches.delete(staleKey))
      );
      await self.clients.claim();
    })()
  );
});

self.addEventListener('message', (event) => {
  const data = event.data;
  if (!data || data.type !== 'PRECACHE_URLS' || !Array.isArray(data.urls)) {
    return;
  }

  event.waitUntil(
    (async () => {
      const cache = await caches.open(CACHE_NAME);
      const uniqueUrls = Array.from(new Set(['/', ...CORE_SHELL_URLS, ...data.urls]));
      await Promise.all(
        uniqueUrls.map(async (rawUrl) => {
          try {
            const parsed = new URL(rawUrl, self.location.origin);
            if (parsed.origin !== self.location.origin) {
              return;
            }
            const existing = await cache.match(parsed.href);
            if (existing) {
              return;
            }
            const res = await fetch(parsed.href, { credentials: 'same-origin' });
            if (res.ok) {
              await cache.put(parsed.href, res.clone());
              if (parsed.pathname === '/') {
                await cache.put('/index.html', res.clone());
              }
            }
          } catch {
            // Already offline or transient asset error
          }
        })
      );

      if (event.ports && event.ports[0]) {
        event.ports[0].postMessage({ type: 'PRECACHE_COMPLETE', cachedCount: uniqueUrls.length });
      }
      const allClients = await self.clients.matchAll({ includeUncontrolled: true });
      for (const client of allClients) {
        client.postMessage({ type: 'PRECACHE_COMPLETE' });
      }
    })()
  );
});

self.addEventListener('fetch', (event) => {
  const request = event.request;
  if (request.method !== 'GET') {
    return;
  }

  const url = new URL(request.url);
  if (url.origin !== self.location.origin) {
    return;
  }

  // HTML Document Navigation: Network-first with instant offline cache fallback
  if (
    request.mode === 'navigate' ||
    (request.headers.get('accept') || '').includes('text/html')
  ) {
    event.respondWith(
      (async () => {
        const cache = await caches.open(CACHE_NAME);
        try {
          const networkRes = await fetch(request);
          if (networkRes.ok) {
            await cache.put('/', networkRes.clone());
            await cache.put(request, networkRes.clone());
          }
          return networkRes;
        } catch {
          const cachedRoot =
            (await cache.match(request)) ||
            (await cache.match('/')) ||
            (await cache.match('/index.html'));
          if (cachedRoot) {
            return cachedRoot;
          }
          return new Response('Offline and application shell not yet cached.', {
            status: 503,
            headers: { 'Content-Type': 'text/plain; charset=utf-8' },
          });
        }
      })()
    );
    return;
  }

  // API Routes: Network-first with offline status fallback
  if (url.pathname.startsWith('/api/')) {
    event.respondWith(
      (async () => {
        const cache = await caches.open(CACHE_NAME);
        try {
          const res = await fetch(request);
          if (res.ok) {
            await cache.put(request, res.clone());
          }
          return res;
        } catch {
          const cached = await cache.match(request);
          if (cached) {
            return cached;
          }
          return new Response(
            JSON.stringify({
              status: 'offline',
              offlineCapable: true,
              engine: 'rust-wasm',
            }),
            {
              status: 200,
              headers: { 'Content-Type': 'application/json; charset=utf-8' },
            }
          );
        }
      })()
    );
    return;
  }

  // Static JS, CSS, SVG, Manifest, and WASM binaries: Cache-First
  event.respondWith(
    (async () => {
      const cache = await caches.open(CACHE_NAME);
      const cached = await cache.match(request);
      if (cached) {
        return cached;
      }

      const networkRes = await fetch(request);
      if (networkRes.ok) {
        await cache.put(request, networkRes.clone());
      }
      return networkRes;
    })()
  );
});
