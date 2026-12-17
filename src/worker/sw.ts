// Service Worker & Cross-Origin Isolation (COOP/COEP) SSoT for Tona & TonaRack.
// Compiled from TypeScript (`src/worker/sw.ts`) via `tsc -p tsconfig.worker.json` into `tona/web/sw.js`.
// - In `ServiceWorkerGlobalScope`: attaches COOP/COEP/CORP headers on same-origin responses, serves
//   content-versioned (`?v=`) & immutable `/snippets/` / `/assets/fonts/` assets Cache-First (with
//   stale `?v=` pruning), revalidates unversioned assets via `If-None-Match` (`304` zero-byte hit),
//   and provides offline CacheStorage fallback.
// - In `Window` scope (`<script src="sw.js"></script>`): single SSoT setting `__tonaCoiReloading` and
//   `__tonaCoiReady` so pages skip pre-reload downloads during cold first-visit COI bootstrap.
(() => {
  interface ExtendableEventCompat extends Event {
    waitUntil?(promise: Promise<unknown>): void;
  }

  interface FetchEventCompat extends ExtendableEventCompat {
    readonly request: Request;
    respondWith(response: Promise<Response> | Response): void;
  }

  interface CacheCompat {
    add(request: RequestInfo | URL): Promise<void>;
    put(request: RequestInfo | URL, response: Response): Promise<void>;
    match?(request: RequestInfo | URL, options?: CacheQueryOptions): Promise<Response | undefined>;
    keys?(request?: RequestInfo | URL, options?: CacheQueryOptions): Promise<readonly Request[]>;
    delete?(request: RequestInfo | URL, options?: CacheQueryOptions): Promise<boolean>;
  }

  interface ServiceWorkerGlobalCompat {
    readonly location?: { readonly href?: string };
    skipWaiting(): Promise<void>;
    readonly clients: { claim(): Promise<void> };
    addEventListener(type: 'install' | 'activate', listener: (event: ExtendableEventCompat) => void): void;
    addEventListener(type: 'fetch', listener: (event: FetchEventCompat) => void): void;
  }

  interface ServiceWorkerLike {
    readonly state?: string;
    addEventListener?(type: 'statechange', listener: () => void): void;
  }

  interface ServiceWorkerRegistrationLike {
    readonly installing?: ServiceWorkerLike | null;
    readonly waiting?: ServiceWorkerLike | null;
    readonly active?: ServiceWorkerLike | null;
  }

  interface StudioLoaderElementCompat {
    getAttribute?(name: string): string | null;
  }

  interface ScriptElementCompat {
    src: string;
    async: boolean;
  }

  interface LinkElementCompat {
    rel: string;
    as: string;
    href: string;
    crossOrigin: string;
    setAttribute?(name: string, value: string): void;
  }

  interface DocumentBootCompat {
    readonly baseURI: string;
    readonly readyState?: string;
    readonly head?: { appendChild(node: LinkElementCompat): unknown } | null;
    readonly body?: { appendChild(node: ScriptElementCompat): unknown } | null;
    querySelector?(selector: string): unknown;
    getElementById?(id: string): StudioLoaderElementCompat | null;
    createElement?(tagName: 'script'): ScriptElementCompat;
    createElement?(tagName: 'link'): LinkElementCompat;
    addEventListener?(
      type: 'DOMContentLoaded',
      listener: () => void,
      options?: { once?: boolean },
    ): void;
  }

  interface WindowCoiCompat {
    __tonaCoiReloading?: boolean;
    __tonaCoiReady?: Promise<boolean>;
    __tonaStudioScriptsMounted?: boolean;
    __tonaWasmPreloadUrls?: Set<string>;
    readonly crossOriginIsolated?: boolean;
    readonly isSecureContext?: boolean;
    readonly top?: unknown;
    readonly sessionStorage?: Storage;
    readonly document?: DocumentBootCompat;
    readonly location?: { reload(): void };
    readonly navigator?: {
      readonly serviceWorker?: {
        readonly controller?: unknown;
        register(scriptURL: string): Promise<ServiceWorkerRegistrationLike>;
        addEventListener(type: 'controllerchange', listener: () => void): void;
      };
    };
  }

  const CACHE_NAME = 'tona-studio-shell-v16';
  const COI_QUERY_PARAM = 'coi';
  const COI_QUERY_ENABLED = '1';
  const COI_SW_REL_URL = 'sw.js?coi=1';
  const COI_RELOAD_GUARD_KEY = 'tona_coi_reloaded_v1';
  const COI_FALLBACK_TIMEOUT_MS = 5000;
  const STUDIO_LOADER_ID = 'tona-studio-loader';
  const ATTR_BOOT_SCRIPTS = 'data-boot-scripts';
  const ATTR_FLUTTER_BOOTSTRAP = 'data-flutter-bootstrap';
  const ATTR_WASM_PRELOADS = 'data-wasm-preloads';
  const WASM_PRELOAD_URLS: readonly string[] = [
    'pkg/tonband_wasm_bg.wasm',
  ];

  const HEADER_COOP = 'Cross-Origin-Opener-Policy';
  const COOP_SAME_ORIGIN = 'same-origin';
  const HEADER_COEP = 'Cross-Origin-Embedder-Policy';
  const COEP_REQUIRE_CORP = 'require-corp';
  const HEADER_CORP = 'Cross-Origin-Resource-Policy';
  const CORP_SAME_ORIGIN = 'same-origin';
  const HEADER_ETAG = 'ETag';
  const HEADER_IF_NONE_MATCH = 'If-None-Match';
  const VERSION_QUERY_KEY = 'v';
  const NULL_BODY_STATUSES: ReadonlySet<number> = new Set<number>([101, 204, 205, 304]);

  const rawSelf = self as unknown as Record<string, unknown>;
  const isServiceWorkerScope =
    typeof rawSelf.skipWaiting === 'function' &&
    typeof rawSelf.clients === 'object' &&
    rawSelf.clients !== null;

  if (!isServiceWorkerScope) {
    const win = self as unknown as WindowCoiCompat;
    const initWindowCoiState = (): void => {
      if (win.crossOriginIsolated) {
        win.__tonaCoiReloading = false;
        win.__tonaCoiReady = Promise.resolve(true);
        try {
          win.sessionStorage?.removeItem(COI_RELOAD_GUARD_KEY);
        } catch (err: unknown) {
          console.debug('[COI] Session guard cleanup skipped:', err);
        }
        return;
      }

      if (win.top && win.top !== (win as unknown)) {
        win.__tonaCoiReloading = false;
        win.__tonaCoiReady = Promise.resolve(true);
        return;
      }

      const swContainer = win.navigator?.serviceWorker;
      if (!win.isSecureContext || !swContainer || !win.document?.baseURI || !win.location) {
        win.__tonaCoiReloading = false;
        win.__tonaCoiReady = Promise.resolve(true);
        return;
      }
      const baseUri = win.document.baseURI;

      try {
        if (win.sessionStorage?.getItem(COI_RELOAD_GUARD_KEY) === COI_QUERY_ENABLED) {
          win.__tonaCoiReloading = false;
          win.__tonaCoiReady = Promise.resolve(true);
          return;
        }
      } catch (err: unknown) {
        console.debug('[COI] Session guard read skipped:', err);
      }

      win.__tonaCoiReloading = true;
      win.__tonaCoiReady = new Promise<boolean>((resolve) => {
        let settled = false;
        const fallbackTimer = setTimeout(() => {
          if (settled) return;
          settled = true;
          win.__tonaCoiReloading = false;
          resolve(true);
        }, COI_FALLBACK_TIMEOUT_MS);

        const reloadOnce = (): void => {
          if (settled) return;
          settled = true;
          clearTimeout(fallbackTimer);
          try {
            if (win.sessionStorage?.getItem(COI_RELOAD_GUARD_KEY) === COI_QUERY_ENABLED) {
              win.__tonaCoiReloading = false;
              resolve(true);
              return;
            }
            win.sessionStorage?.setItem(COI_RELOAD_GUARD_KEY, COI_QUERY_ENABLED);
          } catch (err: unknown) {
            console.debug('[COI] Session guard write skipped:', err);
          }
          resolve(false);
          win.location?.reload();
        };

        swContainer.addEventListener('controllerchange', reloadOnce);
        const swScriptUrl = new URL(COI_SW_REL_URL, baseUri).href;
        void swContainer
          .register(swScriptUrl)
          .then((reg) => {
            if (swContainer.controller) {
              reloadOnce();
              return;
            }
            const candidate = reg?.installing ?? reg?.waiting;
            candidate?.addEventListener?.('statechange', () => {
              if (candidate.state === 'redundant' && !settled) {
                settled = true;
                clearTimeout(fallbackTimer);
                win.__tonaCoiReloading = false;
                resolve(true);
              }
            });
          })
          .catch((err: unknown) => {
            console.warn('[COI] ServiceWorker registration failed:', err);
            if (!settled) {
              settled = true;
              clearTimeout(fallbackTimer);
              win.__tonaCoiReloading = false;
              resolve(true);
            }
          });
      });
    };

    const injectWasmPreloadLinks = (doc: DocumentBootCompat, preloadUrls: readonly string[]): void => {
      if (!doc.head || typeof doc.head.appendChild !== 'function' || typeof doc.createElement !== 'function') return;
      const mountedPreloads = (win.__tonaWasmPreloadUrls ??= new Set<string>());
      for (const rawHref of preloadUrls) {
        const href = rawHref.trim();
        if (href.length === 0 || mountedPreloads.has(href)) continue;
        const escapedHref = href.replace(/\\/g, '\\\\').replace(/"/g, '\\"');
        if (doc.querySelector?.(`link[rel="preload"][href="${escapedHref}"]`)) {
          mountedPreloads.add(href);
          continue;
        }
        const linkEl = doc.createElement('link');
        linkEl.rel = 'preload';
        linkEl.as = 'fetch';
        linkEl.href = href;
        linkEl.crossOrigin = 'anonymous';
        linkEl.setAttribute?.('crossorigin', 'anonymous');
        doc.head.appendChild(linkEl);
        mountedPreloads.add(href);
      }
    };

    const mountStudioBootScripts = (): void => {
      if (win.__tonaStudioScriptsMounted || win.__tonaCoiReloading) return;
      const doc = win.document;
      if (!doc || !doc.body || typeof doc.createElement !== 'function') return;
      const loader = doc.getElementById?.(STUDIO_LOADER_ID);
      if (!loader || typeof loader.getAttribute !== 'function') return;
      const rawScripts = loader.getAttribute(ATTR_BOOT_SCRIPTS) ?? '';
      const flutterBootstrap = (loader.getAttribute(ATTR_FLUTTER_BOOTSTRAP) ?? '').trim();
      const rawPreloads = loader.getAttribute(ATTR_WASM_PRELOADS);
      const preloadUrls =
        rawPreloads !== null
          ? rawPreloads
              .split(',')
              .map((entry) => entry.trim())
              .filter((entry) => entry.length > 0)
          : WASM_PRELOAD_URLS;
      const bootScripts = rawScripts
        .split(',')
        .map((entry) => entry.trim())
        .filter((entry) => entry.length > 0);
      if (bootScripts.length === 0 && flutterBootstrap.length === 0) return;

      win.__tonaStudioScriptsMounted = true;
      injectWasmPreloadLinks(doc, preloadUrls);
      for (const src of bootScripts) {
        const scriptEl = doc.createElement('script');
        scriptEl.src = src;
        scriptEl.async = false;
        doc.body.appendChild(scriptEl);
      }
      if (flutterBootstrap.length > 0) {
        const bootstrapEl = doc.createElement('script');
        bootstrapEl.src = flutterBootstrap;
        bootstrapEl.async = false;
        doc.body.appendChild(bootstrapEl);
      }
    };

    initWindowCoiState();
    void Promise.resolve(win.__tonaCoiReady ?? true).then((shouldBoot) => {
      if (!shouldBoot || win.__tonaCoiReloading) return;
      const doc = win.document;
      if (!doc) return;
      if (doc.readyState === 'loading' && typeof doc.addEventListener === 'function') {
        doc.addEventListener('DOMContentLoaded', mountStudioBootScripts, { once: true });
      } else {
        mountStudioBootScripts();
      }
    });
    return;
  }

  const swScope = self as unknown as ServiceWorkerGlobalCompat;

  const resolveSwOrigin = (): string | null => {
    const href = swScope.location?.href;
    if (!href) return null;
    try {
      return new URL(href).origin;
    } catch (err: unknown) {
      console.debug('[ServiceWorker] Origin parse skipped:', err);
      return null;
    }
  };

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

  const isImmutableAssetUrl = (url: URL): boolean =>
    url.searchParams.has(VERSION_QUERY_KEY) ||
    url.pathname.includes('/snippets/') ||
    url.pathname.includes('/assets/fonts/');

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

  const storeAndPruneVersionedAsset = async (
    request: Request,
    url: URL,
    responseToCache: Response,
  ): Promise<void> => {
    const cache = (await caches.open(CACHE_NAME)) as unknown as CacheCompat;
    await cache.put(request, responseToCache);
    if (
      url.searchParams.has(VERSION_QUERY_KEY) &&
      typeof cache.keys === 'function' &&
      typeof cache.delete === 'function'
    ) {
      const entries = await cache.keys();
      for (const existingReq of entries) {
        try {
          const existingUrl = new URL(existingReq.url);
          if (existingUrl.pathname === url.pathname && existingUrl.href !== url.href) {
            await cache.delete(existingReq);
          }
        } catch (err: unknown) {
          console.debug('[ServiceWorker] Stale version cleanup skipped:', err);
        }
      }
    }
  };

  const PRECACHE_ASSETS: readonly string[] = [
    './',
    './index.html',
    './sw.js',
    './flutter_bootstrap.js',
    './main.dart.js',
    './main.dart.mjs',
    './main.dart.wasm',
    './manifest.json',
    './version.json',
    './favicon.ico',
    './favicon.png',
    './favicon.svg',
    './telemetry_decoder.js',
    './live_session_bridge.js',
    './wasm_plugin_host.js',
    './web_video_muxer.js',
    './vocal_models.js',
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
    // Precache the default Skwasm WasmGC renderer; fallback CanvasKit/skwasm_heavy
    // engines are cached on demand by the fetch handler to avoid ~18.7 MB of unused
    // downloads during initial Service Worker install.
    './canvaskit/skwasm.js',
    './canvaskit/skwasm.wasm',
    './assets/assets/examples_catalog.json',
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
    const assetsToWarm = isCoiBootstrapOnly() ? (['./index.html'] as const) : PRECACHE_ASSETS;
    const installTask = caches
      .open(CACHE_NAME)
      .then(async (rawCache) => {
        const cache = rawCache as unknown as CacheCompat;
        await Promise.all(
          assetsToWarm.map(async (asset) => {
            try {
              if (typeof cache.match === 'function') {
                const already = await cache.match(asset, { ignoreVary: true });
                if (already) return;
              }
              await cache.add(asset);
            } catch (err: unknown) {
              console.debug('[ServiceWorker] Precache skipped optional asset:', asset, err);
            }
          }),
        );
      })
      .then(() => swScope.skipWaiting());
    event.waitUntil?.(installTask);
  });

  swScope.addEventListener('activate', (event: ExtendableEventCompat) => {
    const activateTask = caches
      .keys()
      .then((keys) =>
        Promise.all(keys.filter((key) => key !== CACHE_NAME).map((key) => caches.delete(key))),
      )
      .then(() => swScope.clients.claim());
    event.waitUntil?.(activateTask);
  });

  swScope.addEventListener('fetch', (event: FetchEventCompat) => {
    if (event.request.method !== 'GET') {
      return;
    }

    const reqMeta = event.request as {
      readonly cache?: string;
      readonly mode?: string;
      readonly headers?: Headers;
    };
    if (reqMeta.cache === 'only-if-cached' && reqMeta.mode !== 'same-origin') {
      return;
    }

    const url = new URL(event.request.url);
    if (url.protocol === 'ws:' || url.protocol === 'wss:') {
      return;
    }

    const swOrigin = resolveSwOrigin();
    if (swOrigin !== null && url.origin !== swOrigin) {
      return;
    }

    const reqHeaders = reqMeta.headers;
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

    // Fast Cache-First path for content-versioned (`?v=`) & immutable `/snippets/` / `/assets/fonts/` assets.
    if (isImmutableAssetUrl(url)) {
      event.respondWith(
        caches.match(event.request, { ignoreVary: true }).then(async (cachedHit) => {
          if (cachedHit) {
            return withCrossOriginIsolation(cachedHit);
          }
          try {
            const networkResponse = await fetch(event.request);
            const isolatedResponse = withCrossOriginIsolation(networkResponse);
            if (
              networkResponse &&
              networkResponse.status === 200 &&
              (networkResponse.type === 'basic' || networkResponse.type === 'cors')
            ) {
              const cacheTask = storeAndPruneVersionedAsset(
                event.request,
                url,
                isolatedResponse.clone(),
              ).catch((err: unknown) => {
                console.debug('[ServiceWorker] Immutable cache put skipped:', err);
              });
              event.waitUntil?.(cacheTask);
            }
            return isolatedResponse;
          } catch (err: unknown) {
            console.debug('[ServiceWorker] Immutable fetch fell back to CacheStorage:', err);
            const fuzzyCached = await caches.match(event.request, {
              ignoreSearch: true,
              ignoreVary: true,
            });
            if (fuzzyCached) {
              return withCrossOriginIsolation(fuzzyCached);
            }
            return withCrossOriginIsolation(
              new Response('Offline: Resource unavailable', {
                status: 503,
                statusText: 'Service Unavailable',
                headers: new Headers({ 'Content-Type': 'text/plain' }),
              }),
            );
          }
        }),
      );
      return;
    }

    // Network-first with ETag `If-None-Match` 304 zero-byte revalidation and offline CacheStorage fallback.
    event.respondWith(
      caches.match(event.request, { ignoreVary: true }).then(async (cachedEntry) => {
        try {
          const cachedEtag = cachedEntry?.headers.get(HEADER_ETAG) ?? null;
          let networkResponse: Response;
          if (cachedEntry && cachedEtag && event.request instanceof Request) {
            const condHeaders = new Headers(event.request.headers);
            condHeaders.set(HEADER_IF_NONE_MATCH, cachedEtag);
            networkResponse = await fetch(new Request(event.request, { headers: condHeaders }));
            if (networkResponse.status === 304) {
              return withCrossOriginIsolation(cachedEntry);
            }
          } else {
            networkResponse = await fetch(
              event.request,
              reqMeta.mode === 'navigate' ? { cache: 'no-cache' } : undefined,
            );
          }

          const isolatedResponse = withCrossOriginIsolation(networkResponse);
          if (
            networkResponse &&
            networkResponse.status === 200 &&
            (networkResponse.type === 'basic' || networkResponse.type === 'cors')
          ) {
            const responseToCache = isolatedResponse.clone();
            const putTask = caches
              .open(CACHE_NAME)
              .then((cache) => cache.put(event.request, responseToCache))
              .catch((err: unknown) => {
                console.debug('[ServiceWorker] Cache put skipped:', err);
              });
            event.waitUntil?.(putTask);
          }
          return isolatedResponse;
        } catch (err: unknown) {
          console.debug('[ServiceWorker] Network fetch fell back to CacheStorage:', err);
          if (cachedEntry) {
            return withCrossOriginIsolation(cachedEntry);
          }
          const fuzzyCached = await caches.match(event.request, {
            ignoreSearch: true,
            ignoreVary: true,
          });
          if (fuzzyCached) {
            return withCrossOriginIsolation(fuzzyCached);
          }
          if (reqMeta.mode === 'navigate') {
            const fallback =
              (await caches.match('./index.html', { ignoreVary: true })) ??
              (await caches.match('./', { ignoreVary: true }));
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
        }
      }),
    );
  });
})();
