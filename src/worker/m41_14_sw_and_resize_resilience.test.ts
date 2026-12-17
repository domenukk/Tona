import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { compileWorkerSources } from './test_support/compile_worker_sources';

const REPO_ROOT = path.resolve(__dirname, '..', '..');
const COMPILED_DIR = path.join(REPO_ROOT, 'target', 'vitest_m41_14_sw_resize_compile');
const MINIMAL_VALID_WASM = new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);

interface FallbackNodeLike {
  readonly context: unknown;
  readonly port: {
    onmessage: ((ev: { data: unknown }) => void) | null;
    postMessage(msg: Record<string, unknown>, transfer?: readonly Transferable[]): void;
  };
  ensureScheduledPump(): boolean;
  connect(dest: unknown): unknown;
  disconnect(dest?: unknown): void;
}

interface WorkletProcessorCtor {
  mountFallbackNode(
    ctx: unknown,
    wasmBytes: WebAssembly.Module | ArrayBuffer | null,
    onMsg: ((ev: MessageEvent) => void) | null,
  ): FallbackNodeLike;
}

beforeAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
  compileWorkerSources(REPO_ROOT, COMPILED_DIR);
});

afterAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
});

function readCompiledJs(fileName: string): string {
  return fs.readFileSync(path.join(COMPILED_DIR, fileName), 'utf8');
}

function bootAudioVm(extraScope: Record<string, unknown> = {}): {
  readonly WorkletCtor: WorkletProcessorCtor;
  readonly scope: Record<string, unknown>;
} {
  const scope: Record<string, unknown> = {
    Float32Array, Uint8Array, Int32Array, ArrayBuffer, DataView,
    Map, Set, Math, Number, String, Boolean, Object, Array, JSON, Date,
    Promise, Error, Response, Headers, WebAssembly, console,
    setTimeout, clearTimeout, setInterval, clearInterval,
    sampleRate: 48000,
    performance: { now: () => 0.0 },
    ...extraScope,
  };
  scope.globalThis = scope;
  scope.self = scope;
  const ctx = vm.createContext(scope);
  vm.runInContext(readCompiledJs('telemetry_decoder.js'), ctx);
  vm.runInContext(readCompiledJs('tona_rust_worklet.js'), ctx);
  vm.runInContext(readCompiledJs('tonband.js'), ctx);
  return {
    WorkletCtor: scope.TonaRustAudioWorkletProcessor as WorkletProcessorCtor,
    scope,
  };
}

