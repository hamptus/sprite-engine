import React, { useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import './styles.css';

function collectLoadedBundleUrls(): string[] {
  const urls = new Set<string>([
    window.location.href,
    '/',
    '/manifest.webmanifest',
    '/icon.svg',
  ]);

  for (const script of Array.from(document.querySelectorAll<HTMLScriptElement>('script[src]'))) {
    if (script.src) urls.add(script.src);
  }
  for (const link of Array.from(document.querySelectorAll<HTMLLinkElement>('link[href]'))) {
    if (link.href) urls.add(link.href);
  }
  if (typeof performance !== 'undefined' && typeof performance.getEntriesByType === 'function') {
    for (const entry of performance.getEntriesByType('resource')) {
      if (entry.name) urls.add(entry.name);
    }
  }
  return Array.from(urls);
}

const RootBootstrap: React.FC = () => {
  const [swReady, setSwReady] = useState(false);

  useEffect(() => {
    if (!('serviceWorker' in navigator)) {
      return;
    }

    let cancelled = false;

    const handleSwMessage = (e: MessageEvent) => {
      if (e.data && e.data.type === 'PRECACHE_COMPLETE' && !cancelled) {
        setSwReady(true);
      }
    };
    navigator.serviceWorker.addEventListener('message', handleSwMessage);

    (async () => {
      try {
        await navigator.serviceWorker.register('/sw.js', { scope: '/' });
        const reg = await navigator.serviceWorker.ready;
        const activeWorker = reg.active ?? navigator.serviceWorker.controller;
        if (activeWorker) {
          // Small delay so WASM binary fetch entry is present in performance.getEntriesByType('resource')
          window.setTimeout(() => {
            if (cancelled) return;
            const urls = collectLoadedBundleUrls();
            const channel = new MessageChannel();
            channel.port1.onmessage = () => {
              if (!cancelled) setSwReady(true);
            };
            activeWorker.postMessage({ type: 'PRECACHE_URLS', urls }, [channel.port2]);
          }, 300);
        }
      } catch {
        // Service worker registration skipped on unsupported protocols
      }
    })();

    return () => {
      cancelled = true;
      navigator.serviceWorker.removeEventListener('message', handleSwMessage);
    };
  }, []);

  return <App swReady={swReady} />;
};

const rootEl = document.getElementById('root');
if (!rootEl) {
  throw new Error('Root element #root not found in document');
}

createRoot(rootEl).render(
  <React.StrictMode>
    <RootBootstrap />
  </React.StrictMode>
);
