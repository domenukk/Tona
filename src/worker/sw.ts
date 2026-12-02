// Service Worker & Cross-Origin Isolation (COOP/COEP) Bootstrap for Tona & TonaRack.
// Compiled from TypeScript (`src/worker/sw.ts`) via `tsc -p tsconfig.worker.json` into `tona/web/sw.js`.
// - In `ServiceWorkerGlobalScope`: provides COOP/COEP/CORP headers (enabling `SharedArrayBuffer`,
//   `wasm-bindgen-rayon`, and dedicated `AudioWorklet` rings on headerless hosts like GitHub Pages)
//   plus network-first fresh asset delivery with offline cache fallback.
// - In `Window` scope (`<script src="sw.js"></script>`): registers `sw.js?coi=1` on cold un-isolated
//   top-level visits and reloads at most once so `window.crossOriginIsolated` becomes `true`.
(() => {
  interface ExtendableEventCompat extends Event {
    waitUntil(promise: Promise<unknown>): void;
  }

  interface FetchEventCompat extends ExtendableEventCompat {
    readonly request: Request;
    respondWith(response: Promise<Response> | Response): void;
  }

  interface ServiceWorkerGlobalCompat {
    readonly location?: { readonly href?: string };
    skipWaiting(): Promise<void>;
    readonly clients: { claim(): Promise<void> };
    addEventListener(type: 'install' | 'activate', listener: (event: ExtendableEventCompat) => void): void;
    addEventListener(type: 'fetch', listener: (event: FetchEventCompat) => void): void;
  }

  interface WindowCoiCompat {
    readonly crossOriginIsolated?: boolean;
    readonly isSecureContext?: boolean;
    readonly top?: unknown;
    readonly sessionStorage?: Storage;
    readonly document?: { readonly baseURI: string };
    readonly location?: { reload(): void };
    readonly navigator?: {
      readonly serviceWorker?: {
        readonly controller?: unknown;
        register(scriptURL: string): Promise<unknown>;
        addEventListener(type: 'controllerchange', listener: () => void): void;
      };
    };
  }

  const CACHE_NAME = 'tona-studio-shell-v15';
  const COI_QUERY_PARAM = 'coi';
  const COI_QUERY_ENABLED = '1';
  const COI_SW_REL_URL = 'sw.js?coi=1';
  const COI_RELOAD_GUARD_KEY = 'tona_coi_reloaded_v1';

  const HEADER_COOP = 'Cross-Origin-Opener-Policy';
  const COOP_SAME_ORIGIN = 'same-origin';
  const HEADER_COEP = 'Cross-Origin-Embedder-Policy';
  const COEP_REQUIRE_CORP = 'require-corp';
  const HEADER_CORP = 'Cross-Origin-Resource-Policy';
  const CORP_SAME_ORIGIN = 'same-origin';
  const NULL_BODY_STATUSES: ReadonlySet<number> = new Set<number>([101, 204, 205, 304]);

  const rawSelf = self as unknown as Record<string, unknown>;
  const isServiceWorkerScope =
    typeof rawSelf.skipWaiting === 'function' &&
    typeof rawSelf.clients === 'object' &&
    rawSelf.clients !== null;

  if (!isServiceWorkerScope) {
    const win = self as unknown as WindowCoiCompat;
    if (win.crossOriginIsolated) {
      try {
        win.sessionStorage?.removeItem(COI_RELOAD_GUARD_KEY);
      } catch (err: unknown) {
        console.debug('[COI] Session guard cleanup skipped:', err);
      }
      return;
    }
    if (win.top && win.top !== (win as unknown)) {
      return;
    }
    const swContainer = win.navigator?.serviceWorker;
    if (!win.isSecureContext || !swContainer || !win.document?.baseURI || !win.location) {
      return;
    }

    let reloadTriggered = false;
    const reloadOnce = (): void => {
      if (reloadTriggered) return;
      reloadTriggered = true;
      try {
        if (win.sessionStorage?.getItem(COI_RELOAD_GUARD_KEY) === COI_QUERY_ENABLED) {
          console.warn('[COI] Reload guard active; skipping repeat reload on un-isolated host.');
          return;
        }
        win.sessionStorage?.setItem(COI_RELOAD_GUARD_KEY, COI_QUERY_ENABLED);
      } catch (err: unknown) {
        console.debug('[COI] Session guard write skipped:', err);
      }
      win.location?.reload();
    };

    try {
      if (win.sessionStorage?.getItem(COI_RELOAD_GUARD_KEY) === COI_QUERY_ENABLED) {
        return;
      }
    } catch (err: unknown) {
      console.debug('[COI] Session guard read skipped:', err);
    }

    swContainer.addEventListener('controllerchange', reloadOnce);
    const swScriptUrl = new URL(COI_SW_REL_URL, win.document.baseURI).href;
    void swContainer
      .register(swScriptUrl)
      .then(() => {
        if (swContainer.controller) {
          reloadOnce();
        }
      })
      .catch((err: unknown) => {
        console.warn('[COI] ServiceWorker registration failed:', err);
      });
    return;
  }

  const swScope = self as unknown as ServiceWorkerGlobalCompat;

  const isCoiBootstrapOnly = (): boolean => {
    const href = swScope.location?.href;
    if (!href) return false;
    try {
      return new URL(href).searchParams.get(COI_QUERY_PARAM) === COI_QUERY_ENABLED;
    } catch (err: unknown) {
      console.debug('[ServiceWorker] Location URL parse skipped:', err);
      return false;
    }
  };

  const withCrossOriginIsolation = (resp: Response): Response => {
    if (!resp || resp.status === 0) {
      return resp;
    }
    if (
      !resp.redirected &&
      resp.headers.get(HEADER_COOP) === COOP_SAME_ORIGIN &&
      resp.headers.get(HEADER_COEP) === COEP_REQUIRE_CORP &&
      resp.headers.get(HEADER_CORP) === CORP_SAME_ORIGIN
    ) {
      return resp;
    }
    const headers = new Headers(resp.headers);
    headers.set(HEADER_COOP, COOP_SAME_ORIGIN);
    headers.set(HEADER_COEP, COEP_REQUIRE_CORP);
    headers.set(HEADER_CORP, CORP_SAME_ORIGIN);
    const body = NULL_BODY_STATUSES.has(resp.status) ? null : resp.body;
    return new Response(body, {
      status: resp.status,
      statusText: resp.statusText,
      headers,
    });
  };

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
    if (isCoiBootstrapOnly()) {
      event.waitUntil(swScope.skipWaiting());
      return;
    }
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

    // Network-first strategy with COOP/COEP isolation headers, falling back to cache offline.
    event.respondWith(
      fetch(event.request, { cache: 'no-cache' })
        .then((networkResponse) => {
          const isolatedResponse = withCrossOriginIsolation(networkResponse);
          if (
            networkResponse &&
            networkResponse.status === 200 &&
            (networkResponse.type === 'basic' || networkResponse.type === 'cors')
          ) {
            const responseToCache = isolatedResponse.clone();
            void caches.open(CACHE_NAME).then((cache) => {
              void cache.put(event.request, responseToCache).catch((err: unknown) => {
                console.debug('[ServiceWorker] Cache put skipped:', err);
              });
            });
          }
          return isolatedResponse;
        })
        .catch(() =>
          caches.match(event.request, { ignoreSearch: true }).then(async (cachedResponse) => {
            if (cachedResponse) {
              return withCrossOriginIsolation(cachedResponse);
            }
            if (event.request.mode === 'navigate') {
              const fallback = (await caches.match('./index.html')) ?? (await caches.match('./'));
              if (fallback) {
                return withCrossOriginIsolation(fallback);
              }
            }
            return withCrossOriginIsolation(
              new Response('Offline: Resource unavailable', {
                status: 503,
                statusText: 'Service Unavailable',
                headers: new Headers({ 'Content-Type': 'text/plain' }),
              }),
            );
          }),
        ),
    );
  });
})();
