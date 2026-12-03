import * as fs from 'node:fs';
import * as path from 'node:path';
import * as vm from 'node:vm';
import { describe, expect, it } from 'vitest';

const COMPILED_WEB_DIR = path.resolve(__dirname, '../../tona/web');

function readCompiledSwJs(): string {
  return fs.readFileSync(path.join(COMPILED_WEB_DIR, 'sw.js'), 'utf8');
}

describe('GitHub Pages Cross-Origin Isolation (COOP/COEP), Cache-First Immutable WASM & Cross-Origin Safety (`sw.ts`)', () => {
  it('serves ?v= immutable WASM/snippets Cache-First with 0 repeat fetches, prunes stale ?v= versions, validates ETag 304s, and skips cross-origin requests', async () => {
    const stores = new Map<string, Map<string, Response>>();
    const listeners = new Map<string, (ev: Record<string, unknown>) => void>();
    const networkHits: string[] = [];
    let precacheAssetsAdded: string[] = [];

    const getStore = (cacheName: string): Map<string, Response> => {
      const existing = stores.get(cacheName);
      if (existing) return existing;
      const created = new Map<string, Response>();
      stores.set(cacheName, created);
      return created;
    };

    const swCoiScope: Record<string, unknown> = {
      console,
      URL,
      URLSearchParams,
      Request,
      Response,
      Headers,
      location: new URL('https://user.github.io/tonarack/sw.js?coi=1'),
      caches: {
        open: async (name: string) => ({
          add: async (asset: string) => {
            precacheAssetsAdded.push(asset);
            getStore(name).set(
              new URL(asset, 'https://user.github.io/tonarack/').href,
              new Response(`shell:${asset}`, { status: 200 }),
            );
          },
          put: async (req: Request | string, resp: Response) => {
            const key = typeof req === 'string' ? req : req.url;
            getStore(name).set(key, resp);
          },
          match: async (req: Request | string) => {
            const key = typeof req === 'string' ? req : req.url;
            return getStore(name).get(key)?.clone();
          },
          keys: async () => Array.from(getStore(name).keys()).map((u) => new Request(u)),
          delete: async (req: Request | string) => {
            const key = typeof req === 'string' ? req : req.url;
            return getStore(name).delete(key);
          },
        }),
        keys: async () => Array.from(stores.keys()),
        delete: async (name: string) => stores.delete(name),
        match: async (req: Request | string) => {
          const key = typeof req === 'string' ? req : req.url;
          for (const store of stores.values()) {
            const hit = store.get(key);
            if (hit) return hit.clone();
          }
          return undefined;
        },
      },
      fetch: async (req: Request) => {
        networkHits.push(req.url);
        if (req.url.endsWith('/empty')) {
          return new Response(null, { status: 204 });
        }
        if (req.url.endsWith('/main.dart.wasm')) {
          if (req.headers.get('If-None-Match') === '"etag-dart-v1"') {
            return new Response(null, { status: 304, headers: { ETag: '"etag-dart-v1"' } });
          }
          const r = new Response('dart-wasm-bytes', {
            status: 200,
            headers: { 'Content-Type': 'application/wasm', ETag: '"etag-dart-v1"' },
          });
          Object.defineProperty(r, 'type', { value: 'basic' });
          return r;
        }
        const resp = new Response(`body:${req.url}`, {
          status: 200,
          headers: { 'Content-Type': 'application/javascript' },
        });
        Object.defineProperty(resp, 'type', { value: 'basic' });
        return resp;
      },
      skipWaiting: async () => undefined,
      clients: { claim: async () => undefined },
      addEventListener: (type: string, fn: (ev: Record<string, unknown>) => void) => {
        listeners.set(type, fn);
      },
    };
    swCoiScope.self = swCoiScope;

    vm.runInContext(readCompiledSwJs(), vm.createContext(swCoiScope));

    // 1. ?coi=1 install precaches ONLY lightweight ./index.html (for offline deep-link fallback), never 49 Flutter assets.
    let pendingInstall: Promise<unknown> = Promise.resolve();
    listeners.get('install')?.({ waitUntil: (p: Promise<unknown>) => (pendingInstall = p) });
    await pendingInstall;
    expect(precacheAssetsAdded).toEqual(['./index.html']);

    const tryDispatchFetch = async (req: Request): Promise<Response | null> => {
      const waitPromises: Array<Promise<unknown>> = [];
      const box: { value: Promise<Response> | Response | null } = { value: null };
      listeners.get('fetch')?.({
        request: req,
        waitUntil: (p: Promise<unknown>) => waitPromises.push(p),
        respondWith: (r: Promise<Response> | Response) => {
          box.value = r;
        },
      });
      if (!box.value) return null;
      const resolved = await box.value;
      await Promise.all(waitPromises);
      return resolved;
    };

    // 2. Cross-origin requests must NOT be intercepted or have CORP overwritten.
    const crossOriginResp = await tryDispatchFetch(new Request('https://cdn.example.com/external.json'));
    expect(crossOriginResp).toBeNull();

    // 3. Immutable ?v= WASM request hits network ONCE, then serves 2nd request Cache-First with 0 network hits!
    const wasmV1Url = 'https://user.github.io/tonarack/out/tonarack_bg.wasm?v=aaaa1111bbbb';
    const r1 = await tryDispatchFetch(new Request(wasmV1Url));
    expect(r1?.headers.get('Cross-Origin-Opener-Policy')).toBe('same-origin');
    expect(r1?.headers.get('Cross-Origin-Embedder-Policy')).toBe('require-corp');
    expect(r1?.headers.get('Cross-Origin-Resource-Policy')).toBe('same-origin');
    expect(await r1?.text()).toBe(`body:${wasmV1Url}`);
    expect(networkHits.filter((u) => u === wasmV1Url)).toHaveLength(1);

    const r2 = await tryDispatchFetch(new Request(wasmV1Url));
    expect(await r2?.text()).toBe(`body:${wasmV1Url}`);
    expect(networkHits.filter((u) => u === wasmV1Url)).toHaveLength(1);

    // 4. Bumping ?v= fetches the new binary AND prunes the stale 37 MB ?v=aaaa1111bbbb entry from CacheStorage!
    const wasmV2Url = 'https://user.github.io/tonarack/out/tonarack_bg.wasm?v=cccc2222dddd';
    await tryDispatchFetch(new Request(wasmV2Url));
    const activeStore = stores.get('tona-studio-shell-v15');
    expect(activeStore?.has(wasmV2Url)).toBe(true);
    expect(activeStore?.has(wasmV1Url)).toBe(false);

    // 5. Unversioned large .wasm uses ETag If-None-Match revalidation to return cached body on 304 (0-byte revalidation).
    const dartWasmUrl = 'https://user.github.io/tonarack/main.dart.wasm';
    const d1 = await tryDispatchFetch(new Request(dartWasmUrl));
    expect(await d1?.text()).toBe('dart-wasm-bytes');
    const d2 = await tryDispatchFetch(new Request(dartWasmUrl));
    expect(d2?.status).toBe(200);
    expect(d2?.headers.get('Cross-Origin-Embedder-Policy')).toBe('require-corp');
    expect(await d2?.text()).toBe('dart-wasm-bytes');

    // 6. 204 null-body status succeeds cleanly.
    const noContentResp = await tryDispatchFetch(new Request('https://user.github.io/tonarack/empty'));
    expect(noContentResp?.status).toBe(204);
  });

  it('exposes __tonaCoiReloading + __tonaCoiReady SSoT in Window scope to block pre-reload double-fetches', async () => {
    const sessionStore = new Map<string, string>();
    const registeredUrls: string[] = [];
    let reloadCount = 0;
    const swListeners = new Map<string, () => void>();

    const makeWindowScope = (opts: {
      crossOriginIsolated: boolean;
      isTopWindow?: boolean;
      hasController?: boolean;
      isTonaRackApp?: boolean;
    }): Record<string, unknown> => {
      const sessionStorageMock = {
        getItem: (k: string) => sessionStore.get(k) ?? null,
        setItem: (k: string, v: string) => void sessionStore.set(k, v),
        removeItem: (k: string) => void sessionStore.delete(k),
      };
      const serviceWorkerContainer = {
        controller: opts.hasController ? {} : null,
        register: async (url: string | URL) => {
          registeredUrls.push(String(url));
          return { active: {} };
        },
        addEventListener: (type: string, fn: () => void) => {
          swListeners.set(type, fn);
        },
      };
      const win: Record<string, unknown> = {
        crossOriginIsolated: opts.crossOriginIsolated,
        isSecureContext: true,
        sessionStorage: sessionStorageMock,
        navigator: { serviceWorker: serviceWorkerContainer },
        document: {
          baseURI: 'https://user.github.io/my-repo/',
          querySelector: (sel: string) =>
            opts.isTonaRackApp !== false && sel.includes('tonarack') ? {} : null,
        },
        location: {
          href: 'https://user.github.io/my-repo/',
          reload: () => {
            reloadCount += 1;
          },
        },
      };
      win.window = win;
      win.self = win;
      win.top = opts.isTopWindow === false ? {} : win;
      win.console = console;
      win.URL = URL;
      win.Promise = Promise;
      win.setTimeout = setTimeout;
      win.clearTimeout = clearTimeout;
      return win;
    };

    const coldWin = makeWindowScope({ crossOriginIsolated: false, isTopWindow: true, hasController: false });
    vm.runInContext(readCompiledSwJs(), vm.createContext(coldWin));
    expect(coldWin.__tonaCoiReloading).toBe(true);
    await new Promise((r) => setTimeout(r, 10));
    expect(registeredUrls).toEqual(['https://user.github.io/my-repo/sw.js?coi=1']);
    swListeners.get('controllerchange')?.();
    expect(reloadCount).toBe(1);

    const isolatedWin = makeWindowScope({ crossOriginIsolated: true, isTopWindow: true, hasController: true });
    vm.runInContext(readCompiledSwJs(), vm.createContext(isolatedWin));
    expect(isolatedWin.__tonaCoiReloading).toBe(false);
    expect(await (isolatedWin.__tonaCoiReady as Promise<boolean>)).toBe(true);
    expect(sessionStore.size).toBe(0);

    // Verify async SW registration rejection resolves __tonaCoiReady to true without softlocking!
    const failingSwWin = makeWindowScope({ crossOriginIsolated: false, isTopWindow: true, hasController: false });
    (failingSwWin.navigator as { serviceWorker: { register: () => Promise<never> } }).serviceWorker.register =
      async () => {
        throw new Error('ServiceWorker disabled in private browsing');
      };
    vm.runInContext(readCompiledSwJs(), vm.createContext(failingSwWin));
    expect(await (failingSwWin.__tonaCoiReady as Promise<boolean>)).toBe(true);
    expect(failingSwWin.__tonaCoiReloading).toBe(false);

    // Verify declarative data-boot-scripts in tona/web/index.html mounts zero scripts during pre-reload COI
    // bootstrap and mounts all ordered studio scripts + flutter_bootstrap.js once isolated!
    const indexHtml = fs.readFileSync(path.join(COMPILED_WEB_DIR, 'index.html'), 'utf8');
    expect(indexHtml.includes('<script>')).toBe(false);
    const bootMatch = indexHtml.match(/data-boot-scripts="([^"]+)"/);
    const flutterMatch = indexHtml.match(/data-flutter-bootstrap="([^"]+)"/);
    expect(bootMatch?.[1]).toBeTruthy();
    expect(flutterMatch?.[1]).toBe('flutter_bootstrap.js');

    const mountedDuringReload: Array<{ src: string; async: boolean }> = [];
    const reloadDocWin = makeWindowScope({ crossOriginIsolated: false, isTopWindow: true, hasController: false });
    reloadDocWin.document = {
      baseURI: 'https://user.github.io/my-repo/',
      readyState: 'complete',
      body: { appendChild: (el: { src: string; async: boolean }) => mountedDuringReload.push(el) },
      createElement: () => ({ src: '', async: true }),
      getElementById: (id: string) =>
        id === 'tona-studio-loader'
          ? {
              getAttribute: (attr: string) =>
                attr === 'data-boot-scripts'
                  ? (bootMatch?.[1] ?? null)
                  : attr === 'data-flutter-bootstrap'
                    ? (flutterMatch?.[1] ?? null)
                    : null,
            }
          : null,
    };
    vm.runInContext(readCompiledSwJs(), vm.createContext(reloadDocWin));
    await new Promise((r) => setTimeout(r, 10));
    expect(mountedDuringReload).toEqual([]);

    const mountedWhenIsolated: Array<{ src: string; async: boolean }> = [];
    const domReadyBox: { listener: (() => void) | null } = { listener: null };
    const isolatedDocWin = makeWindowScope({ crossOriginIsolated: true, isTopWindow: true, hasController: true });
    isolatedDocWin.document = {
      baseURI: 'https://user.github.io/my-repo/',
      readyState: 'loading',
      body: { appendChild: (el: { src: string; async: boolean }) => mountedWhenIsolated.push(el) },
      createElement: () => ({ src: '', async: true }),
      addEventListener: (type: string, fn: () => void) => {
        if (type === 'DOMContentLoaded') domReadyBox.listener = fn;
      },
      getElementById: (id: string) =>
        id === 'tona-studio-loader'
          ? {
              getAttribute: (attr: string) =>
                attr === 'data-boot-scripts'
                  ? (bootMatch?.[1] ?? null)
                  : attr === 'data-flutter-bootstrap'
                    ? (flutterMatch?.[1] ?? null)
                    : null,
            }
          : null,
    };
    vm.runInContext(readCompiledSwJs(), vm.createContext(isolatedDocWin));
    await new Promise((r) => setTimeout(r, 10));
    expect(mountedWhenIsolated).toEqual([]);
    domReadyBox.listener?.();
    expect(mountedWhenIsolated.map((s) => s.src)).toEqual([
      'pkg/tonband_wasm.js',
      'telemetry_decoder.js',
      'live_session_bridge.js',
      'wasm_plugin_host.js',
      'tona_rust_worklet.js',
      'web_video_muxer.js',
      'tonband.js',
      'flutter_bootstrap.js',
    ]);
    expect(mountedWhenIsolated.slice(0, 7).every((s) => s.async === false)).toBe(true);
    expect(mountedWhenIsolated[7]?.async).toBe(true);
  });
});
