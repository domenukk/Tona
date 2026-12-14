import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { compileWorkerSources } from './test_support/compile_worker_sources';

const REPO_ROOT = path.resolve(__dirname, '..', '..');
const COMPILED_DIR = path.join(REPO_ROOT, 'target', 'vitest_m41_14_worker_compile');
const MINIMAL_VALID_WASM = new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);

interface WebGpuComputeStatus {
  readonly supported: boolean;
  readonly available: boolean;
  readonly backend: 'webgpu' | 'webgl2_fallback' | 'unavailable';
  readonly adapterName: string;
  readonly architecture: string;
  readonly maxStorageBufferBindingSize: number;
  readonly maxComputeInvocationsPerWorkgroup: number;
  readonly reason: string | null;
}

interface AudioHealthStats {
  readonly blocksProcessed: number;
  readonly nonSilentBlocks: number;
  readonly audioBackendMode: string;
}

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
  new (): {
    port: {
      onmessage: ((ev: { data: unknown }) => void) | null;
      postMessage(msg: Record<string, unknown>, transfer?: readonly Transferable[]): void;
    };
  };
  _audioBackendMode?: string;
  mountFallbackNode(
    ctx: unknown,
    wasmBytes: WebAssembly.Module | ArrayBuffer | null,
    onMsg: ((ev: MessageEvent) => void) | null,
  ): FallbackNodeLike;
  connectAudioNode(
    ctx: unknown,
    wasmPromise: Promise<WebAssembly.Module | ArrayBuffer | null>,
    onMsg: (ev: MessageEvent) => void,
    onReady: (node: FallbackNodeLike, wasmSource: WebAssembly.Module | ArrayBuffer | null, isFallback?: boolean) => void,
  ): void;
  probeWebGpuCompute(): Promise<WebGpuComputeStatus>;
  getWebGpuStatus(): WebGpuComputeStatus;
}

interface TonbandBridgeApi {
  setPlaying(playing: boolean, bpm: number): void;
  getAudioHealthStats(): AudioHealthStats;
  probeWebGpuCompute(): Promise<WebGpuComputeStatus>;
  getWebGpuStatus(): WebGpuComputeStatus;
}

interface ScheduledSourceRecord {
  buffer: {
    readonly numberOfChannels: number;
    readonly length: number;
    readonly sampleRate: number;
    getChannelData(ch: number): Float32Array;
  } | null;
  connectedTo: unknown;
  startedAt: number | null;
  stopped: boolean;
  disconnected: boolean;
  onended: (() => void) | null;
  snapshotCh0: Float32Array | null;
  snapshotCh1: Float32Array | null;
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
  readonly bridge: TonbandBridgeApi;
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
    bridge: scope.TonbandBridge as TonbandBridgeApi,
    scope,
  };
}

