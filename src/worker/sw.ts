// Service Worker for Tona Live Touch Studio.
// Compiled from TypeScript (`src/worker/sw.ts`) via `tsc -p tsconfig.worker.json` into `tona/web/sw.js`.
// Provides network-first fresh asset delivery with offline cache fallback for
// the app shell, CanvasKit, fonts, starter samples, WASM modules, audio worklets, and Web Worker runtime.
(() => {
  interface ExtendableEventCompat extends Event {
    waitUntil(promise: Promise<unknown>): void;
  }

  interface FetchEventCompat extends ExtendableEventCompat {
    readonly request: Request;
    respondWith(response: Promise<Response> | Response): void;
  }

  interface ServiceWorkerGlobalCompat {
    skipWaiting(): Promise<void>;
    readonly clients: { claim(): Promise<void> };
    addEventListener(type: 'install' | 'activate', listener: (event: ExtendableEventCompat) => void): void;
    addEventListener(type: 'fetch', listener: (event: FetchEventCompat) => void): void;
  }

  const swScope = self as unknown as ServiceWorkerGlobalCompat;
  const CACHE_NAME = 'tona-studio-shell-v15';

  const PRECACHE_ASSETS: readonly string[] = [
    './',
    './index.html',
    './flutter_bootstrap.js',
    './main.dart.js',
    './main.dart.mjs',
    './main.dart.wasm',
    './manifest.json',
    './version.json',
    './favicon.png',
    './favicon.svg',
    './telemetry_decoder.js',
    './live_session_bridge.js',
    './wasm_plugin_host.js',
    './web_video_muxer.js',
    './tonband.js',
    './tona_rust_worklet.js',
    './tona_studio_worker.js',
    './pkg/tona_studio_wasm_bg.wasm',
    './pkg/tonband_wasm.js',
    './pkg/tonband_wasm_bg.wasm',
    './pkg/tona_studio_wasm.js',
    './icons/Icon-192.png',
    './icons/Icon-512.png',
    './icons/Icon-maskable-192.png',
    './icons/Icon-maskable-512.png',
    './canvaskit/canvaskit.js',
    './canvaskit/canvaskit.wasm',
    './canvaskit/chromium/canvaskit.js',
    './canvaskit/chromium/canvaskit.wasm',
    './canvaskit/skwasm.js',
    './canvaskit/skwasm.wasm',
    './canvaskit/skwasm_heavy.js',
    './canvaskit/skwasm_heavy.wasm',
    './assets/AssetManifest.bin',
    './assets/AssetManifest.bin.json',
    './assets/FontManifest.json',
    './assets/NOTICES',
    './assets/fonts/MaterialIcons-Regular.otf',
    './assets/fonts/fallback/Roboto-Regular.ttf',
    './assets/assets/fonts/RobotoMono-Regular.ttf',
    './assets/assets/fonts/RobotoMono-Bold.ttf',
    './assets/shaders/ink_sparkle.frag',
    './assets/shaders/stretch_effect.frag',
    './samples/drum_break_120bpm.wav',
    './samples/amen.wav',
    './samples/acid_stab_c2.wav',
    './samples/vintage_epiano_chord.wav',
    './samples/vinyl_crackle.wav',
    './samples/vocal_chop_1.wav',
  ];

  swScope.addEventListener('install', (event: ExtendableEventCompat) => {
    event.waitUntil(
      caches
        .open(CACHE_NAME)
        .then((cache) =>
          Promise.all(
            PRECACHE_ASSETS.map(async (asset) => {
              try {
                await cache.add(asset);
              } catch (err) {
                console.debug('[ServiceWorker] Precache skipped optional asset:', asset, err);
              }
            }),
          ),
        )
        .then(() => swScope.skipWaiting()),
    );
  });

  swScope.addEventListener('activate', (event: ExtendableEventCompat) => {
    event.waitUntil(
      caches
        .keys()
        .then((keys) =>
          Promise.all(keys.filter((key) => key !== CACHE_NAME).map((key) => caches.delete(key))),
        )
        .then(() => swScope.clients.claim()),
    );
  });

  swScope.addEventListener('fetch', (event: FetchEventCompat) => {
    if (event.request.method !== 'GET') {
      return;
    }

    const url = new URL(event.request.url);
    if (url.protocol === 'ws:' || url.protocol === 'wss:') {
      return;
    }

    const reqHeaders = (event.request as { readonly headers?: Headers }).headers;
    if (
      url.pathname === '/api' ||
      url.pathname.startsWith('/api/') ||
      url.pathname === '/ws' ||
      url.pathname.startsWith('/ws/') ||
      url.pathname.endsWith('/flutter_service_worker.js') ||
      Boolean(reqHeaders?.has('Authorization')) ||
      Boolean(reqHeaders?.has('X-Tona-Auth-Token'))
    ) {
      return;
    }

    // Network-first strategy so code/WASM updates are served immediately, falling back to cache offline.
    event.respondWith(
      fetch(event.request, { cache: 'no-cache' })
        .then((networkResponse) => {
          if (
            networkResponse &&
            networkResponse.status === 200 &&
            (networkResponse.type === 'basic' || networkResponse.type === 'cors')
          ) {
            const responseToCache = networkResponse.clone();
            void caches.open(CACHE_NAME).then((cache) => {
              void cache.put(event.request, responseToCache).catch((err: unknown) => {
                console.debug('[ServiceWorker] Cache put skipped:', err);
              });
            });
          }
          return networkResponse;
        })
        .catch(() =>
          caches.match(event.request, { ignoreSearch: true }).then(async (cachedResponse) => {
            if (cachedResponse) {
              return cachedResponse;
            }
            if (event.request.mode === 'navigate') {
              const fallback = (await caches.match('./index.html')) ?? (await caches.match('./'));
              if (fallback) {
                return fallback;
              }
            }
            return new Response('Offline: Resource unavailable', {
              status: 503,
              statusText: 'Service Unavailable',
              headers: new Headers({ 'Content-Type': 'text/plain' }),
            });
          }),
        ),
    );
  });
})();
