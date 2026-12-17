import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { compileWorkerSources } from './test_support/compile_worker_sources';

const REPO_ROOT = path.resolve(__dirname, '..', '..');
const COMPILED_DIR = path.join(REPO_ROOT, 'target', 'vitest_worker_compile');

beforeAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
  compileWorkerSources(REPO_ROOT, COMPILED_DIR);
});

afterAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
});

function readCompiledWorkerJs(jsFileName: string): string {
  return fs.readFileSync(path.join(COMPILED_DIR, jsFileName), 'utf8');
}

interface PostedWorkerMessage {
  readonly type?: string;
  readonly projectId?: string;
  readonly hasWasm?: boolean;
  readonly hasEnvelopeHandler?: boolean;
  readonly envelope?: unknown;
  readonly rev?: number;
}

interface RecordedTakeArgs {
  readonly trackId: string;
  readonly takeName: string;
  readonly pcmLeft: Float32Array;
  readonly pcmRight: Float32Array;
  readonly sampleRate: number;
}

function baseVmGlobals(extra: Record<string, unknown> = {}): Record<string, unknown> {
  const scope: Record<string, unknown> = {
    Float32Array, Uint8Array, Int32Array, ArrayBuffer, DataView, Map, Set, Math, Number, String, Boolean, Object, JSON, Date, console,
    ...extra,
  };
  scope.globalThis = scope;
  scope.self = scope;
  return scope;
}

describe('src/worker/tona_studio_worker.ts protocol & project coordination', () => {
  function bootStudioWorkerVm(initialHash = '', enableBinaryTelemFastPath = true) {
    const posted: PostedWorkerMessage[] = [];
    const requestedLocks: string[] = [];
    const broadcastMessages: unknown[] = [];
    const initializedProjects: string[] = [];
    const recordedTakes: RecordedTakeArgs[] = [];
    const ingestedTelemetryF32: { readonly f32: Float32Array; readonly isPlaying: boolean }[] = [], ingestedTelemetryJson: string[] = [], opfsFiles: string[] = [];
    let broadcastReceiver: ((ev: { data: unknown }) => void) | null = null;
    const outcomeJson = JSON.stringify({ response: { type: 'delta_ack', rev: 7 }, shouldPersist: true, persistedStateJson: '{"rev":7}', broadcastEnvelope: { rev: 7, slice: 'ArrangementSlice' } });
    class FakeBroadcastChannel {
      readonly name: string; onmessage: ((ev: { data: unknown }) => void) | null = null;
      constructor(name: string) { this.name = name; broadcastReceiver = (ev) => this.onmessage?.(ev); }
      postMessage(msg: unknown): void { broadcastMessages.push({ channel: this.name, msg }); }
      close(): void { broadcastReceiver = null; }
    }
    const noopAccessHandle = { truncate: () => undefined, write: () => 0, read: () => 0, flush: () => undefined, getSize: () => 0, close: () => undefined };
    const wasmStub = Object.assign(async () => undefined, {
      tona_studio_wasm_init: () => initializedProjects.push('__init__'),
      tona_studio_wasm_init_for_project: (pid: string) => initializedProjects.push(pid),
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_ingest_audio_telemetry: (json: string) => { ingestedTelemetryJson.push(json); return true; },
      ...(enableBinaryTelemFastPath ? { tona_studio_wasm_ingest_audio_telemetry_f32: (f32: Float32Array, isPlaying: boolean) => { ingestedTelemetryF32.push({ f32, isPlaying }); return true; } } : {}),
      tona_studio_wasm_register_recorded_take_pcm: (trackId: string, takeName: string, pcmLeft: Float32Array, pcmRight: Float32Array, sampleRate: number) => { recordedTakes.push({ trackId, takeName, pcmLeft, pcmRight, sampleRate }); return true; },
      tona_studio_wasm_save_samples_manifest_json: () => '{"samples":["take1.wav"]}',
      tona_studio_wasm_load_samples_manifest_json: () => true,
      tona_studio_wasm_attach_opfs_sync_handle: () => true,
      tona_studio_wasm_handle_envelope: (bytes: Uint8Array) => bytes,
      tona_studio_wasm_execute_bridge_command_json: () => '{"ok":true}',
      tona_studio_wasm_dispatch_worker_message_json: () => '{"ok":true}',
      tona_studio_wasm_dispatch_js_event: () => outcomeJson,
      tona_studio_wasm_tick_telemetry: () => new Uint8Array(0),
      tona_studio_wasm_tick_telemetry_json: () => '{"beat":4.5}',
      tona_studio_wasm_save_snapshot: () => new Uint8Array([1, 2, 3]),
      tona_studio_wasm_load_snapshot: () => true,
      tona_studio_wasm_get_state_json: () => '{"rev":1}',
      tona_studio_wasm_load_state_json: () => true,
    });
    const selfObj = baseVmGlobals({
      wasm_bindgen: wasmStub, location: { hash: initialHash },
      postMessage: (msg: PostedWorkerMessage) => posted.push(msg), onmessage: null,
      BroadcastChannel: FakeBroadcastChannel, crypto: globalThis.crypto, TextDecoder, setInterval, clearInterval,
      navigator: {
        storage: {
          persist: async () => true,
          getDirectory: async () => ({ getDirectoryHandle: async () => ({ getFileHandle: async (name: string) => { opfsFiles.push(name); return { createSyncAccessHandle: async () => noopAccessHandle }; } }) }),
        },
        locks: { request: async (name: string, _opts: unknown, cb: () => Promise<void>) => { requestedLocks.push(name); void cb(); } },
      },
    });
    vm.runInContext(readCompiledWorkerJs('tona_studio_worker.js'), vm.createContext(selfObj));
    return {
      send: async (data: unknown) => { const h = selfObj.onmessage as ((ev: { data: unknown }) => Promise<void> | void) | null; if (!h) throw new Error('workerScope.onmessage was not registered'); await h({ data }); },
      emitRemoteBroadcast: (data: unknown) => broadcastReceiver?.({ data }),
      posted, requestedLocks, broadcastMessages, initializedProjects,
      recordedTakes,
      ingestedTelemetryF32,
      ingestedTelemetryJson,
      opfsFiles,
    };
  }

  it('sanitizes #s=<hash> project IDs, acquires scoped OPFS/WebLock, and falls back to default_project', async () => {
    const harness = bootStudioWorkerVm('#s=session_alpha-09&mode=live$bad!');
    await harness.send(JSON.stringify({ type: 'init' }));

    expect(harness.initializedProjects).toEqual(['session_alpha-09']);
    expect(harness.requestedLocks).toEqual(['tona_project_session_alpha-09']);
    expect(harness.opfsFiles).toEqual(['project_session_alpha-09.snap']);
    expect(harness.posted).toContainEqual({
      type: 'wasm_ready',
      projectId: 'session_alpha-09',
      hasWasm: true,
      hasEnvelopeHandler: true,
    });

    const fallbackHarness = bootStudioWorkerVm('#s=$$$***');
    await fallbackHarness.send({ type: 'init' });
    expect(fallbackHarness.initializedProjects).toEqual(['default_project']);
    expect(fallbackHarness.opfsFiles).toEqual(['project_default_project.snap']);
  });

  it('dispatches JS events, relays BroadcastChannel state_delta, and ingests recorded take PCM from audioPort', async () => {
    const harness = bootStudioWorkerVm();
    let portMessageHandler: ((ev: { data: unknown }) => void) | null = null;
    const fakeAudioPort = {
      postMessage: () => undefined,
      start: () => undefined,
      set onmessage(fn: ((ev: { data: unknown }) => void) | null) {
        portMessageHandler = fn;
      },
      get onmessage() {
        return portMessageHandler;
      },
    };

    await harness.send({ type: 'init', projectId: 'jam_42', audioPort: fakeAudioPort });
    await harness.send({ type: 'client_envelope', seq: 1 });

    expect(harness.posted).toContainEqual({ type: 'delta_ack', rev: 7 });
    expect(harness.broadcastMessages).toEqual([
      {
        channel: 'tona_project_jam_42',
        msg: { type: 'state_delta', envelope: { rev: 7, slice: 'ArrangementSlice' } },
      },
    ]);

    harness.emitRemoteBroadcast({ type: 'state_delta', envelope: { rev: 8 } });
    expect(harness.posted).toContainEqual({ type: 'remote_state_delta', envelope: { rev: 8 } });

    if (!portMessageHandler) throw new Error('audioPort.onmessage was not wired');
    const callHandler: (ev: { data: unknown }) => void = portMessageHandler;
    callHandler({
      data: {
        type: 'take_recording_stopped',
        trackId: 'lead',
        takeName: 'lead_vocal_take',
        pcmLeft: new Float32Array([0.5, -0.5]),
        pcmRight: new Float32Array([0.25, -0.25]),
        sampleRate: 48000,
      },
    });

    expect(harness.recordedTakes).toHaveLength(1);
    expect(harness.recordedTakes[0]?.trackId).toBe('lead');
    expect(harness.recordedTakes[0]?.takeName).toBe('lead_vocal_take');
    expect(Array.from(harness.recordedTakes[0]?.pcmLeft ?? [])).toEqual([0.5, -0.5]);

    const binaryTelem = new Float32Array(460);
    binaryTelem[0] = 3.25;
    binaryTelem[1] = 136.0;
    callHandler({
      data: {
        type: 'telemetry',
        telemetryF32: binaryTelem,
        isPlaying: true,
      },
    });
    expect(harness.ingestedTelemetryF32).toHaveLength(1);
    expect(harness.ingestedTelemetryF32[0]?.isPlaying).toBe(true);
    expect(harness.ingestedTelemetryF32[0]?.f32[0]).toBeCloseTo(3.25, 5);
    expect(harness.ingestedTelemetryJson).toHaveLength(0);

    // Also verify off-audio-thread JSON fallback in Studio Worker when f32 export is absent
    const jsonFallbackHarness = bootStudioWorkerVm('', false);
    let fallbackPortHandler: ((ev: { data: unknown }) => void) | null = null;
    await jsonFallbackHarness.send({
      type: 'init',
      projectId: 'jam_43',
      audioPort: {
        postMessage: () => undefined,
        start: () => undefined,
        set onmessage(fn: ((ev: { data: unknown }) => void) | null) {
          fallbackPortHandler = fn;
        },
        get onmessage() {
          return fallbackPortHandler;
        },
      },
    });
    if (!fallbackPortHandler) throw new Error('fallbackPortHandler was not wired');
    const callFallback: (ev: { data: unknown }) => void = fallbackPortHandler;
    callFallback({ data: { type: 'telemetry', telemetryF32: binaryTelem, isPlaying: false } });
    expect(jsonFallbackHarness.ingestedTelemetryJson).toHaveLength(1);
    const fallbackParsed = JSON.parse(jsonFallbackHarness.ingestedTelemetryJson[0] ?? '{}') as {
      current_beat: number;
      bpm: number;
      is_running: boolean;
      scope_samples: number[];
      spectrum_bins: number[];
    };
    expect(fallbackParsed.current_beat).toBeCloseTo(3.25, 5);
    expect(fallbackParsed.bpm).toBeCloseTo(136.0, 5);
    expect(fallbackParsed.is_running).toBe(false);
    expect(fallbackParsed.scope_samples).toHaveLength(128);
    expect(fallbackParsed.spectrum_bins).toHaveLength(64);
  });
});