describe('M41.14 zero-ScriptProcessorNode scheduled fallback, streaming WASM prewarm & WebGPU compute diagnostics', () => {
  it('replaces ScriptProcessorNode with a lazy hardware-clock AudioBufferSourceNode scheduler with 64-sample cosine fade-in and clean disconnect', async () => {
    // 1. Static zero-ScriptProcessorNode invariant across TS sources and compiled web outputs.
    for (const relPath of [
      'src/worker/tona_rust_worklet.ts',
      'src/worker/tonband.ts',
      'tona/web/tona_rust_worklet.js',
      'tona/web/tonband.js',
    ]) {
      const text = fs.readFileSync(path.join(REPO_ROOT, relPath), 'utf8');
      expect(text).not.toContain('createScriptProcessor');
      expect(text).not.toContain('ensureScriptNode');
      expect(text).not.toContain('ScriptProcessorNode');
    }

    // 2. Behavioral verification of lazy start (M19.13), hardware-clock stitching, fade-in, underrun re-anchor, suspend, and disconnect.
    let scriptProcessorCalls = 0;
    let createBufferCalls = 0;
    let intervalCalls = 0;
    let clearIntervalCalls = 0;
    let capturedIntervalMs = -1;
    const timerBox: { tick: (() => void) | null } = { tick: null };
    const scheduledSources: ScheduledSourceRecord[] = [];
    const defaultDest = { kind: 'audio_destination' };
    const customDest = { kind: 'custom_bus' };
    const ctxState = { state: 'running', currentTime: 0.0 };

    class ConstantSignalRuntime {
      private playing = false;
      set_playing(p: boolean): void {
        this.playing = p;
      }
      set_bpm(): void {}
      set_node_parameter(): boolean {
        return true;
      }
      trigger_punch_in_fx(): void {}
      render_planar_block(left: Float32Array, right: Float32Array): number {
        const val = this.playing ? 0.8 : 0.0;
        left.fill(val);
        right.fill(val);
        return left.length;
      }
      capture_telemetry_json(): string {
        return '{}';
      }
    }

    class FakePlainHttpAudioContext {
      sampleRate = 48000;
      destination = defaultDest;
      get state(): string {
        return ctxState.state;
      }
      get currentTime(): number {
        return ctxState.currentTime;
      }
      resume(): Promise<void> {
        return Promise.resolve();
      }
      createScriptProcessor(): never {
        scriptProcessorCalls += 1;
        throw new Error('createScriptProcessor must never be called');
      }
      createBuffer(channels: number, length: number, sampleRate: number) {
        createBufferCalls += 1;
        const chData = Array.from({ length: channels }, () => new Float32Array(length));
        return {
          numberOfChannels: channels,
          length,
          sampleRate,
          getChannelData: (c: number) => chData[c] ?? chData[0],
        };
      }
      createBufferSource() {
        const rec: ScheduledSourceRecord = {
          buffer: null,
          connectedTo: null,
          startedAt: null,
          stopped: false,
          disconnected: false,
          onended: null,
          snapshotCh0: null,
          snapshotCh1: null,
        };
        const node = {
          get buffer() {
            return rec.buffer;
          },
          set buffer(b: ScheduledSourceRecord['buffer']) {
            rec.buffer = b;
          },
          get onended() {
            return rec.onended;
          },
          set onended(fn: (() => void) | null) {
            rec.onended = fn;
          },
          connect(dest: unknown) {
            rec.connectedTo = dest;
            return dest;
          },
          disconnect() {
            rec.disconnected = true;
          },
          start(when: number) {
            rec.startedAt = when;
            if (rec.buffer) {
              rec.snapshotCh0 = rec.buffer.getChannelData(0).slice();
              rec.snapshotCh1 = rec.buffer.getChannelData(1).slice();
            }
            scheduledSources.push(rec);
          },
          stop() {
            rec.stopped = true;
          },
        };
        return node;
      }
    }

    const { WorkletCtor } = bootAudioVm({
      WasmAudioRuntime: ConstantSignalRuntime,
      setInterval: (fn: () => void, ms: number) => {
        intervalCalls += 1;
        capturedIntervalMs = ms;
        timerBox.tick = fn;
        return intervalCalls;
      },
      clearInterval: () => {
        clearIntervalCalls += 1;
        timerBox.tick = null;
      },
    });

    const fakeCtx = new FakePlainHttpAudioContext();
    const fallbackNode = WorkletCtor.mountFallbackNode(fakeCtx, null, null);
    expect(WorkletCtor._audioBackendMode).toBe('scheduled_buffer_fallback');
    expect(typeof fallbackNode.ensureScheduledPump).toBe('function');

    // Non-trigger messages MUST keep pump idle (0 buffers, 0 sources, 0 timers).
    fallbackNode.port.postMessage({ type: 'init_wasm', sampleRate: 48000 });
    fallbackNode.port.postMessage({ type: 'load_script', source: 'bpm: 120\n' });
    fallbackNode.port.postMessage({ type: 'set_bpm', bpm: 120 });
    fallbackNode.port.postMessage({ type: 'set_loop', startBeat: 0, lengthBeats: 16, enabled: true });
    fallbackNode.port.postMessage({ type: 'set_playing', playing: false, bpm: 120 });
    fallbackNode.port.postMessage({ type: 'set_punch_in_pad', fxSlug: 'stutter', active: false, intensity: 0.5 });
    expect(scriptProcessorCalls).toBe(0);
    expect(createBufferCalls).toBe(0);
    expect(scheduledSources).toHaveLength(0);
    expect(intervalCalls).toBe(0);

    // Audio trigger starts lazy pool allocation (32 stereo 1024-frame buffers) + 25ms lookahead pump.
    fallbackNode.port.postMessage({ type: 'set_playing', playing: true, bpm: 120 });
    expect(scriptProcessorCalls).toBe(0);
    expect(createBufferCalls).toBe(32);
    expect(intervalCalls).toBe(1);
    expect(capturedIntervalMs).toBe(25);

    const sliceDur = 1024 / 48000;
    expect(scheduledSources.length).toBeGreaterThanOrEqual(10);
    expect(scheduledSources[0]?.startedAt).toBeCloseTo(0.032, 6);
    expect(scheduledSources[0]?.connectedTo).toBe(defaultDest);
    for (let i = 1; i < scheduledSources.length; i++) {
      const prev = scheduledSources[i - 1]?.startedAt ?? 0;
      const cur = scheduledSources[i]?.startedAt ?? 0;
      expect(cur - prev).toBeCloseTo(sliceDur, 6);
    }

    // Verify 64-sample cosine fade-in on slice 0 and continuous 0.8 amplitude on slice 1.
    const s0L = scheduledSources[0]?.snapshotCh0 ?? new Float32Array(0);
    const s0R = scheduledSources[0]?.snapshotCh1 ?? new Float32Array(0);
    expect(s0L).toHaveLength(1024);
    expect(s0L[0]).toBeCloseTo(0.8 * (0.5 - 0.5 * Math.cos(Math.PI / 64)), 5);
    expect(s0R[0]).toBeCloseTo(s0L[0], 6);
    expect(s0L[31]).toBeCloseTo(0.8 * (0.5 - 0.5 * Math.cos((Math.PI * 32) / 64)), 5);
    expect(s0L[63]).toBeCloseTo(0.8, 5);
    expect(s0L[64]).toBeCloseTo(0.8, 5);

    const s1L = scheduledSources[1]?.snapshotCh0 ?? new Float32Array(0);
    expect(s1L[0]).toBeCloseTo(0.8, 5);

    // Advance hardware clock by 25ms: schedules seamlessly from exact previous end without re-anchoring or fade-in.
    const countBeforeSteadyTick = scheduledSources.length;
    const expectedNextStart = (scheduledSources[countBeforeSteadyTick - 1]?.startedAt ?? 0) + sliceDur;
    ctxState.currentTime = 0.025;
    timerBox.tick?.();
    expect(scheduledSources.length).toBeGreaterThan(countBeforeSteadyTick);
    const steadySlice = scheduledSources[countBeforeSteadyTick];
    expect(steadySlice?.startedAt).toBeCloseTo(expectedNextStart, 6);
    expect(steadySlice?.snapshotCh0?.[0]).toBeCloseTo(0.8, 5);

    // Main-thread stall underrun: clock jumps to 1.0s -> re-anchors at 1.032s with fresh 64-sample cosine fade-in.
    const countBeforeUnderrun = scheduledSources.length;
    ctxState.currentTime = 1.0;
    timerBox.tick?.();
    const reanchoredSlice = scheduledSources[countBeforeUnderrun];
    expect(reanchoredSlice?.startedAt).toBeCloseTo(1.032, 6);
    expect(reanchoredSlice?.snapshotCh0?.[0]).toBeLessThan(0.001);
    expect(reanchoredSlice?.snapshotCh0?.[63]).toBeCloseTo(0.8, 5);

    // Suspended AudioContext skips pumping until running again.
    const countBeforeSuspend = scheduledSources.length;
    ctxState.state = 'suspended';
    ctxState.currentTime = 2.0;
    timerBox.tick?.();
    expect(scheduledSources.length).toBe(countBeforeSuspend);

    ctxState.state = 'running';
    timerBox.tick?.();
    expect(scheduledSources[countBeforeSuspend]?.startedAt).toBeCloseTo(2.032, 6);

    // disconnect() clears interval timer and stops/disconnects all active scheduled sources.
    fallbackNode.disconnect();
    expect(clearIntervalCalls).toBe(1);
    expect(scheduledSources.every((s) => s.stopped && s.disconnected)).toBe(true);

    // Reconnecting to a custom AudioNode destination restarts scheduling cleanly without re-allocating pool buffers.
    const countBeforeReconnect = scheduledSources.length;
    ctxState.currentTime = 3.0;
    expect(fallbackNode.connect(customDest)).toBe(customDest);
    expect(createBufferCalls).toBe(32);
    expect(scheduledSources[countBeforeReconnect]?.connectedTo).toBe(customDest);
    expect(scheduledSources[countBeforeReconnect]?.startedAt).toBeCloseTo(3.032, 6);
    fallbackNode.disconnect();

    // 3. AudioWorklet addModule rejection falls back to scheduled_buffer_fallback (zero ScriptProcessorNode) & updates audioBackendMode.
    const warnLogs: string[] = [];
    class RejectingWorkletCtx extends FakePlainHttpAudioContext {
      audioWorklet = {
        addModule: () => Promise.reject(new Error('insecure worklet module')),
      };
    }
    const { bridge: fbBridge, scope: fbScope } = bootAudioVm({
      AudioContext: RejectingWorkletCtx,
      AudioWorkletNode: class UnusedWorkletNode {},
      console: {
        ...console,
        warn: (...args: unknown[]) => warnLogs.push(args.map(String).join(' ')),
      },
      setInterval: () => 1,
      clearInterval: () => undefined,
      fetch: async () => new Response(MINIMAL_VALID_WASM, { status: 200 }),
    });
    expect(fbBridge.getAudioHealthStats().audioBackendMode).toBe('uninitialized');
    fbBridge.setPlaying(true, 128);
    await new Promise<void>((r) => setTimeout(r, 25));
    expect(fbBridge.getAudioHealthStats().audioBackendMode).toBe('scheduled_buffer_fallback');
    expect(warnLogs.some((l) => l.includes('AudioBufferSourceNode scheduler'))).toBe(true);
    expect(warnLogs.some((l) => l.includes('ScriptProcessorNode'))).toBe(false);
    expect(scriptProcessorCalls).toBe(0);
    void fbScope;
  });

  it('passes cloneable ArrayBuffer (never cross-Isolate WebAssembly.Module) to AudioWorklet while keeping windowWasmInstantiations === 0', async () => {
    let compileStreamingCalls = 0;
    let windowWasmInstantiations = 0;
    const wasmFetchCalls: Array<{ url: string; cache?: string }> = [];
    const workletPostedMessages: Record<string, unknown>[] = [];

    const mockWebAssembly = {
      Module: WebAssembly.Module,
      Instance: WebAssembly.Instance,
      Memory: WebAssembly.Memory,
      instantiate: WebAssembly.instantiate.bind(WebAssembly),
      compile: WebAssembly.compile.bind(WebAssembly),
      compileStreaming: async (resp: Response | Promise<Response>): Promise<WebAssembly.Module> => {
        compileStreamingCalls += 1;
        const resolved = await resp;
        const bytes = await resolved.arrayBuffer();
        return WebAssembly.compile(bytes);
      },
    };

    class FakeAudioWorkletNode {
      port = {
        onmessage: null as ((ev: MessageEvent) => void) | null,
        postMessage: (msg: Record<string, unknown>) => {
          // Chromium V8 AudioWorkletGlobalScope runs in a separate V8 Isolate and rejects cross-Isolate WebAssembly.Module cloning.
          if (msg.wasmModule instanceof WebAssembly.Module || msg.wasmBytes instanceof WebAssembly.Module) {
            throw new Error('DataCloneError: cross-Isolate WebAssembly.Module cannot be posted to AudioWorklet');
          }
          workletPostedMessages.push(msg);
        },
      };
      connect(): void {}
      disconnect(): void {}
    }

    class FakeSecureAudioContext {
      state = 'running';
      sampleRate = 48000;
      currentTime = 0;
      destination = {};
      audioWorklet = { addModule: async () => undefined };
      resume = async () => undefined;
    }

    const { WorkletCtor, bridge } = bootAudioVm({
      WebAssembly: mockWebAssembly,
      AudioContext: FakeSecureAudioContext,
      AudioWorkletNode: FakeAudioWorkletNode,
      tonband_wasm_bindgen: async () => {
        windowWasmInstantiations += 1;
        return {};
      },
      fetch: async (url: string, init?: RequestInit) => {
        wasmFetchCalls.push({ url: String(url), cache: init?.cache });
        return new Response(MINIMAL_VALID_WASM, {
          status: 200,
          headers: { 'Content-Type': 'application/wasm' },
        });
      },
    });

    // 1. End-to-end AudioWorklet boot fetches raw ArrayBuffer with cache: 'no-cache',
    //    never calls Window-thread WebAssembly.compileStreaming, keeps windowWasmInstantiations === 0,
    //    and posts ArrayBuffer (never WebAssembly.Module) in { type: 'init_wasm', wasmBytes }.
    bridge.setPlaying(true, 128);
    await new Promise<void>((r) => setTimeout(r, 25));
    expect(wasmFetchCalls[0]).toEqual({ url: 'pkg/tonband_wasm_bg.wasm', cache: 'no-cache' });
    expect(compileStreamingCalls).toBe(0);
    expect(windowWasmInstantiations).toBe(0);
    expect(bridge.getAudioHealthStats().audioBackendMode).toBe('audio_worklet');
    const initMsg = workletPostedMessages.find((m) => m.type === 'init_wasm');
    expect(initMsg).toBeDefined();
    expect(initMsg?.wasmModule).toBeUndefined();
    expect(initMsg?.wasmBytes).toBeInstanceOf(ArrayBuffer);
    expect(initMsg?.wasmBytes).not.toBeInstanceOf(WebAssembly.Module);
    expect(Array.from(new Uint8Array(initMsg?.wasmBytes as ArrayBuffer))).toEqual(Array.from(MINIMAL_VALID_WASM));

    // 2. Dead Window-thread compileOrBufferWasm helper must be removed from TonaRustAudioWorkletProcessor.
    expect((WorkletCtor as unknown as Record<string, unknown>).compileOrBufferWasm).toBeUndefined();

    // 3. WorkletProcessor._initWasm instantiates cleanly inside the worklet isolate from BOTH
    //    ArrayBuffer (msg.wasmBytes, standard Chromium AudioWorklet path) AND WebAssembly.Module (msg.wasmModule, custom hosts/SDKs).
    const compiled = await WebAssembly.compile(MINIMAL_VALID_WASM);
    const rawArrayBuf = MINIMAL_VALID_WASM.slice().buffer;
    const bindgenReceived: unknown[] = [];
    let bindgenRuntimeSampleRate = 0;
    const mockBindgen = Object.assign(
      async (opts: { module_or_path: unknown }) => {
        bindgenReceived.push(opts.module_or_path);
        return {};
      },
      {
        WasmAudioRuntime: class BindgenSpyRuntime {
          constructor(sr: number) {
            bindgenRuntimeSampleRate = sr;
          }
          set_playing(): void {}
          set_bpm(): void {}
          set_node_parameter(): boolean {
            return true;
          }
          trigger_punch_in_fx(): void {}
          render_planar_block(): number {
            return 128;
          }
          capture_telemetry_json(): string {
            return '{}';
          }
        },
      },
    );
    const { WorkletCtor: BindgenWorkletCtor } = bootAudioVm({
      WebAssembly: mockWebAssembly,
      tonband_wasm_bindgen: mockBindgen,
    });
    const procWithBytes = new BindgenWorkletCtor();
    const bytesEvents: Record<string, unknown>[] = [];
    procWithBytes.port.postMessage = (m) => bytesEvents.push(m);
    procWithBytes.port.onmessage?.({ data: { type: 'init_wasm', wasmBytes: rawArrayBuf, sampleRate: 48000 } });
    await new Promise<void>((r) => setTimeout(r, 20));
    expect(bindgenReceived).toEqual([rawArrayBuf]);
    expect(bindgenRuntimeSampleRate).toBe(48000);
    expect(bytesEvents.some((e) => e.type === 'wasm_ready')).toBe(true);

    const procWithModule = new BindgenWorkletCtor();
    const modEvents: Record<string, unknown>[] = [];
    procWithModule.port.postMessage = (m) => modEvents.push(m);
    procWithModule.port.onmessage?.({ data: { type: 'init_wasm', wasmModule: compiled, sampleRate: 48000 } });
    await new Promise<void>((r) => setTimeout(r, 20));
    expect(bindgenReceived).toEqual([rawArrayBuf, compiled]);
    expect(modEvents.some((e) => e.type === 'wasm_ready')).toBe(true);

    let rawInstantiateArg: unknown = null;
    const spyRawWebAssembly = {
      ...mockWebAssembly,
      instantiate: async (modOrBytes: WebAssembly.Module | BufferSource, imports?: WebAssembly.Imports) => {
        rawInstantiateArg = modOrBytes;
        return modOrBytes instanceof WebAssembly.Module
          ? WebAssembly.instantiate(modOrBytes, imports)
          : WebAssembly.instantiate(modOrBytes, imports);
      },
    };
    const { WorkletCtor: RawWorkletCtor } = bootAudioVm({ WebAssembly: spyRawWebAssembly });
    const procRaw = new RawWorkletCtor();
    const rawEvents: Record<string, unknown>[] = [];
    procRaw.port.postMessage = (m) => rawEvents.push(m);
    procRaw.port.onmessage?.({ data: { type: 'init_wasm', wasmBytes: rawArrayBuf, sampleRate: 48000 } });
    await new Promise<void>((r) => setTimeout(r, 20));
    expect(rawInstantiateArg).toBe(rawArrayBuf);
    expect(rawEvents.some((e) => e.type === 'wasm_error')).toBe(false);
  });

  it('stream-compiles tona_studio_wasm in tona_studio_worker.ts with clone fallback, offline CacheStorage streaming, and retry preservation', async () => {
    const runWorkerInitScenario = async (opts: {
      online: boolean;
      compileStreamingFails?: boolean;
      failFirstFetch?: boolean;
      cachedWasm?: boolean;
    }): Promise<{
      readonly receivedModArg: unknown;
      readonly fetchCalls: number;
      readonly compileStreamingCalls: number;
      readonly posted: Record<string, unknown>[];
    }> => {
      let receivedModArg: unknown = null;
      let fetchCalls = 0;
      let compileStreamingCalls = 0;
      const posted: Record<string, unknown>[] = [];

      const mockWa = {
        Module: WebAssembly.Module,
        Instance: WebAssembly.Instance,
        Memory: WebAssembly.Memory,
        instantiate: WebAssembly.instantiate.bind(WebAssembly),
        compile: WebAssembly.compile.bind(WebAssembly),
        compileStreaming: async (resp: Response | Promise<Response>): Promise<WebAssembly.Module> => {
          compileStreamingCalls += 1;
          const resolved = await resp;
          if (opts.compileStreamingFails) throw new Error('worker streaming unsupported');
          return WebAssembly.compile(await resolved.arrayBuffer());
        },
      };

      const wasmStub = Object.assign(
        async (initOpts?: { module_or_path?: unknown }) => {
          receivedModArg = initOpts?.module_or_path ?? null;
          return {};
        },
        {
          tona_studio_wasm_init: () => undefined,
          tona_studio_wasm_init_for_project: () => undefined,
          tona_studio_wasm_set_audio_port: () => undefined,
          tona_studio_wasm_attach_opfs_sync_handle: () => false,
          tona_studio_wasm_get_state_json: () => '{"revision":1}',
          tona_studio_wasm_load_state_json: () => true,
        },
      );

      const scope: Record<string, unknown> = {
        console, Math, Number, String, Boolean, Object, Array, JSON, Date, Map, Set, Promise, Error,
        Uint8Array, Float32Array, Int32Array, ArrayBuffer, DataView, Response, Headers,
        WebAssembly: mockWa,
        setTimeout, clearTimeout, setInterval, clearInterval,
        navigator: { onLine: opts.online },
        wasm_bindgen: wasmStub,
        onmessage: null,
        postMessage: (m: Record<string, unknown>) => posted.push(m),
        caches: {
          match: async () =>
            opts.cachedWasm
              ? new Response(MINIMAL_VALID_WASM, {
                  status: 200,
                  headers: { 'Content-Type': 'application/wasm' },
                })
              : undefined,
        },
        fetch: async () => {
          fetchCalls += 1;
          if (opts.failFirstFetch && fetchCalls === 1) {
            return new Response('busy', { status: 503 });
          }
          return new Response(MINIMAL_VALID_WASM, {
            status: 200,
            headers: { 'Content-Type': 'application/wasm' },
          });
        },
      };
      scope.globalThis = scope;
      scope.self = scope;
      vm.runInContext(readCompiledJs('tona_studio_worker.js'), vm.createContext(scope));
      const onmsg = scope.onmessage as (ev: { data: unknown }) => Promise<void>;
      await onmsg({ data: { type: 'init', projectId: 'prewarm_proj' } });
      return { receivedModArg, fetchCalls, compileStreamingCalls, posted };
    };

    // 1. Online happy path: stream-compiles directly to WebAssembly.Module.
    const streaming = await runWorkerInitScenario({ online: true });
    expect(streaming.receivedModArg).toBeInstanceOf(WebAssembly.Module);
    expect(streaming.compileStreamingCalls).toBe(1);
    expect(streaming.fetchCalls).toBe(1);
    expect(streaming.posted.some((m) => m.type === 'wasm_ready' && m.hasWasm === true)).toBe(true);

    // 2. Streaming rejection falls back cleanly via clone().arrayBuffer() with 0 wasm_error messages.
    const fallback = await runWorkerInitScenario({ online: true, compileStreamingFails: true });
    expect(fallback.receivedModArg).toBeInstanceOf(ArrayBuffer);
    expect(Array.from(new Uint8Array(fallback.receivedModArg as ArrayBuffer))).toEqual(Array.from(MINIMAL_VALID_WASM));
    expect(fallback.fetchCalls).toBe(1);
    expect(fallback.posted.some((m) => m.type === 'wasm_error')).toBe(false);
    expect(fallback.posted.some((m) => m.type === 'wasm_ready' && m.hasWasm === true)).toBe(true);

    // 3. Offline CacheStorage hit skips network fetch and still stream-compiles cached WASM.
    const offline = await runWorkerInitScenario({ online: false, cachedWasm: true });
    expect(offline.fetchCalls).toBe(0);
    expect(offline.compileStreamingCalls).toBe(1);
    expect(offline.receivedModArg).toBeInstanceOf(WebAssembly.Module);

    // 4. Transient HTTP 503 triggers retry and stream-compiles retry response.
    const retried = await runWorkerInitScenario({ online: true, failFirstFetch: true });
    expect(retried.fetchCalls).toBe(2);
    expect(retried.compileStreamingCalls).toBe(1);
    expect(retried.receivedModArg).toBeInstanceOf(WebAssembly.Module);
  });

  it('probes navigator.gpu compute capabilities with explicit typed status, caching, and zero swallowed errors', async () => {
    // 1. Hardware WebGPU adapter present: caches in-flight & resolved promise across concurrent and sequential calls.
    let requestAdapterCalls = 0;
    let receivedOptions: unknown = null;
    const { bridge: gpuBridge } = bootAudioVm({
      WebGL2RenderingContext: class FakeWebGL2 {},
      navigator: {
        gpu: {
          requestAdapter: async (opts?: unknown) => {
            requestAdapterCalls += 1;
            receivedOptions = opts;
            await new Promise<void>((r) => setTimeout(r, 10));
            return {
              info: {
                description: 'Apple M3 Max GPU',
                architecture: 'metal-3',
              },
              limits: {
                maxStorageBufferBindingSize: 268435456,
                maxComputeInvocationsPerWorkgroup: 1024,
              },
            };
          },
        },
      },
    });

    const preProbe = gpuBridge.getWebGpuStatus();
    expect(preProbe.supported).toBe(true);
    expect(preProbe.available).toBe(false);
    expect(preProbe.reason).toBeTruthy();

    const p1 = gpuBridge.probeWebGpuCompute();
    const p2 = gpuBridge.probeWebGpuCompute();
    expect(p1).toBe(p2);
    const [r1, r2] = await Promise.all([p1, p2]);
    const r3 = await gpuBridge.probeWebGpuCompute();

    expect(requestAdapterCalls).toBe(1);
    expect(receivedOptions).toEqual({ powerPreference: 'high-performance' });
    const expectedStatus: WebGpuComputeStatus = {
      supported: true,
      available: true,
      backend: 'webgpu',
      adapterName: 'Apple M3 Max GPU',
      architecture: 'metal-3',
      maxStorageBufferBindingSize: 268435456,
      maxComputeInvocationsPerWorkgroup: 1024,
      reason: null,
    };
    expect(r1).toEqual(expectedStatus);
    expect(r2).toEqual(expectedStatus);
    expect(r3).toEqual(expectedStatus);
    expect(gpuBridge.getWebGpuStatus()).toEqual(expectedStatus);

    // 2. Non-secure context with WebGL2 available: reports webgl2_fallback with explicit secure-context reason.
    const { bridge: httpBridge } = bootAudioVm({
      isSecureContext: false,
      WebGL2RenderingContext: class FakeWebGL2 {},
      navigator: {},
    });
    const httpStatus = await httpBridge.probeWebGpuCompute();
    expect(httpStatus).toEqual({
      supported: false,
      available: false,
      backend: 'webgl2_fallback',
      adapterName: '',
      architecture: '',
      maxStorageBufferBindingSize: 0,
      maxComputeInvocationsPerWorkgroup: 0,
      reason: 'WebGPU requires a secure context (HTTPS or localhost)',
    });

    // 3. Headless environment without navigator.gpu or WebGL2: reports unavailable with explicit reason.
    const { bridge: headlessBridge } = bootAudioVm({ navigator: {} });
    const headlessStatus = await headlessBridge.probeWebGpuCompute();
    expect(headlessStatus.backend).toBe('unavailable');
    expect(headlessStatus.supported).toBe(false);
    expect(headlessStatus.available).toBe(false);
    expect(headlessStatus.reason).toContain('navigator.gpu');

    // 4. requestAdapter returns null: reports explicit non-null reason.
    const { bridge: nullAdapterBridge } = bootAudioVm({
      WebGL2RenderingContext: class FakeWebGL2 {},
      navigator: { gpu: { requestAdapter: async () => null } },
    });
    const nullStatus = await nullAdapterBridge.probeWebGpuCompute();
    expect(nullStatus.supported).toBe(true);
    expect(nullStatus.available).toBe(false);
    expect(nullStatus.backend).toBe('webgl2_fallback');
    expect(nullStatus.reason).toContain('returned null');

    // 5. requestAdapter rejects: logs warning and returns explicit failure reason (never swallowed).
    const probeWarnings: string[] = [];
    const { bridge: errBridge } = bootAudioVm({
      console: {
        ...console,
        warn: (...args: unknown[]) => probeWarnings.push(args.map(String).join(' ')),
      },
      navigator: {
        gpu: {
          requestAdapter: async () => {
            throw new Error('GPU process crashed');
          },
        },
      },
    });
    const errStatus = await errBridge.probeWebGpuCompute();
    expect(errStatus.supported).toBe(true);
    expect(errStatus.available).toBe(false);
    expect(errStatus.backend).toBe('unavailable');
    expect(errStatus.reason).toContain('GPU process crashed');
    expect(probeWarnings.some((w) => w.includes('WebGPU adapter probe failed'))).toBe(true);
  });

  it('routes get_webgpu_compute_status and enable_webgpu_compute in tona_studio_worker.ts across default, opt-in success, and error paths', async () => {
    const bootWorker = async (extraWasm: Record<string, unknown>) => {
      const posted: Record<string, unknown>[] = [];
      const warns: string[] = [];
      const wasmStub = Object.assign(async () => ({}), {
        tona_studio_wasm_init: () => undefined,
        tona_studio_wasm_init_for_project: () => undefined,
        tona_studio_wasm_set_audio_port: () => undefined,
        tona_studio_wasm_attach_opfs_sync_handle: () => false,
        tona_studio_wasm_get_state_json: () => '{"revision":1}',
        tona_studio_wasm_load_state_json: () => true,
        ...extraWasm,
      });
      const scope: Record<string, unknown> = {
        console: { ...console, warn: (...args: unknown[]) => warns.push(args.map(String).join(' ')) },
        Math, Number, String, Boolean, Object, Array, JSON, Date, Map, Set, Promise, Error,
        Uint8Array, Float32Array, Int32Array, ArrayBuffer, DataView, Response, Headers, WebAssembly,
        setTimeout, clearTimeout, setInterval, clearInterval,
        wasm_bindgen: wasmStub,
        onmessage: null,
        postMessage: (m: Record<string, unknown>) => posted.push(m),
      };
      scope.globalThis = scope;
      scope.self = scope;
      vm.runInContext(readCompiledJs('tona_studio_worker.js'), vm.createContext(scope));
      const send = (data: unknown) => (scope.onmessage as (ev: { data: unknown }) => Promise<void>)({ data });
      await send({ type: 'init', projectId: 'webgpu_gate_p' });
      return { send, posted, warns, resp: (id: string) => posted.find((m) => m.requestId === id) };
    };

    const def = await bootWorker({ tona_studio_wasm_webgpu_compute_compiled: () => false });
    await def.send({ type: 'get_webgpu_compute_status', requestId: 'def-s' });
    await def.send({ type: 'bridge_command', requestId: 'def-e', request: { cmd: 'enable_webgpu_compute' } });
    expect(def.resp('def-s')).toEqual({
      type: 'bridge_response',
      requestId: 'def-s',
      response: {
        status: 'ok',
        compiled: false,
        enabled: false,
        reason: 'Default WASM bundle built without opt-in flm-gpu-wgpu feature',
      },
    });
    expect(def.resp('def-e')).toEqual({
      type: 'bridge_response',
      requestId: 'def-e',
      response: {
        status: 'unavailable',
        compiled: false,
        enabled: false,
        reason: 'Opt-in flm-gpu-wgpu WebGPU compute feature is not compiled into this WASM bundle',
      },
    });

    let enableCalls = 0;
    const ok = await bootWorker({
      tona_studio_wasm_webgpu_compute_compiled: () => true,
      tona_studio_wasm_enable_webgpu_compute: async () => {
        enableCalls += 1;
        return { adapter: 'wgpu-webgpu' };
      },
    });
    await ok.send({ type: 'bridge_command', requestId: 'ok-s0', request: { cmd: 'get_webgpu_compute_status' } });
    await ok.send({ type: 'enable_webgpu_compute', requestId: 'ok-en' });
    await ok.send({ type: 'get_webgpu_compute_status', requestId: 'ok-s1' });
    expect(enableCalls).toBe(1);
    expect(ok.resp('ok-s0')).toEqual({
      type: 'bridge_response',
      requestId: 'ok-s0',
      response: { status: 'ok', compiled: true, enabled: false },
    });
    expect(ok.resp('ok-en')).toEqual({
      type: 'bridge_response',
      requestId: 'ok-en',
      response: { status: 'ok', compiled: true, enabled: true, detail: { adapter: 'wgpu-webgpu' } },
    });
    expect(ok.resp('ok-s1')).toEqual({
      type: 'bridge_response',
      requestId: 'ok-s1',
      response: { status: 'ok', compiled: true, enabled: true },
    });

    const fail = await bootWorker({
      tona_studio_wasm_webgpu_compute_compiled: () => true,
      tona_studio_wasm_enable_webgpu_compute: async () => {
        throw new Error('no wgpu adapter');
      },
    });
    await fail.send({ type: 'bridge_command', requestId: 'err-en', request: { cmd: 'enable_webgpu_compute' } });
    await fail.send({ type: 'get_webgpu_compute_status', requestId: 'err-s1' });
    expect(fail.resp('err-en')).toEqual({
      type: 'bridge_response',
      requestId: 'err-en',
      response: { status: 'error', compiled: true, enabled: false, reason: 'Error: no wgpu adapter' },
    });
    expect(fail.resp('err-s1')).toEqual({
      type: 'bridge_response',
      requestId: 'err-s1',
      response: { status: 'ok', compiled: true, enabled: false },
    });
    expect(fail.warns.some((w) => w.includes('[StudioWorker] WebGPU compute init failed:'))).toBe(true);
  });
});