describe('M41.14 sw.ts WASM preload, ignoreVary offline CacheStorage & adaptive resize lookahead resilience', () => {
  it('injects idempotent WASM <link rel="preload" as="fetch" crossorigin="anonymous"> tags in sw.ts only when not COI-reloading', async () => {
    const swJs = readCompiledJs('sw.js');

    interface MountedLink {
      rel: string;
      as: string;
      href: string;
      crossOrigin: string;
      attrs: Record<string, string>;
      setAttribute(name: string, value: string): void;
    }
    interface MountedScript {
      src: string;
      async: boolean;
    }

    const runWindowSw = async (opts: {
      crossOriginIsolated: boolean;
      dataWasmPreloads?: string | null;
      existingSelectors?: readonly string[];
    }) => {
      const headLinks: MountedLink[] = [];
      const bodyScripts: MountedScript[] = [];
      const appendOrder: string[] = [];

      const win: Record<string, unknown> = {
        crossOriginIsolated: opts.crossOriginIsolated,
        isSecureContext: true,
        sessionStorage: { getItem: () => null, setItem: () => undefined, removeItem: () => undefined },
        navigator: {
          serviceWorker: {
            controller: opts.crossOriginIsolated ? {} : null,
            register: async () => ({ active: {} }),
            addEventListener: () => undefined,
          },
        },
        location: { href: 'https://tona.local/', reload: () => undefined },
        document: {
          baseURI: 'https://tona.local/',
          readyState: 'complete',
          head: {
            appendChild: (el: MountedLink) => {
              headLinks.push(el);
              appendOrder.push(`link:${el.href}`);
            },
          },
          body: {
            appendChild: (el: MountedScript) => {
              bodyScripts.push(el);
              appendOrder.push(`script:${el.src}`);
            },
          },
          querySelector: (sel: string) => (opts.existingSelectors?.includes(sel) ? {} : null),
          createElement: (tag: string) =>
            tag === 'link'
              ? {
                  rel: '',
                  as: '',
                  href: '',
                  crossOrigin: '',
                  attrs: {} as Record<string, string>,
                  setAttribute(name: string, value: string) {
                    this.attrs[name] = value;
                  },
                }
              : { src: '', async: true },
          getElementById: (id: string) =>
            id === 'tona-studio-loader'
              ? {
                  getAttribute: (attr: string) => {
                    if (attr === 'data-boot-scripts') return 'tona_rust_worklet.js,tonband.js';
                    if (attr === 'data-flutter-bootstrap') return 'flutter_bootstrap.js';
                    if (attr === 'data-wasm-preloads') return opts.dataWasmPreloads ?? null;
                    return null;
                  },
                }
              : null,
        },
        console,
        URL,
        Promise,
        Set,
        setTimeout,
        clearTimeout,
      };
      win.window = win;
      win.self = win;
      win.top = win;
      vm.runInContext(swJs, vm.createContext(win));
      await new Promise<void>((r) => setTimeout(r, 15));
      return { headLinks, bodyScripts, appendOrder, win };
    };

    // 1. Pre-reload COI bootstrap: zero preload links and zero boot scripts.
    const reloading = await runWindowSw({ crossOriginIsolated: false });
    expect(reloading.win.__tonaCoiReloading).toBe(true);
    expect(reloading.headLinks).toHaveLength(0);
    expect(reloading.bodyScripts).toHaveLength(0);

    // 2. Isolated boot: preloads ONLY Window-fetched pkg/tonband_wasm_bg.wasm into <head> BEFORE boot scripts into <body>
    //    (never redundantly preloads worker-only pkg/tona_studio_wasm_bg.wasm on Window).
    const isolated = await runWindowSw({ crossOriginIsolated: true });
    expect(isolated.headLinks.map((l) => ({ rel: l.rel, as: l.as, href: l.href, crossOrigin: l.crossOrigin }))).toEqual([
      { rel: 'preload', as: 'fetch', href: 'pkg/tonband_wasm_bg.wasm', crossOrigin: 'anonymous' },
    ]);
    expect(isolated.headLinks.some((l) => l.href.includes('tona_studio_wasm_bg.wasm'))).toBe(false);
    expect(isolated.appendOrder.slice(0, 2)).toEqual([
      'link:pkg/tonband_wasm_bg.wasm',
      'script:tona_rust_worklet.js',
    ]);

    // 3. Override attribute + existing DOM link deduplication: never inserts duplicate <link> tags.
    const custom = await runWindowSw({
      crossOriginIsolated: true,
      dataWasmPreloads: 'pkg/custom_a.wasm, pkg/already_present.wasm, pkg/custom_a.wasm',
      existingSelectors: ['link[rel="preload"][href="pkg/already_present.wasm"]'],
    });
    expect(custom.headLinks.map((l) => l.href)).toEqual(['pkg/custom_a.wasm']);
  });

  it('passes { ignoreVary: true } on sw.ts CacheStorage lookups and serves 200 OK offline for Vary: Accept-Encoding, Origin WASM assets', async () => {
    const swJs = readCompiledJs('sw.js');
    const origin = 'https://studio.local';
    let online = true;
    const listeners = new Map<string, (ev: Record<string, unknown>) => void>();
    const matchOptionsSeen: Array<{ url: string; options: CacheQueryOptions | undefined }> = [];

    interface StoredEntry {
      readonly reqHeaders: Headers;
      readonly resp: Response;
    }
    const stores = new Map<string, Map<string, StoredEntry>>();
    const getStore = (cacheName: string): Map<string, StoredEntry> => {
      const existing = stores.get(cacheName);
      if (existing) return existing;
      const created = new Map<string, StoredEntry>();
      stores.set(cacheName, created);
      return created;
    };

    const matchesVary = (entry: StoredEntry, queryHeaders: Headers, ignoreVary: boolean): boolean => {
      if (ignoreVary) return true;
      const vary = entry.resp.headers.get('Vary');
      if (!vary) return true;
      for (const rawName of vary.split(',')) {
        const name = rawName.trim().toLowerCase();
        if (!name) continue;
        if (name === '*') return false;
        if ((entry.reqHeaders.get(name) ?? null) !== (queryHeaders.get(name) ?? null)) {
          return false;
        }
      }
      return true;
    };

    const lookupInStore = (
      store: Map<string, StoredEntry>,
      req: Request | string,
      options?: CacheQueryOptions,
    ): Response | undefined => {
      const rawUrl = typeof req === 'string' ? new URL(req, `${origin}/`).href : req.url;
      const queryHeaders = typeof req === 'string' ? new Headers() : new Headers(req.headers);
      const ignoreSearch = Boolean(options?.ignoreSearch);
      const ignoreVary = Boolean(options?.ignoreVary);
      const targetKey = ignoreSearch ? rawUrl.split('?')[0] ?? rawUrl : rawUrl;
      for (const [storedUrl, entry] of store.entries()) {
        const candidateKey = ignoreSearch ? storedUrl.split('?')[0] ?? storedUrl : storedUrl;
        if (candidateKey === targetKey && matchesVary(entry, queryHeaders, ignoreVary)) {
          return entry.resp.clone();
        }
      }
      return undefined;
    };

    const cacheStorage = {
      open: async (name: string) => ({
        add: async (asset: string) => {
          const fullUrl = new URL(asset, `${origin}/`).href;
          getStore(name).set(fullUrl, {
            reqHeaders: new Headers({ Origin: origin }),
            resp: new Response(`precached:${asset}`, {
              status: 200,
              headers: { 'Content-Type': 'text/html', Vary: 'Accept-Encoding, Origin' },
            }),
          });
        },
        put: async (req: Request | string, resp: Response) => {
          const fullUrl = typeof req === 'string' ? new URL(req, `${origin}/`).href : req.url;
          const reqHeaders = typeof req === 'string' ? new Headers() : new Headers(req.headers);
          getStore(name).set(fullUrl, { reqHeaders, resp });
        },
        match: async (req: Request | string, options?: CacheQueryOptions) => {
          const fullUrl = typeof req === 'string' ? new URL(req, `${origin}/`).href : req.url;
          matchOptionsSeen.push({ url: fullUrl, options });
          return lookupInStore(getStore(name), req, options);
        },
      }),
      keys: async () => Array.from(stores.keys()),
      delete: async (name: string) => stores.delete(name),
      match: async (req: Request | string, options?: CacheQueryOptions) => {
        const fullUrl = typeof req === 'string' ? new URL(req, `${origin}/`).href : req.url;
        matchOptionsSeen.push({ url: fullUrl, options });
        for (const store of stores.values()) {
          const hit = lookupInStore(store, req, options);
          if (hit) return hit;
        }
        return undefined;
      },
    };

    const swScope: Record<string, unknown> = {
      console,
      URL,
      URLSearchParams,
      Request,
      Response,
      Headers,
      location: new URL(`${origin}/sw.js`),
      caches: cacheStorage,
      fetch: async (req: Request) => {
        if (!online) throw new TypeError('Failed to fetch (offline)');
        const resp = new Response(MINIMAL_VALID_WASM, {
          status: 200,
          headers: {
            'Content-Type': 'application/wasm',
            Vary: 'Accept-Encoding, Origin',
          },
        });
        Object.defineProperty(resp, 'type', { value: 'basic' });
        void req;
        return resp;
      },
      skipWaiting: async () => undefined,
      clients: { claim: async () => undefined },
      addEventListener: (type: string, fn: (ev: Record<string, unknown>) => void) => listeners.set(type, fn),
    };
    swScope.self = swScope;

    vm.runInContext(swJs, vm.createContext(swScope));

    const dispatchFetch = async (request: unknown): Promise<Response> => {
      const waitTasks: Promise<unknown>[] = [];
      const box: { value: Promise<Response> | Response | null } = { value: null };
      listeners.get('fetch')?.({
        request,
        waitUntil: (p: Promise<unknown>) => waitTasks.push(p),
        respondWith: (r: Promise<Response> | Response) => {
          box.value = r;
        },
      });
      if (!box.value) throw new Error('sw.ts fetch listener did not call respondWith');
      const resp = await box.value;
      await Promise.all(waitTasks);
      return resp;
    };

    // Seed ./index.html with Vary: Accept-Encoding, Origin + Origin header (simulating tona-server).
    const cache = await cacheStorage.open('tona-studio-shell-v16');
    await cache.add('./index.html');

    // 1. Online fetch with Origin header caches /pkg/tonband_wasm_bg.wasm with Vary: Accept-Encoding, Origin.
    const onlineResp = await dispatchFetch(
      new Request(`${origin}/pkg/tonband_wasm_bg.wasm`, { headers: { Origin: origin } }),
    );
    expect(onlineResp.status).toBe(200);

    // 2. Go offline: same-origin fetch WITHOUT Origin header MUST hit CacheStorage (200 OK, NOT 503!).
    online = false;
    matchOptionsSeen.length = 0;

    const offlineExact = await dispatchFetch(new Request(`${origin}/pkg/tonband_wasm_bg.wasm`));
    expect(offlineExact.status).toBe(200);
    expect(offlineExact.headers.get('Cross-Origin-Embedder-Policy')).toBe('require-corp');
    expect(Array.from(new Uint8Array(await offlineExact.arrayBuffer()))).toEqual(Array.from(MINIMAL_VALID_WASM));

    // 3. Offline versioned (?v=42) immutable path falls back via { ignoreSearch: true, ignoreVary: true }.
    const offlineVersioned = await dispatchFetch(new Request(`${origin}/pkg/tonband_wasm_bg.wasm?v=42`));
    expect(offlineVersioned.status).toBe(200);
    expect(Array.from(new Uint8Array(await offlineVersioned.arrayBuffer()))).toEqual(Array.from(MINIMAL_VALID_WASM));

    // 4. Offline unversioned query-string (?cb=1) network-first fallback uses { ignoreSearch: true, ignoreVary: true }.
    const offlineQuery = await dispatchFetch(new Request(`${origin}/pkg/tonband_wasm_bg.wasm?cb=1`));
    expect(offlineQuery.status).toBe(200);
    expect(Array.from(new Uint8Array(await offlineQuery.arrayBuffer()))).toEqual(Array.from(MINIMAL_VALID_WASM));

    // 5. Offline navigation fallback serves cached ./index.html despite Vary: Accept-Encoding, Origin.
    const offlineNav = await dispatchFetch({
      method: 'GET',
      url: `${origin}/studio`,
      mode: 'navigate',
      headers: new Headers(),
    });
    expect(offlineNav.status).toBe(200);
    expect(await offlineNav.text()).toBe('precached:./index.html');

    // 6. Every CacheStorage match call issued by sw.ts during offline lookups passed { ignoreVary: true }.
    expect(matchOptionsSeen.length).toBeGreaterThanOrEqual(6);
    expect(matchOptionsSeen.every((call) => call.options?.ignoreVary === true)).toBe(true);
  });

  it('boosts fallback lookahead on underrun and capture-phase window resize, relaxes after clean audio, and removes resize listener on disconnect', () => {
    const sliceDur = 1024 / 48000;
    const ctxState = { state: 'running', currentTime: 0.0 };
    const timerBox: { tick: (() => void) | null } = { tick: null };
    const startedAtList: number[] = [];
    const activeResize = new Set<() => void>();
    const added: Array<{ type: string; fn: () => void; opts: unknown }> = [];
    const removed: Array<{ type: string; fn: () => void; opts: unknown }> = [];

    const fakeWindow = {
      addEventListener: (type: string, fn: () => void, opts?: unknown) => {
        added.push({ type, fn, opts });
        if (type === 'resize') activeResize.add(fn);
      },
      removeEventListener: (type: string, fn: () => void, opts?: unknown) => {
        removed.push({ type, fn, opts });
        if (type === 'resize') activeResize.delete(fn);
      },
    };

    const fakeCtx = {
      sampleRate: 48000,
      destination: {},
      get state() {
        return ctxState.state;
      },
      get currentTime() {
        return ctxState.currentTime;
      },
      createBuffer: (ch: number, len: number, sr: number) => {
        const data = Array.from({ length: ch }, () => new Float32Array(len));
        return {
          numberOfChannels: ch,
          length: len,
          sampleRate: sr,
          getChannelData: (c: number) => data[c] ?? data[0],
        };
      },
      createBufferSource: () => ({
        buffer: null as unknown,
        onended: null as (() => void) | null,
        connect: (d: unknown) => d,
        disconnect: () => {},
        stop: () => {},
        start: (when: number) => {
          startedAtList.push(when);
        },
      }),
    };

    const { WorkletCtor } = bootAudioVm({
      window: fakeWindow,
      setInterval: (fn: () => void) => {
        timerBox.tick = fn;
        return 1;
      },
      clearInterval: () => {
        timerBox.tick = null;
      },
    });
    added.length = 0;
    removed.length = 0;

    const node = WorkletCtor.mountFallbackNode(fakeCtx, null, null);
    expect(added).toHaveLength(0);

    node.port.postMessage({ type: 'set_playing', playing: true, bpm: 120 });
    expect(added).toHaveLength(1);
    expect(added[0]?.type).toBe('resize');
    expect(added[0]?.opts).toEqual({ capture: true, passive: true });

    const horizon = () => (startedAtList[startedAtList.length - 1] ?? 0) + sliceDur - ctxState.currentTime;
    expect(horizon()).toBeGreaterThanOrEqual(0.24);
    expect(horizon()).toBeLessThan(0.30);

    ctxState.currentTime = 1.0;
    timerBox.tick?.();
    expect(horizon()).toBeGreaterThanOrEqual(0.36);
    expect(horizon()).toBeLessThan(0.42);

    let relaxedBelow36 = false;
    for (let i = 0; i < 450; i++) {
      ctxState.currentTime += 0.02;
      timerBox.tick?.();
      if (i > 400 && horizon() < 0.36) relaxedBelow36 = true;
    }
    expect(relaxedBelow36).toBe(true);

    const beforeResize = startedAtList.length;
    const expectedCont = (startedAtList[beforeResize - 1] ?? 0) + sliceDur;
    for (const fn of activeResize) fn();
    expect(startedAtList.length).toBeGreaterThan(beforeResize);
    expect(startedAtList[beforeResize]).toBeCloseTo(expectedCont, 6);
    expect(horizon()).toBeGreaterThanOrEqual(0.72);

    node.disconnect();
    expect(removed).toEqual([{ type: 'resize', fn: added[0]?.fn, opts: { capture: true } }]);
    expect(activeResize.size).toBe(0);

    const afterDisconnect = startedAtList.length;
    added[0]?.fn();
    expect(startedAtList.length).toBe(afterDisconnect);
  });
});