describe('src/worker/sw.ts offline Service Worker caching & fallback strategy', () => {
  it('precaches shell assets on install, prunes old caches on activate, and serves cached index.html offline', async () => {
    const stores = new Map<string, Map<string, Response>>([['tona-studio-shell-legacy-v1', new Map()]]);
    const listeners = new Map<string, (ev: Record<string, unknown>) => void>();
    let online = true, skippedWaiting = false, claimedClients = false;
    const getStore = (cacheName: string): Map<string, Response> => { const cur = stores.get(cacheName); if (cur) return cur; const m = new Map<string, Response>(); stores.set(cacheName, m); return m; };
    const cacheStorage = {
      open: async (name: string) => ({
        add: async (asset: string) => { if (asset.endsWith('absent_optional.wav')) throw new Error('404 Not Found'); getStore(name).set(new URL(asset, 'https://studio.local/').href, new Response(`cached:${asset}`, { status: 200 })); },
        put: async (req: Request, resp: Response) => { getStore(name).set(req.url, resp); },
      }),
      keys: async () => Array.from(stores.keys()),
      delete: async (name: string) => stores.delete(name),
      match: async (req: Request | string, opts?: { ignoreSearch?: boolean }) => {
        const rawUrl = typeof req === 'string' ? new URL(req, 'https://studio.local/').href : req.url;
        const lookupUrl = opts?.ignoreSearch ? rawUrl.split('?')[0] ?? rawUrl : rawUrl;
        for (const store of stores.values()) { const hit = store.get(lookupUrl); if (hit) return hit.clone(); }
        return undefined;
      },
    };
    const swGlobal = baseVmGlobals({
      caches: cacheStorage,
      fetch: async (req: Request) => { if (!online) throw new Error('offline'); return new Response(`live:${req.url}`, { status: 200 }); },
      skipWaiting: async () => { skippedWaiting = true; },
      clients: { claim: async () => void (claimedClients = true) },
      addEventListener: (type: string, fn: (ev: Record<string, unknown>) => void) => listeners.set(type, fn),
      URL, Request, Response, Headers,
    });
    vm.runInContext(readCompiledWorkerJs('sw.js'), vm.createContext(swGlobal));
    let pendingInstall: Promise<unknown> = Promise.resolve();
    listeners.get('install')?.({ waitUntil: (p: Promise<unknown>) => (pendingInstall = p) });
    await pendingInstall;
    expect(skippedWaiting).toBe(true);
    const activeCache = stores.get('tona-studio-shell-v16');
    expect(activeCache?.size).toBeGreaterThanOrEqual(40);
    expect(activeCache?.has('https://studio.local/main.dart.wasm')).toBe(true);
    expect(activeCache?.has('https://studio.local/main.dart.mjs')).toBe(true);
    expect(activeCache?.has('https://studio.local/canvaskit/skwasm.wasm')).toBe(true);
    expect(activeCache?.has('https://studio.local/favicon.ico')).toBe(true);
    expect(activeCache?.has('https://studio.local/assets/assets/examples_catalog.json')).toBe(true);
    expect(activeCache?.has('https://studio.local/canvaskit/skwasm_heavy.wasm')).toBe(false);
    expect(activeCache?.has('https://studio.local/canvaskit/canvaskit.wasm')).toBe(false);
    expect(activeCache?.has('https://studio.local/canvaskit/chromium/canvaskit.wasm')).toBe(false);
    expect(activeCache?.has('https://studio.local/main.dart.js')).toBe(false);
    expect(activeCache?.has('https://studio.local/assets/assets/fonts/RobotoMono-Regular.ttf')).toBe(true);
    expect(activeCache?.has('https://studio.local/samples/drum_break_120bpm.wav')).toBe(true);
    let pendingActivate: Promise<unknown> = Promise.resolve();
    listeners.get('activate')?.({ waitUntil: (p: Promise<unknown>) => (pendingActivate = p) });
    await pendingActivate;
    expect(claimedClients).toBe(true);
    expect(stores.has('tona-studio-shell-legacy-v1')).toBe(false);
    online = false;
    const dispatchFetch = async (request: unknown): Promise<Response> => {
      const box: { value: Promise<Response> | Response | null } = { value: null };
      listeners.get('fetch')?.({ request, respondWith: (r: Promise<Response> | Response) => { box.value = r; } });
      if (!box.value) throw new Error('fetch listener did not call respondWith');
      return await box.value;
    };
    expect(await (await dispatchFetch(new Request('https://studio.local/pkg/tonband_wasm_bg.wasm?v=11'))).text()).toBe('cached:./pkg/tonband_wasm_bg.wasm');
    expect(await (await dispatchFetch(new Request('https://studio.local/assets/assets/fonts/RobotoMono-Regular.ttf'))).text()).toBe('cached:./assets/assets/fonts/RobotoMono-Regular.ttf');
    expect(await (await dispatchFetch({ method: 'GET', url: 'https://studio.local/session', mode: 'navigate' })).text()).toBe('cached:./index.html');
  });

  it('bypasses CacheStorage interception for /api/*, /ws/*, Authorization, and X-Tona-Auth-Token requests while caching static shell assets', async () => {
    const stores = new Map<string, Map<string, Response>>(), listeners = new Map<string, (ev: Record<string, unknown>) => void>(), putUrls: string[] = [];
    const getStore = (cacheName: string): Map<string, Response> => { const cur = stores.get(cacheName); if (cur) return cur; const m = new Map<string, Response>(); stores.set(cacheName, m); return m; };
    const swGlobal = baseVmGlobals({
      caches: {
        open: async (name: string) => ({
          add: async (asset: string) => { getStore(name).set(new URL(asset, 'https://studio.local/').href, new Response(`cached:${asset}`, { status: 200 })); },
          put: async (req: Request, resp: Response) => { putUrls.push(req.url); getStore(name).set(req.url, resp); },
        }),
        keys: async () => Array.from(stores.keys()), delete: async (name: string) => stores.delete(name), match: async () => undefined,
      },
      fetch: async (req: Request) => { const resp = new Response(`live:${req.url}`, { status: 200 }); Object.defineProperty(resp, 'type', { value: 'basic' }); return resp; },
      skipWaiting: async () => undefined, clients: { claim: async () => undefined },
      addEventListener: (type: string, fn: (ev: Record<string, unknown>) => void) => listeners.set(type, fn),
      URL, Request, Response, Headers,
    });
    vm.runInContext(readCompiledWorkerJs('sw.js'), vm.createContext(swGlobal));
    const tryDispatchFetch = async (request: Request): Promise<Response | null> => {
      const box: { value: Promise<Response> | Response | null } = { value: null };
      listeners.get('fetch')?.({ request, respondWith: (r: Promise<Response> | Response) => { box.value = r; } });
      return box.value ? await box.value : null;
    };
    expect(await tryDispatchFetch(new Request('https://studio.local/api'))).toBeNull();
    expect(await tryDispatchFetch(new Request('https://studio.local/api/agent/status'))).toBeNull();
    expect(await tryDispatchFetch(new Request('https://studio.local/ws'))).toBeNull();
    expect(await tryDispatchFetch(new Request('https://studio.local/ws/session/jam42'))).toBeNull();
    expect(await tryDispatchFetch(new Request('https://studio.local/samples/private.wav', { headers: { Authorization: 'Bearer secret-token-123' } }))).toBeNull();
    expect(await tryDispatchFetch(new Request('https://studio.local/samples/private2.wav', { headers: { 'X-Tona-Auth-Token': 'secret-token-456' } }))).toBeNull();
    expect(putUrls).toEqual([]);
    const shellResp = await tryDispatchFetch(new Request('https://studio.local/tonband.js'));
    expect(shellResp).not.toBeNull();
    expect(await shellResp?.text()).toBe('live:https://studio.local/tonband.js');
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(putUrls).toContain('https://studio.local/tonband.js');
  });
});

