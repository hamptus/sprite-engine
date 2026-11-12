const CACHE_NAME = 'spritestudio-shell-v2';
const CORE_SHELL_URLS = ['/', '/index.html', '/manifest.webmanifest', '/icon.svg'];
const UNHASHED_SHELL_PATHS = new Set(['/manifest.webmanifest', '/icon.svg']);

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
      let cachedCount = 0;
      let sameOriginTotal = 0;

      await Promise.all(
        uniqueUrls.map(async (rawUrl) => {
          try {
            const parsed = new URL(rawUrl, self.location.origin);
            if (parsed.origin !== self.location.origin) {
              return;
            }
            sameOriginTotal += 1;
            const existing = await cache.match(parsed.href);
            if (existing) {
              cachedCount += 1;
              return;
            }
            const res = await fetch(parsed.href, { credentials: 'same-origin' });
            if (res.ok) {
              await cache.put(parsed.href, res.clone());
              if (parsed.pathname === '/') {
                await cache.put('/index.html', res.clone());
              }
              cachedCount += 1;
            }
          } catch {
            // Already offline or transient asset error
          }
        })
      );

      const ok = sameOriginTotal > 0 && cachedCount === sameOriginTotal;
      const payload = { type: 'PRECACHE_COMPLETE', ok, cachedCount, total: sameOriginTotal };
      if (event.ports && event.ports[0]) {
        event.ports[0].postMessage(payload);
      }
      const allClients = await self.clients.matchAll({ includeUncontrolled: true });
      for (const client of allClients) {
        client.postMessage(payload);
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

  // API Routes: Network-first with cached response or explicit 503 offline fallback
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
              offline: true,
              offlineCapable: true,
              engine: 'rust-wasm',
            }),
            {
              status: 503,
              headers: { 'Content-Type': 'application/json; charset=utf-8' },
            }
          );
        }
      })()
    );
    return;
  }

  // Unhashed metadata/icons: Stale-While-Revalidate so updates propagate without breaking offline boot
  if (UNHASHED_SHELL_PATHS.has(url.pathname)) {
    event.respondWith(
      (async () => {
        const cache = await caches.open(CACHE_NAME);
        const cached = await cache.match(request);
        const fetchPromise = fetch(request)
          .then(async (networkRes) => {
            if (networkRes.ok) {
              await cache.put(request, networkRes.clone());
            }
            return networkRes;
          })
          .catch(() => null);
        if (cached) {
          event.waitUntil(fetchPromise);
          return cached;
        }
        const net = await fetchPromise;
        if (net) {
          return net;
        }
        return new Response('Asset unavailable offline.', { status: 503 });
      })()
    );
    return;
  }

  // Hashed static JS, CSS, and WASM binaries: Cache-First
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
