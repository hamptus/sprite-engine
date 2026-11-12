import { type FC, render, useEffect, useState } from 'hono/jsx/dom';
import { App } from './App';
import './styles.css';
import { onWasmReady } from './wasm/engineClient';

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

const RootBootstrap: FC = () => {
  const [swReady, setSwReady] = useState(false);

  useEffect(() => {
    if (!('serviceWorker' in navigator)) {
      return;
    }

    let cancelled = false;
    let unsubscribeWasm: (() => void) | null = null;

    const handleSwMessage = (e: MessageEvent) => {
      if (e.data && e.data.type === 'PRECACHE_COMPLETE' && e.data.ok === true && !cancelled) {
        setSwReady(true);
      }
    };
    navigator.serviceWorker.addEventListener('message', handleSwMessage);

    (async () => {
      try {
        await navigator.serviceWorker.register('/sw.js', { scope: '/' });
        const reg = await navigator.serviceWorker.ready;
        if (cancelled) return;
        const activeWorker = reg.active ?? navigator.serviceWorker.controller;
        if (activeWorker) {
          unsubscribeWasm = onWasmReady(() => {
            if (cancelled) return;
            const urls = collectLoadedBundleUrls();
            const channel = new MessageChannel();
            channel.port1.onmessage = (ev: MessageEvent) => {
              if (!cancelled && ev.data?.ok === true) {
                setSwReady(true);
              }
            };
            activeWorker.postMessage({ type: 'PRECACHE_URLS', urls }, [channel.port2]);
          });
        }
      } catch {
        // Service worker registration skipped on unsupported protocols
      }
    })();

    return () => {
      cancelled = true;
      if (unsubscribeWasm) {
        unsubscribeWasm();
      }
      navigator.serviceWorker.removeEventListener('message', handleSwMessage);
    };
  }, []);

  return <App swReady={swReady} />;
};

const rootEl = document.getElementById('root');
if (!rootEl) {
  throw new Error('Root element #root not found in document');
}

render(<RootBootstrap />, rootEl);