describe('src/worker/tona_rust_worklet.ts + tonband.ts clock, meter loop, zero-alloc take recording & canonical res routing', () => {
  it('computes meter-aware loops, records stereo takes with zero Float32Array allocations in process(), and routes canonical res', () => {
    let float32AllocCount = 0;
    const CountingFloat32Array = new Proxy(Float32Array, {
      construct(target, argArray, newTarget) {
        float32AllocCount += 1;
        return Reflect.construct(target, argArray, newTarget) as Float32Array;
      },
    });

    const scope: Record<string, unknown> = {
      Float32Array: CountingFloat32Array,
      Uint8Array, Int32Array, ArrayBuffer, Map, Set, Math, Number, String, Boolean, Object, JSON, Date, console,
    };
    scope.globalThis = scope;
    scope.self = scope;

    const ctx = vm.createContext(scope);
    vm.runInContext(readCompiledWorkerJs('telemetry_decoder.js'), ctx);
    vm.runInContext(readCompiledWorkerJs('tona_rust_worklet.js'), ctx);
    vm.runInContext(readCompiledWorkerJs('tonband.js'), ctx);

    const workletCtor = scope.TonaRustAudioWorkletProcessor as {
      new (): {
        port: { postMessage: (msg: Record<string, unknown>) => void; onmessage: ((ev: { data: unknown }) => void) | null };
        process: (inputs: Float32Array[][], outputs: Float32Array[][]) => boolean;
      };
      computeCurrentBeat: (s: Record<string, unknown>, c: { state: string; currentTime: number }) => number;
    };

    const beatState = {
      currentBeat: 2.0, anchorBeat: 2.0, isPlaying: true, currentBpm: 120.0, anchorTime: 10.0,
      loopStart: 0.0, loopLen: 8.0, loopEnabled: true, peakL: 0.0, peakR: 0.0, lastTelemetryJson: null,
    };
    expect(workletCtor.computeCurrentBeat(beatState, { state: 'running', currentTime: 13.5 })).toBeCloseTo(1.0, 6);

    const bridge = scope.TonbandBridge as {
      loadScript: (src: string) => void;
      getLoopState: () => string;
      seekToBeat: (beat: number) => void;
      getCurrentBeat: () => number;
      setFilterCutoff: (hz: number) => void;
      setResonance: (res: number) => void;
    };
    bridge.loadScript(`bpm: 140
loop 2..6
`);
    expect(JSON.parse(bridge.getLoopState())).toEqual({
      loopStart: 4, loopLen: 16, loopEnabled: true, bpm: 140, hasScriptEvents: true,
    });

    // Verify meter: 3/4 (3.0 beats/bar) and meter: 5/4 (5.0 beats/bar) loop calculation
    bridge.loadScript(`bpm: 126
meter: 3/4
lead = PolySynth(waveform: #saw)
loop 2..6
`);
    expect(JSON.parse(bridge.getLoopState())).toEqual({
      loopStart: 3, loopLen: 12, loopEnabled: true, bpm: 126, hasScriptEvents: true,
    });
    bridge.loadScript(`bpm: 110
meter: 5/4
pad = PolySynth(waveform: #sine)
loop 2..4
`);
    expect(JSON.parse(bridge.getLoopState())).toEqual({
      loopStart: 5, loopLen: 10, loopEnabled: true, bpm: 110, hasScriptEvents: true,
    });

    bridge.seekToBeat(6.5);
    expect(bridge.getCurrentBeat()).toBeCloseTo(6.5, 6);

    const procInst = new workletCtor();
    const emitted: Record<string, unknown>[] = [];
    procInst.port.postMessage = (msg) => emitted.push(msg);
    procInst.port.onmessage?.({ data: { type: 'start_take_recording', trackId: 'gtr', startBeat: 4.0, maxDurationSec: 5 } });

    const inBlockL = new Float32Array(128);
    const inBlockR = new Float32Array(128);
    const outBlockL = new Float32Array(128);
    const outBlockR = new Float32Array(128);
    for (let i = 0; i < 128; i++) {
      inBlockL[i] = (i + 1) / 256;
      inBlockR[i] = -(i + 1) / 256;
    }
    const inputsWrapper = [[inBlockL, inBlockR]];
    const outputsWrapper = [[outBlockL, outBlockR]];

    // Reset allocation counter AFTER start_take_recording pre-allocation and run 200 real-time quanta
    float32AllocCount = 0;
    for (let block = 0; block < 200; block++) {
      procInst.process(inputsWrapper, outputsWrapper);
    }
    expect(float32AllocCount).toBe(0);

    procInst.port.onmessage?.({ data: { type: 'stop_take_recording', trackId: 'gtr', endBeat: 8.0 } });

    const stopped = emitted.find((m) => m.type === 'take_recording_stopped');
    expect(stopped?.trackId).toBe('gtr');
    const pcmL = stopped?.pcmLeft as Float32Array;
    const pcmR = stopped?.pcmRight as Float32Array;
    expect(pcmL.length).toBe(200 * 128);
    expect(pcmR.length).toBe(200 * 128);
    expect(pcmL[0]).toBeCloseTo(1 / 256, 6);
    expect(pcmR[0]).toBeCloseTo(-1 / 256, 6);
    expect(pcmL[127]).toBeCloseTo(128 / 256, 6);
    expect(pcmR[127]).toBeCloseTo(-128 / 256, 6);

    // Verify tonband.ts contains zero phantom master_filter or legacy resonance posts
    const compiledAudioJs = readCompiledWorkerJs('tonband.js');
    expect(compiledAudioJs).not.toContain('master_filter');
    expect(compiledAudioJs).not.toContain('paramName: "resonance"');
    expect(compiledAudioJs).toContain('paramName: "res"');
  });

  it('renders planar audio and 60 FPS binary telemetry in-place over WebAssembly.Memory with zero Float32Array allocations across 200 quanta', () => {
    const wasmMemory = new WebAssembly.Memory({ initial: 2 });
    const LEFT_PTR = 1024;
    const RIGHT_PTR = 2048;
    const TELEM_PTR = 4096;
    const QUANTUM_FRAMES = 128;
    const BINARY_TELEM_LEN = 460;

    const linearLeft = new Float32Array(wasmMemory.buffer, LEFT_PTR, QUANTUM_FRAMES);
    const linearRight = new Float32Array(wasmMemory.buffer, RIGHT_PTR, QUANTUM_FRAMES);
    const linearTelem = new Float32Array(wasmMemory.buffer, TELEM_PTR, BINARY_TELEM_LEN);

    let float32AllocCount = 0;
    const CountingFloat32Array = new Proxy(Float32Array, {
      construct(target, argArray, newTarget) {
        float32AllocCount += 1;
        return Reflect.construct(target, argArray, newTarget) as Float32Array;
      },
    });

    let renderPlanarBlockFallbackCalls = 0;
    let captureTelemetryJsonFallbackCalls = 0;
    let renderPlanarInPlaceCalls = 0;
    let captureTelemetryInPlaceCalls = 0;
    let simBeat = 0.0;

    class LinearMemoryWasmRuntime {
      set_playing(_playing: boolean): void {}
      set_bpm(_bpm: number): void {}
      current_beat(): number {
        return simBeat;
      }
      pending_bar_swap_beat(): number {
        return -1.0;
      }
      planar_left_ptr(): number {
        return LEFT_PTR;
      }
      planar_right_ptr(): number {
        return RIGHT_PTR;
      }
      telemetry_f32_ptr(): number {
        return TELEM_PTR;
      }
      telemetry_f32_len(): number {
        return BINARY_TELEM_LEN;
      }
      render_planar_in_place(frames: number): number {
        renderPlanarInPlaceCalls += 1;
        const count = Math.min(frames, QUANTUM_FRAMES);
        for (let i = 0; i < count; i++) {
          const phase = (renderPlanarInPlaceCalls * QUANTUM_FRAMES + i) * 0.0625;
          linearLeft[i] = Math.fround(Math.sin(phase) * 0.65);
          linearRight[i] = Math.fround(Math.cos(phase) * 0.55);
        }
        simBeat += (count / 48000) * (132.0 / 60.0);
        return count;
      }
      capture_telemetry_in_place(): number {
        captureTelemetryInPlaceCalls += 1;
        linearTelem[0] = Math.fround(simBeat);
        linearTelem[1] = 132.0;
        linearTelem[2] = 0.65;
        linearTelem[3] = 0.55;
        linearTelem[4] = 0.42;
        linearTelem[5] = -1.0;
        linearTelem[6] = 0.0;
        linearTelem[7] = 16.0;
        for (let i = 0; i < 128; i++) {
          linearTelem[12 + i] = Math.fround(0.5 * (linearLeft[i] + linearRight[i]));
          linearTelem[140 + i] = linearLeft[i];
          linearTelem[268 + i] = linearRight[i];
        }
        for (let b = 0; b < 64; b++) {
          linearTelem[396 + b] = Math.fround((b + 1) / 64);
        }
        return BINARY_TELEM_LEN;
      }
      render_planar_block(left: Float32Array, right: Float32Array): number {
        renderPlanarBlockFallbackCalls += 1;
        left.fill(0.1);
        right.fill(-0.1);
        return left.length;
      }
      capture_telemetry_json(): string {
        captureTelemetryJsonFallbackCalls += 1;
        return '{"fallback":true}';
      }
      set_node_parameter(): boolean {
        return true;
      }
      trigger_punch_in_fx(): void {}
    }

    const scope = baseVmGlobals({
      Float32Array: CountingFloat32Array,
      WebAssembly,
      WasmAudioRuntime: LinearMemoryWasmRuntime,
      tonband_wasm_bindgen: Object.assign(async () => ({ memory: wasmMemory }), {
        WasmAudioRuntime: LinearMemoryWasmRuntime,
        wasm_linear_memory: () => wasmMemory,
      }),
    });

    const ctx = vm.createContext(scope);
    vm.runInContext(readCompiledWorkerJs('telemetry_decoder.js'), ctx);
    vm.runInContext(readCompiledWorkerJs('tona_rust_worklet.js'), ctx);
    vm.runInContext(readCompiledWorkerJs('tonband.js'), ctx);

    const workletCtor = scope.TonaRustAudioWorkletProcessor as {
      new (): {
        port: {
          postMessage: (msg: Record<string, unknown>) => void;
          onmessage: ((ev: { data: unknown }) => void) | null;
        };
        process: (inputs: Float32Array[][], outputs: Float32Array[][]) => boolean;
      };
      formatTelemetryF32ToJson: (f32: Float32Array, isRunning: boolean) => string;
    };
    let lazyFormatCalls = 0;
    const origFormatFn = workletCtor.formatTelemetryF32ToJson.bind(workletCtor);
    workletCtor.formatTelemetryF32ToJson = (f32: Float32Array, isRunning: boolean): string => {
      lazyFormatCalls += 1;
      return origFormatFn(f32, isRunning);
    };
    const bridge = scope.TonbandBridge as {
      ingestWorkletMessage: (msg: Record<string, unknown>) => void;
      getLatestTelemetryJson: () => string | null;
    };

    const procInst = new workletCtor();
    const emittedTelemetry: Record<string, unknown>[] = [];
    procInst.port.postMessage = (msg) => {
      if (msg.type === 'telemetry') {
        emittedTelemetry.push(msg);
      }
      bridge.ingestWorkletMessage(msg);
    };

    procInst.port.onmessage?.({ data: { type: 'init_wasm', sampleRate: 48000 } });
    procInst.port.onmessage?.({ data: { type: 'set_playing', playing: true, bpm: 132.0 } });

    const outBlockL = new Float32Array(QUANTUM_FRAMES);
    const outBlockR = new Float32Array(QUANTUM_FRAMES);
    const outputsWrapper = [[outBlockL, outBlockR]];

    // Run 1st warmup block, then reset allocation counter and run 200 real-time quanta (33 telemetry ticks)
    procInst.process([], outputsWrapper);
    float32AllocCount = 0;
    emittedTelemetry.length = 0;

    for (let q = 0; q < 200; q++) {
      procInst.process([], outputsWrapper);
    }

    expect(emittedTelemetry).toHaveLength(12); // floor(200 / 16) = 12 (~23.4 Hz UI stride)
    expect(float32AllocCount).toBe(0);
    expect(renderPlanarBlockFallbackCalls).toBe(0);
    expect(captureTelemetryJsonFallbackCalls).toBe(0);
    expect(renderPlanarInPlaceCalls).toBe(201);
    expect(captureTelemetryInPlaceCalls).toBe(12);

    for (const msg of emittedTelemetry) {
      expect(msg.telemetryJson).toBeUndefined();
      expect((msg.telemetryF32 as Float32Array | undefined)?.length).toBe(BINARY_TELEM_LEN);
    }

    const maxAbsOutL = Math.max(...Array.from(outBlockL, (v) => Math.abs(v)));
    const maxAbsOutR = Math.max(...Array.from(outBlockR, (v) => Math.abs(v)));
    expect(maxAbsOutL).toBeGreaterThan(0.1);
    expect(maxAbsOutR).toBeGreaterThan(0.1);
    expect(Array.from(outBlockL)).toEqual(Array.from(linearLeft));
    expect(Array.from(outBlockR)).toEqual(Array.from(linearRight));

    expect(lazyFormatCalls).toBe(0);
    const transportBridge = scope.TonbandBridge as { setPlaying: (p: boolean, bpm: number) => void };
    transportBridge.setPlaying(true, 132.0);
    const lazyJson = bridge.getLatestTelemetryJson();
    expect(lazyFormatCalls).toBe(1);
    expect(bridge.getLatestTelemetryJson()).toBe(lazyJson);
    expect(lazyFormatCalls).toBe(1);
    expect(lazyJson).not.toBeNull();
    const parsed = JSON.parse(lazyJson ?? '{}') as {
      current_beat: number;
      bpm: number;
      is_running: boolean;
      scope_samples: number[];
      spectrum_bins: number[];
    };
    expect(parsed.is_running).toBe(true);
    expect(parsed.current_beat).toBeGreaterThan(0.0);
    expect(parsed.bpm).toBeCloseTo(132.0, 5);
    expect(parsed.scope_samples).toHaveLength(128);
    expect(parsed.spectrum_bins).toHaveLength(64);
    expect(parsed.spectrum_bins[63]).toBeCloseTo(1.0, 5);

    // A paused transport (e.g. after a timeline seek) must report `is_running: false`,
    // otherwise the Flutter UI flips its Play button to "Pause" while audio is silent.
    transportBridge.setPlaying(false, 132.0);
    const pausedJson = JSON.parse(bridge.getLatestTelemetryJson() ?? '{}') as { is_running: boolean };
    expect(pausedJson.is_running).toBe(false);
  });

  it('bootWebAppShell holds #tona-studio-loader past premature flutter-first-frame until Studio surface & tona-studio-ready signal', () => {
    const listeners = new Map<string, Array<() => void>>();
    let loaderHidden = false;
    let studioSurfaceMounted = false;
    let hasScriptEvents = false;
    const loaderEl = {
      classList: {
        add: (cls: string) => {
          if (cls === 'tona-loader-hide') loaderHidden = true;
        },
      },
      parentNode: null,
    };

    const windowObj: Record<string, unknown> = {
      addEventListener: (ev: string, fn: () => void) => {
        const arr = listeners.get(ev) ?? [];
        arr.push(fn);
        listeners.set(ev, arr);
      },
      dispatchEvent: (ev: { readonly type: string }) => {
        for (const fn of listeners.get(ev.type) ?? []) fn();
        return true;
      },
      TonbandBridge: {
        getLoopState: () => JSON.stringify({ hasScriptEvents }),
      },
    };
    const documentObj = {
      getElementById: (id: string) => (id === 'tona-studio-loader' ? loaderEl : null),
      querySelector: () =>
        studioSurfaceMounted
          ? { getBoundingClientRect: () => ({ width: 1440, height: 900 }) }
          : null,
    };

    const scope: Record<string, unknown> = {
      window: windowObj,
      document: documentObj,
      navigator: {},
      CustomEvent: class FakeCustomEvent {
        readonly type: string;
        constructor(type: string) {
          this.type = type;
        }
      },
      requestAnimationFrame: (cb: () => void) => cb(),
      setTimeout: () => 0,
      setInterval: () => 1,
      clearInterval: () => undefined,
      Float32Array,
      Uint8Array,
      console,
    };
    scope.globalThis = scope;
    vm.runInContext(readCompiledWorkerJs('tona_rust_worklet.js'), vm.createContext(scope));

    const workletCtor = scope.TonaRustAudioWorkletProcessor as {
      bootWebAppShell: () => void;
      trackActiveFilterNode: (state: Record<string, unknown>, nodeName: unknown) => string;
    };
    workletCtor.bootWebAppShell();

    // Premature flutter-first-frame on empty boot backdrop must NOT immediately hide the loader
    for (const fn of listeners.get('flutter-first-frame') ?? []) fn();
    expect(loaderHidden).toBe(false);

    // Post-frame '__tona_studio_ready__' signal from TonaStudioBootWrapper dispatches 'tona-studio-ready' and hides loader
    studioSurfaceMounted = true;
    hasScriptEvents = true;
    const stateObj: Record<string, unknown> = {};
    const mapped = workletCtor.trackActiveFilterNode(stateObj, '__tona_studio_ready__');
    expect(mapped).toBe('global');
    expect(windowObj.__tonaStudioReady).toBe(true);
    expect(loaderHidden).toBe(true);
  });

  it('coalesces silent stopped AudioWorklet telemetry 16x after 2 post-stop settle frames and resumes 62.5 Hz immediately on auditioning or play', () => {
    const wasmMemory = new WebAssembly.Memory({ initial: 2 });
    const LEFT_PTR = 1024;
    const RIGHT_PTR = 2048;
    const TELEM_PTR = 4096;
    const QUANTUM_FRAMES = 128;
    const STRIDE_BLOCKS = 16;
    const BINARY_TELEM_LEN = 460;

    const linearLeft = new Float32Array(wasmMemory.buffer, LEFT_PTR, QUANTUM_FRAMES);
    const linearRight = new Float32Array(wasmMemory.buffer, RIGHT_PTR, QUANTUM_FRAMES);
    const linearTelem = new Float32Array(wasmMemory.buffer, TELEM_PTR, BINARY_TELEM_LEN);

    let outputAmplitude = 0.0;
    let captureTelemetryCalls = 0;

    class CoalesceTestWasmRuntime {
      set_playing(_playing: boolean): void {}
      set_bpm(_bpm: number): void {}
      seek_to_beat_warm(_beat: number, _preRoll: number): void {}
      load_script(_src: string): string {
        return '{"event_count":4,"bpm":128}';
      }
      current_beat(): number {
        return 0.0;
      }
      pending_bar_swap_beat(): number {
        return -1.0;
      }
      planar_left_ptr(): number {
        return LEFT_PTR;
      }
      planar_right_ptr(): number {
        return RIGHT_PTR;
      }
      telemetry_f32_ptr(): number {
        return TELEM_PTR;
      }
      telemetry_f32_len(): number {
        return BINARY_TELEM_LEN;
      }
      render_planar_in_place(frames: number): number {
        const count = Math.min(frames, QUANTUM_FRAMES);
        linearLeft.fill(Math.fround(outputAmplitude));
        linearRight.fill(Math.fround(-outputAmplitude));
        return count;
      }
      capture_telemetry_in_place(): number {
        captureTelemetryCalls += 1;
        linearTelem[2] = Math.fround(Math.abs(outputAmplitude));
        linearTelem[3] = Math.fround(Math.abs(outputAmplitude));
        return BINARY_TELEM_LEN;
      }
      render_planar_block(left: Float32Array, right: Float32Array): number {
        left.fill(0.0);
        right.fill(0.0);
        return left.length;
      }
      capture_telemetry_json(): string {
        return '{}';
      }
      set_node_parameter(): boolean {
        return true;
      }
      trigger_punch_in_fx(): void {}
    }

    const scope = baseVmGlobals({
      WebAssembly,
      WasmAudioRuntime: CoalesceTestWasmRuntime,
      tonband_wasm_bindgen: Object.assign(async () => ({ memory: wasmMemory }), {
        WasmAudioRuntime: CoalesceTestWasmRuntime,
        wasm_linear_memory: () => wasmMemory,
      }),
    });

    vm.runInContext(readCompiledWorkerJs('tona_rust_worklet.js'), vm.createContext(scope));

    const workletCtor = scope.TonaRustAudioWorkletProcessor as {
      new (): { port: { postMessage: (msg: Record<string, unknown>) => void; onmessage: ((ev: { data: unknown }) => void) | null }; process: (inputs: Float32Array[][], outputs: Float32Array[][]) => boolean };
    };
    const proc = new workletCtor(), emitted: Record<string, unknown>[] = [];
    proc.port.postMessage = (msg) => { if (msg.type === 'telemetry') emitted.push(msg); };
    const outputs = [[new Float32Array(QUANTUM_FRAMES), new Float32Array(QUANTUM_FRAMES)]];
    const runStrideTicks = (ticks: number): void => { for (let q = 0; q < ticks * STRIDE_BLOCKS; q++) proc.process([], outputs); };

    proc.port.onmessage?.({ data: { type: 'init_wasm', sampleRate: 48000 } });
    outputAmplitude = 0.0;
    proc.port.onmessage?.({ data: { type: 'set_playing', playing: true, bpm: 128.0 } });
    emitted.length = 0; captureTelemetryCalls = 0; runStrideTicks(10);
    expect(emitted).toHaveLength(10); expect(captureTelemetryCalls).toBe(10);

    proc.port.onmessage?.({ data: { type: 'set_playing', playing: false, bpm: 128.0 } });
    emitted.length = 0; captureTelemetryCalls = 0; runStrideTicks(3);
    expect(emitted).toHaveLength(3); expect(captureTelemetryCalls).toBe(3);

    // Once post-stop decay settles, zero idle telemetry messages are posted until activity resumes.
    emitted.length = 0; captureTelemetryCalls = 0; runStrideTicks(32);
    expect(emitted).toHaveLength(0); expect(captureTelemetryCalls).toBe(0);

    runStrideTicks(5); emitted.length = 0; outputAmplitude = 0.08; runStrideTicks(6);
    expect(emitted).toHaveLength(6);

    emitted.length = 0; outputAmplitude = 0.0; runStrideTicks(18);
    expect(emitted).toHaveLength(3);

    emitted.length = 0; proc.port.onmessage?.({ data: { type: 'seek_to_beat_warm', targetBeat: 8.0 } }); runStrideTicks(3);
    expect(emitted).toHaveLength(3);

    emitted.length = 0; proc.port.onmessage?.({ data: { type: 'set_playing', playing: true, bpm: 128.0 } }); runStrideTicks(8);
    expect(emitted).toHaveLength(8);
  });

  it('forwards noteOff through TonbandBridge and note_off through TonaRustAudioWorkletProcessor to wasmRuntime.note_off', () => {
    const releasedNotes: string[] = [], postedToWorklet: Record<string, unknown>[] = [];
    let registeredWorklet: { port: { onmessage: ((ev: { data: unknown }) => void) | null; postMessage: (msg: Record<string, unknown>) => void } } | null = null;
    class NoteOffTestWasmRuntime {
      set_playing(): void {} set_bpm(): void {} set_node_parameter(): boolean { return true; } trigger_punch_in_fx(): void {}
      render_planar_block(l: Float32Array, r: Float32Array): number { l.fill(0.0); r.fill(0.0); return l.length; }
      capture_telemetry_json(): string { return '{}'; }
      note_off(noteName: string): boolean { releasedNotes.push(noteName); return true; }
    }
    const scope = baseVmGlobals({ WasmAudioRuntime: NoteOffTestWasmRuntime });
    const ctx = vm.createContext(scope);
    vm.runInContext(readCompiledWorkerJs('tona_rust_worklet.js'), ctx);
    const workletCtor = scope.TonaRustAudioWorkletProcessor as {
      new (): { port: { onmessage: ((ev: { data: unknown }) => void) | null; postMessage: (msg: Record<string, unknown>) => void } };
      connectAudioNode: (a: unknown, b: Promise<ArrayBuffer | null>, c: (ev: MessageEvent) => void, onReady: (node: { port: { postMessage: (msg: Record<string, unknown>) => void } }, bytes: ArrayBuffer | null) => void) => void;
    };
    const proc = new workletCtor(); registeredWorklet = proc;
    proc.port.onmessage?.({ data: { type: 'init_wasm', sampleRate: 48000 } });
    workletCtor.connectAudioNode = (_a, _b, _c, onReady) => {
      onReady({ port: { postMessage: (msg: Record<string, unknown>) => { postedToWorklet.push(msg); registeredWorklet?.port.onmessage?.({ data: msg }); } } }, null);
    };
    scope.AudioContext = class FakeAudioContext { sampleRate = 48000; state = 'running'; currentTime = 0; resume = async () => undefined; };
    vm.runInContext(readCompiledWorkerJs('tonband.js'), ctx);
    const bridge = scope.TonbandBridge as { playNote: (n: string, d: number, w: string, v: number) => void; noteOff: (n: string) => void };
    bridge.playNote('C4', 2.0, 'sawtooth', 0.85); bridge.noteOff('C4');
    proc.port.onmessage?.({ data: { type: 'note_off', pitch: 64 } });
    proc.port.onmessage?.({ data: { type: 'note_off', noteName: '   ' } });
    expect(postedToWorklet).toContainEqual({ type: 'note_off', noteName: 'C4' });
    expect(releasedNotes).toEqual(['C4', '64']);
  });

  it('M39.4: preloadScriptSamples matches Audio(), Sampler(), and song {} rows while deduplicating and ignoring markers', async () => {
    const fetchedUrls: string[] = [], loadedSamples: string[] = [];
    const scope = baseVmGlobals({
      fetch: async (url: string) => { fetchedUrls.push(url); return { ok: true, arrayBuffer: async () => new ArrayBuffer(16) }; },
    });
    vm.runInContext(readCompiledWorkerJs('tona_rust_worklet.js'), vm.createContext(scope));
    const ctor = scope.TonaRustAudioWorkletProcessor as {
      extractScriptSamplePaths: (src: string) => string[];
      preloadScriptSamples: (src: string, getCtx: () => unknown, peaks: (b: unknown, n: number) => string, cache: Map<string, string>, post: (m: Record<string, unknown>) => void) => void;
    };
    const script = [
      'bpm: 124',
      'brk = Sample("breaks/think.wav")',
      'chop = Sampler("drums/amen.wav")',
      'vox = Audio("audio/rec/vox_intro.wav")',
      'gtr = Audio(file: "audio/rec/gtr_clean.wav")',
      '#verse 4bars {',
      '  vinyl "vinyl_loop.wav"',
      '}',
      'song {',
      '  marker 5 "Chorus Start"',
      '  vox 5 "audio/rec/vox_take1.wav" dur: 4bars name: "Hook B"',
      '  vox 9 "audio/rec/vox_take1.wav" dur: 4bars',
      '  gtr 13 "gtr_solo.flac" dur: 2bars',
      '}',
    ].join('\n');
    const paths = ctor.extractScriptSamplePaths(script);
    expect(paths).toEqual([
      'breaks/think.wav', 'drums/amen.wav', 'audio/rec/vox_intro.wav',
      'audio/rec/gtr_clean.wav', 'audio/rec/vox_take1.wav', 'gtr_solo.flac', 'vinyl_loop.wav',
    ]);
    const fakeCtx = {
      decodeAudioData: async () => ({ numberOfChannels: 1, length: 4, sampleRate: 48000, getChannelData: () => new Float32Array([0.1, -0.2, 0.3, -0.1]) }),
    };
    ctor.preloadScriptSamples(script, () => fakeCtx, () => '0.3', new Map(), (m) => {
      if (m.type === 'load_sample_pcm') loadedSamples.push(String(m.sampleName));
    });
    await new Promise((r) => setTimeout(r, 20));
    expect(fetchedUrls).toEqual([
      'samples/think.wav', 'samples/amen.wav', 'samples/gtr_solo.flac', 'samples/vinyl_loop.wav',
    ]);
    expect(loadedSamples).toHaveLength(4);
  });

  it('M39.4: getUserMedia disables AGC/NR/EC, honors explicit deviceId, and prevents start/stop double-dispatch', async () => {
    const gumCalls: unknown[] = [], posted: Record<string, unknown>[] = [];
    const scope = baseVmGlobals({
      navigator: {
        mediaDevices: {
          getUserMedia: async (constraints: unknown) => {
            gumCalls.push(constraints);
            return { getTracks: () => [{ stop: () => undefined }] };
          },
        },
      },
      AudioContext: class FakeCtx {
        sampleRate = 48000; state = 'running'; currentTime = 0; baseLatency = 0.01; outputLatency = 0.015;
        resume = async () => undefined;
        createMediaStreamSource = () => ({ connect: () => undefined, disconnect: () => undefined });
      },
    });
    const ctx = vm.createContext(scope);
    vm.runInContext(readCompiledWorkerJs('tona_rust_worklet.js'), ctx);
    const ctor = scope.TonaRustAudioWorkletProcessor as {
      connectAudioNode: (a: unknown, b: unknown, c: unknown, onReady: (node: { port: { postMessage: (m: Record<string, unknown>) => void } }, bytes: null) => void) => void;
    };
    ctor.connectAudioNode = (_a, _b, _c, onReady) => onReady({ port: { postMessage: (m) => posted.push(m) } }, null);
    vm.runInContext(readCompiledWorkerJs('tonband.js'), ctx);
    const bridge = scope.TonbandBridge as {
      armAudioInput: (trackId: string, armed: boolean, deviceId?: string) => void;
      startInputRecording: (trackId: string, startBeat: number) => void;
      stopInputRecording: (trackId: string, endBeat: number) => void;
      setLatencyCompOffsetMs: (ms: number) => void;
      getRoundTripLatencyMs: () => number;
    };
    bridge.setLatencyCompOffsetMs(5);
    bridge.armAudioInput('vox', true, 'usb_interface_2');
    await new Promise((r) => setTimeout(r, 10));
    expect(bridge.getRoundTripLatencyMs()).toBeCloseTo(30, 5);
    expect(gumCalls).toHaveLength(1);
    expect(gumCalls[0]).toEqual({
      audio: { autoGainControl: false, noiseSuppression: false, echoCancellation: false, channelCount: { ideal: 2 }, deviceId: { exact: 'usb_interface_2' } },
    });
    bridge.startInputRecording('vox', 4.0);
    bridge.startInputRecording('vox', 4.0); // duplicate must be ignored
    const starts = posted.filter((m) => m.type === 'start_take_recording');
    expect(starts).toHaveLength(1);
    expect(starts[0]?.latencyCompFrames).toBe(1440); // 30ms @ 48kHz
    bridge.stopInputRecording('vox', 8.0);
    bridge.stopInputRecording('vox', 8.0); // duplicate must be ignored
    expect(posted.filter((m) => m.type === 'stop_take_recording')).toHaveLength(1);
  });

  it('M39.4: records 65s chunked audio with zero Float32Array allocs in process(), live monitor pass-through, latency trim, count-in & auto-punch', () => {
    let float32AllocCount = 0;
    const CountingFloat32Array = new Proxy(Float32Array, {
      construct(target, argArray, newTarget) {
        float32AllocCount += 1;
        return Reflect.construct(target, argArray, newTarget) as Float32Array;
      },
    });
    const scope = baseVmGlobals({ Float32Array: CountingFloat32Array });
    vm.runInContext(readCompiledWorkerJs('tona_rust_worklet.js'), vm.createContext(scope));
    const ctor = scope.TonaRustAudioWorkletProcessor as {
      new (): { port: { postMessage: (m: Record<string, unknown>) => void; onmessage: ((e: { data: unknown }) => void) | null }; process: (i: Float32Array[][], o: Float32Array[][]) => boolean };
    };
    // 1. > 60s (65s @ 48kHz = 3,120,000 frames) chunked capture with 0 Float32Array allocs in process()
    const proc = new ctor();
    let chunkCount = 0, totalChunkFrames = 0;
    const stoppedMsgs: Record<string, unknown>[] = [];
    proc.port.postMessage = (m) => {
      if (m.type === 'take_recording_chunk') { chunkCount += 1; totalChunkFrames += Number(m.frames || 0); }
      if (m.type === 'take_recording_stopped') stoppedMsgs.push(m);
    };
    proc.port.onmessage?.({ data: { type: 'start_take_recording', trackId: 'vox', startBeat: 0.0, chunkFrames: 32768 } });
    const inL = new Float32Array(128).fill(0.25), inR = new Float32Array(128).fill(-0.25);
    const outL = new Float32Array(128), outR = new Float32Array(128);
    const totalQuanta65s = (65 * 48000) / 128; // 24,375 quanta = 65 seconds @ 48kHz
    float32AllocCount = 0;
    for (let q = 0; q < totalQuanta65s; q++) proc.process([[inL, inR]], [[outL, outR]]);
    expect(float32AllocCount).toBe(0);
    expect(outL[0]).toBe(0.0); // monitor off by default
    proc.port.onmessage?.({ data: { type: 'stop_take_recording', trackId: 'vox', endBeat: 130.0 } });
    expect(stoppedMsgs).toHaveLength(1);
    expect(stoppedMsgs[0]?.overflowFrames).toBe(0);
    expect(stoppedMsgs[0]?.chunked).toBe(true);
    expect(chunkCount).toBeGreaterThan(90);
    expect(totalChunkFrames).toBe(65 * 48000);

    // 2. Live input monitoring pass-through + round-trip latency trim (144 frames)
    const monProc = new ctor();
    const monEvents: Record<string, unknown>[] = [];
    monProc.port.postMessage = (m) => monEvents.push(m);
    monProc.port.onmessage?.({ data: { type: 'arm_input', trackId: 'gtr', armed: true } });
    monProc.port.onmessage?.({ data: { type: 'set_input_monitoring', enabled: true, gain: 0.5 } });
    monProc.port.onmessage?.({ data: { type: 'start_take_recording', trackId: 'gtr', startBeat: 0.0, latencyCompFrames: 128 } });
    const silentIn = new Float32Array(128), impulseIn = new Float32Array(128).fill(0.8);
    float32AllocCount = 0;
    monProc.process([[silentIn, silentIn]], [[outL, outR]]);
    monProc.process([[impulseIn, impulseIn]], [[outL, outR]]);
    expect(float32AllocCount).toBe(0);
    expect(outL[0]).toBeCloseTo(0.4, 5); // live monitoring 0.8 * 0.5
    monProc.port.onmessage?.({ data: { type: 'stop_take_recording', trackId: 'gtr', endBeat: 1.0 } });
    const trimmedStop = monEvents.find((e) => e.type === 'take_recording_stopped');
    expect((trimmedStop?.pcmLeft as Float32Array).length).toBe(128);
    expect((trimmedStop?.pcmLeft as Float32Array)[0]).toBeCloseTo(0.8, 5);

    // 3. Count-in (1 bar @ 120 BPM = 2s = 750 quanta) + Loop-brace auto-punch across 2 cycles
    const punchProc = new ctor();
    const punchEvents: Record<string, unknown>[] = [];
    punchProc.port.postMessage = (m) => punchEvents.push(m);
    punchProc.port.onmessage?.({ data: { type: 'set_bpm', bpm: 120.0 } });
    punchProc.port.onmessage?.({ data: { type: 'set_loop', startBeat: 4.0, lengthBeats: 4.0 } });
    punchProc.port.onmessage?.({ data: { type: 'seek_to_beat', targetBeat: 4.0 } });
    punchProc.port.onmessage?.({ data: { type: 'set_playing', playing: true, bpm: 120.0 } });
    punchProc.port.onmessage?.({ data: { type: 'start_take_recording', trackId: 'vox', startBeat: 4.0, countInBars: 1, beatsPerBar: 4, autoPunch: true } });
    expect(punchEvents.some((e) => e.type === 'take_count_in_started')).toBe(true);
    float32AllocCount = 0;
    // 750 quanta count-in (1 bar) + 2 full loop cycles (2 * 750 quanta) = 2250 quanta
    for (let q = 0; q < 2260; q++) punchProc.process([[inL, inR]], [[outL, outR]]);
    expect(float32AllocCount).toBe(0);
    expect(punchEvents.some((e) => e.type === 'take_recording_started' && e.countInCompleted === true)).toBe(true);
    const autoClosed = punchEvents.filter((e) => e.type === 'take_recording_stopped');
    expect(autoClosed.length).toBeGreaterThanOrEqual(2);
    expect(autoClosed[0]?.takeName).toBe('audio/rec/vox_take1.wav');
    expect(autoClosed[1]?.takeName).toBe('audio/rec/vox_take2.wav');
  });

  it('M39.4: persists per-asset binary OPFS/IDB CAS blobs (zero hex JSON) and syncs #s=<hash> samples via /api/samples/upload & /api/vibe/blobs/<sha256>', async () => {
    const opfsWritten = new Map<string, Uint8Array>();
    const idbBlobs = new Map<string, { sha256: string; bytes: Uint8Array; byte_len: number }>();
    const fetchCalls: { method: string; url: string; bodyLen: number }[] = [];
    const hydratedCmds: Record<string, unknown>[] = [];
    const posted: Record<string, unknown>[] = [];
    const remoteServerBlobs = new Map<string, Uint8Array>();

    const makeFakeIdb = () => {
      const storeNames = new Set<string>();
      const db = {
        objectStoreNames: { contains: (n: string) => storeNames.has(n) },
        createObjectStore: (n: string) => { storeNames.add(n); return {}; },
        transaction: (name: string) => {
          const tx: { objectStore: () => Record<string, unknown>; oncomplete: (() => void) | null; onerror: ((e: unknown) => void) | null } = {
            oncomplete: null, onerror: null,
            objectStore: () => ({
              put: (rec: Record<string, unknown>) => {
                if (name === 'blobs' && typeof rec.sha256 === 'string' && rec.bytes instanceof Uint8Array) {
                  idbBlobs.set(rec.sha256, { sha256: rec.sha256, bytes: rec.bytes, byte_len: Number(rec.byte_len || 0) });
                }
                setTimeout(() => tx.oncomplete?.(), 0);
              },
              get: (k: string) => {
                const req: { result?: unknown; onsuccess: (() => void) | null; onerror: ((e: unknown) => void) | null } = { onsuccess: null, onerror: null };
                setTimeout(() => { req.result = name === 'blobs' ? idbBlobs.get(k) : undefined; req.onsuccess?.(); }, 0);
                return req;
              },
            }),
          };
          return tx;
        },
      };
      return {
        open: () => {
          const req: { result: typeof db; onupgradeneeded: (() => void) | null; onsuccess: (() => void) | null; onerror: ((e: unknown) => void) | null } = {
            result: db, onupgradeneeded: null, onsuccess: null, onerror: null,
          };
          setTimeout(() => { req.onupgradeneeded?.(); req.onsuccess?.(); }, 0);
          return req;
        },
      };
    };

    const wasmStub = Object.assign(async () => undefined, {
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_attach_opfs_sync_handle: () => true,
      tona_studio_wasm_handle_envelope: (b: Uint8Array) => b,
      tona_studio_wasm_execute_bridge_command_json: (reqJson: string) => {
        hydratedCmds.push(JSON.parse(reqJson) as Record<string, unknown>);
        return '{"status":"ok"}';
      },
      tona_studio_wasm_dispatch_worker_message_json: () => '{"shouldPersist":false}',
      tona_studio_wasm_dispatch_js_event: () => '{"shouldPersist":false}',
      tona_studio_wasm_tick_telemetry: () => new Uint8Array(0),
      tona_studio_wasm_tick_telemetry_json: () => '{}',
      tona_studio_wasm_save_snapshot: () => new Uint8Array(0),
      tona_studio_wasm_load_snapshot: () => true,
      tona_studio_wasm_get_state_json: () => '{}',
      tona_studio_wasm_load_state_json: () => true,
    });
    const scope = baseVmGlobals({
      wasm_bindgen: wasmStub,
      location: { hash: '#s=collab_room_99' },
      postMessage: (m: Record<string, unknown>) => posted.push(m),
      onmessage: null,
      indexedDB: makeFakeIdb(),
      crypto: globalThis.crypto,
      TextDecoder,
      setTimeout, clearTimeout, setInterval, clearInterval,
      fetch: async (url: string, init?: { method?: string; body?: Uint8Array }) => {
        const method = init?.method ?? 'GET';
        const bodyLen = init?.body instanceof Uint8Array ? init.body.byteLength : 0;
        fetchCalls.push({ method, url, bodyLen });
        if (method === 'PUT' && url.includes('/api/tona/blobs/')) {
          const sha = url.split('/api/tona/blobs/')[1]?.split('?')[0] ?? '';
          if (init?.body instanceof Uint8Array) remoteServerBlobs.set(sha, new Uint8Array(init.body));
          return { ok: true, status: 200, arrayBuffer: async () => new ArrayBuffer(0) };
        }
        if (method === 'GET' && url.includes('/api/tona/blobs/')) {
          const sha = url.split('/api/tona/blobs/')[1]?.split('?')[0] ?? '';
          const hit = remoteServerBlobs.get(sha);
          return hit ? { ok: true, status: 200, arrayBuffer: async () => hit.slice().buffer } : { ok: false, status: 404, arrayBuffer: async () => new ArrayBuffer(0) };
        }
        return { ok: true, status: 200, arrayBuffer: async () => new ArrayBuffer(0) };
      },
      navigator: {
        storage: {
          getDirectory: async () => ({
            getDirectoryHandle: async (dirName: string) => ({
              getFileHandle: async (fileName: string) => ({
                createSyncAccessHandle: async () => ({
                  truncate: () => undefined,
                  write: (buf: Uint8Array) => { opfsWritten.set(`${dirName}/${fileName}`, new Uint8Array(buf)); return buf.byteLength; },
                  read: (dest: Uint8Array) => {
                    const hit = opfsWritten.get(`${dirName}/${fileName}`);
                    if (!hit) return 0;
                    dest.set(hit); return hit.byteLength;
                  },
                  flush: () => undefined,
                  getSize: () => opfsWritten.get(`${dirName}/${fileName}`)?.byteLength ?? 0,
                  close: () => undefined,
                }),
              }),
            }),
          }),
        },
      },
    });
    vm.runInContext(readCompiledWorkerJs('tona_studio_worker.js'), vm.createContext(scope));
    const onmsg = scope.onmessage as (ev: { data: unknown }) => Promise<void>;
    await onmsg({ data: { type: 'init', projectId: '#s=collab_room_99' } });

    // Upload a binary WAV sample -> stored as binary Uint8Array in OPFS tona_cas/<sha>.bin + IDB blobs + uploaded to server
    const sampleBytes = new Uint8Array([82, 73, 70, 70, 36, 0, 0, 0, 87, 65, 86, 69, 1, 2, 3, 4]);
    await onmsg({ data: { type: 'upload_collab_sample_cas', logicalPath: 'audio/rec/vox_take1.wav', wavBytes: sampleBytes, apiBaseUrl: 'https://studio.example.com' } });
    const published = posted.find((m) => m.type === 'collab_sample_cas_published');
    const sha = String(published?.sha256 ?? '');
    expect(sha).toHaveLength(64);
    expect(opfsWritten.get(`tona_cas/${sha}.bin`)).toEqual(sampleBytes);
    expect(idbBlobs.get(sha)?.bytes).toEqual(sampleBytes);
    const putBlobCalls = fetchCalls.filter((c) => c.method === 'PUT' && c.url.includes(`/api/tona/blobs/${sha}`));
    expect(putBlobCalls).toHaveLength(1);
    expect(putBlobCalls[0]?.url).toContain('name=audio%2Frec%2Fvox_take1.wav');
    expect(fetchCalls.some((c) => c.method === 'POST' && c.url.includes('/api/samples/upload'))).toBe(false);

    // Simulate collaborator receiving hash for a blob NOT in local OPFS/IDB -> fetches GET /api/tona/blobs/<sha>, verifies, stores & hydrates WASM
    const remoteBytes = new Uint8Array([82, 73, 70, 70, 40, 0, 0, 0, 87, 65, 86, 69, 9, 8, 7, 6]);
    const digestBuf = await globalThis.crypto.subtle.digest('SHA-256', remoteBytes);
    const remoteSha = Array.from(new Uint8Array(digestBuf), (b) => b.toString(16).padStart(2, '0')).join('');
    remoteServerBlobs.set(remoteSha, remoteBytes);
    await onmsg({ data: { type: 'sync_collab_sample_cas', logicalPath: 'audio/rec/peer_take2.wav', sha256: remoteSha, apiBaseUrl: 'https://studio.example.com' } });
    expect(fetchCalls.some((c) => c.method === 'GET' && c.url.includes(`/api/tona/blobs/${remoteSha}`))).toBe(true);
    expect(opfsWritten.get(`tona_cas/${remoteSha}.bin`)).toEqual(remoteBytes);
    expect(idbBlobs.get(remoteSha)?.bytes).toEqual(remoteBytes);
    expect(hydratedCmds.some((c) => c.cmd === 'load_custom_sample_wav' && c.sample_name === 'audio/rec/peer_take2.wav')).toBe(true);
    expect(posted.some((m) => m.type === 'collab_sample_cas_hydrated' && m.sha256 === remoteSha)).toBe(true);
  });
});
