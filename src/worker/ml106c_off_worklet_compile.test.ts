import * as fs from 'node:fs';
import * as path from 'node:path';
import * as vm from 'node:vm';
import { describe, expect, it } from 'vitest';

const REPO_ROOT = path.resolve(__dirname, '..', '..');
const WEB_DIR = path.join(REPO_ROOT, 'tona', 'web');
const MAX_TONBAND_JS_LINES = 300;
const WORKLET_QUANTUM_FRAMES = 128;
const SAMPLE_RATE_HZ = 48_000;
const PRECOMPILED_SCHEMA_VERSION = 1;

const readWebBundle = (fileName: string): string =>
  fs.readFileSync(path.join(WEB_DIR, fileName), 'utf8');

interface PortEndpoint {
  onmessage: ((ev: { data: unknown }) => void) | null;
  postMessage(msg: unknown, transfer?: Transferable[]): void;
  start(): void;
}

interface ControlledPortPair {
  readonly port1: PortEndpoint;
  readonly port2: PortEndpoint;
  readonly sent1to2: Record<string, unknown>[];
  readonly sent2to1: Record<string, unknown>[];
  setHold2to1(hold: boolean): void;
  takeHeld2to1(): Record<string, unknown>[];
  deliverTo1(msg: Record<string, unknown>): void;
}

function createControlledPortPair(): ControlledPortPair {
  const sent1to2: Record<string, unknown>[] = [];
  const sent2to1: Record<string, unknown>[] = [];
  const held2to1: Record<string, unknown>[] = [];
  let hold2to1 = false;
  const port1: PortEndpoint = {
    onmessage: null,
    start: () => undefined,
    postMessage(msg: unknown): void {
      if (msg && typeof msg === 'object') sent1to2.push(msg as Record<string, unknown>);
      port2.onmessage?.({ data: msg });
    },
  };
  const port2: PortEndpoint = {
    onmessage: null,
    start: () => undefined,
    postMessage(msg: unknown): void {
      if (msg && typeof msg === 'object') {
        const rec = msg as Record<string, unknown>;
        sent2to1.push(rec);
        if (hold2to1) {
          held2to1.push(rec);
          return;
        }
      }
      port1.onmessage?.({ data: msg });
    },
  };
  return {
    port1,
    port2,
    sent1to2,
    sent2to1,
    setHold2to1: (hold: boolean) => { hold2to1 = hold; },
    takeHeld2to1: () => held2to1.splice(0, held2to1.length),
    deliverTo1: (msg: Record<string, unknown>) => port1.onmessage?.({ data: msg }),
  };
}

interface PrecompiledGraphEnvelope {
  readonly schema_version: number;
  readonly graph: { readonly bpm: number; readonly loop_length_beats: number; readonly loop_enabled: boolean; readonly event_count: number; readonly tag: string };
  readonly diagnostics: readonly string[];
}

function parseBpmFromSource(source: string): number {
  const m = /(?:^|\n)\s*bpm\s*:\s*([0-9]+(?:\.[0-9]+)?)/i.exec(source);
  return m ? Number(m[1]) : 128;
}

function buildPrecompiledGraphJson(source: string, tag = 'compiled'): string {
  const env: PrecompiledGraphEnvelope = {
    schema_version: PRECOMPILED_SCHEMA_VERSION,
    graph: { bpm: parseBpmFromSource(source), loop_length_beats: 16, loop_enabled: true, event_count: 8, tag },
    diagnostics: [],
  };
  return JSON.stringify(env);
}

interface RuntimeCallRecord {
  readonly loadScriptCalls: { readonly source: string; readonly quantizeBars: number | null }[];
  readonly loadCompiledCalls: { readonly graphJson: string; readonly source: string; readonly quantizeBars: number | null }[];
  activeBpm: number;
  activeAmplitude: number;
  activeTag: string;
}

interface TonbandBridgeApi {
  takeStudioWorkerAudioPort(): PortEndpoint | null;
  loadScript(source: unknown): void;
  loadCompiledGraph(source: unknown, compiledGraphJson: unknown, quantized?: unknown): void;
  postWorkletCommand(msg: Record<string, unknown>, activate?: boolean): void;
  setPlaying(playing: unknown, bpm: unknown): void;
  getLoopState(): string;
  getAudioHealthStats(): { readonly scriptReloadCount: number; readonly blocksProcessed: number; readonly nonSilentBlocks: number };
}

interface BootOptions {
  readonly projectId?: string;
  readonly supportWorkerCompile?: boolean;
  readonly supportRuntimeCompiledLoad?: boolean;
  readonly attachWorkerPort?: boolean;
  readonly preloadBeforeInit?: string;
}

async function bootOffWorkletCompileStack(opts: BootOptions = {}) {
  const projectId = opts.projectId ?? 'ml106c_live_session';
  const supportWorkerCompile = opts.supportWorkerCompile ?? true;
  const supportRuntimeCompiledLoad = opts.supportRuntimeCompiledLoad ?? true;
  const attachWorkerPort = opts.attachWorkerPort ?? true;
  const channel = createControlledPortPair();
  const bridgeEvents: Record<string, unknown>[] = [];
  const workerCompileCalls: { readonly source: string; readonly projectId: string }[] = [];
  const workerCache = new Map<string, string>();
  const runtimeCalls: RuntimeCallRecord = { loadScriptCalls: [], loadCompiledCalls: [], activeBpm: 128, activeAmplitude: 0, activeTag: 'none' };

  interface ProcHandle { port: PortEndpoint; _handleMessage(msg: unknown): void; process(i: Float32Array[][], o: Float32Array[][]): boolean; }
  let activeProcessor: ProcHandle | null = null;
  let registeredCtor: (new () => ProcHandle) | null = null;
  let phase = 0;

  const installGraph = (bpm: number, tag: string): string => {
    runtimeCalls.activeBpm = bpm;
    runtimeCalls.activeAmplitude = 0.35;
    runtimeCalls.activeTag = tag;
    return JSON.stringify({ ok: true, bpm, loop_start_beat: 0, loop_length_beats: 16, loop_enabled: true, node_count: 4, event_count: 8, diagnostics: [] });
  };

  const runtimeFactory = {
    create(): Record<string, unknown> {
      let beat = 0;
      let playing = false;
      const checkCompiled = (graphJson: string): PrecompiledGraphEnvelope => {
        const parsed = JSON.parse(graphJson) as PrecompiledGraphEnvelope;
        if (parsed.schema_version !== PRECOMPILED_SCHEMA_VERSION || !(parsed.graph?.bpm > 0)) {
          throw new Error(`Invalid precompiled graph schema_version ${String(parsed.schema_version)}`);
        }
        return parsed;
      };
      const rt: Record<string, unknown> = {
        load_script(source: string): string {
          runtimeCalls.loadScriptCalls.push({ source, quantizeBars: null });
          if (source.includes('SYNTAX_ERR')) throw new Error('Tona compilation failed: error: unexpected token');
          return installGraph(parseBpmFromSource(source), `sync:${source.trim()}`);
        },
        load_script_quantized(source: string, quantizeBars: number): string {
          runtimeCalls.loadScriptCalls.push({ source, quantizeBars });
          if (source.includes('SYNTAX_ERR')) throw new Error('Tona compilation failed: error: unexpected token');
          return installGraph(parseBpmFromSource(source), `sync_q:${source.trim()}`);
        },
        set_playing: (p: boolean) => { playing = p; },
        set_bpm: (b: number) => { runtimeCalls.activeBpm = b; },
        bpm: () => runtimeCalls.activeBpm,
        current_beat: () => beat,
        pending_bar_swap_beat: () => -1.0,
        set_node_parameter: () => true,
        trigger_punch_in_fx: () => undefined,
        render_planar_block(left: Float32Array, right: Float32Array): number {
          const amp = playing ? runtimeCalls.activeAmplitude : 0;
          for (let i = 0; i < left.length; i++) {
            const s = Math.sin(phase) * amp;
            left[i] = s;
            right[i] = s;
            phase += (2 * Math.PI * runtimeCalls.activeBpm * 2) / SAMPLE_RATE_HZ;
          }
          if (playing) beat += (left.length / SAMPLE_RATE_HZ) * (runtimeCalls.activeBpm / 60);
          return left.length;
        },
        capture_telemetry_json: () => JSON.stringify({ current_beat: beat, bpm: runtimeCalls.activeBpm }),
      };
      if (supportRuntimeCompiledLoad) {
        rt.load_compiled_graph = (graphJson: string, source: string): string => {
          runtimeCalls.loadCompiledCalls.push({ graphJson, source, quantizeBars: null });
          const parsed = checkCompiled(graphJson);
          return installGraph(parsed.graph.bpm, parsed.graph.tag);
        };
        rt.load_compiled_graph_quantized = (graphJson: string, source: string, quantizeBars: number): string => {
          runtimeCalls.loadCompiledCalls.push({ graphJson, source, quantizeBars });
          const parsed = checkCompiled(graphJson);
          return installGraph(parsed.graph.bpm, parsed.graph.tag);
        };
      }
      return rt;
    },
  };

  class MockAudioWorkletNode {
    readonly port: PortEndpoint;
    constructor() {
      if (!registeredCtor) throw new Error('TonaRustAudioWorkletProcessor not registered');
      const proc = new registeredCtor();
      activeProcessor = proc;
      const nodePort: PortEndpoint = { onmessage: null, start: () => undefined, postMessage: (msg: unknown) => proc._handleMessage(msg) };
      proc.port = {
        onmessage: null,
        start: () => undefined,
        postMessage(msg: unknown): void {
          if (msg && typeof msg === 'object') bridgeEvents.push(msg as Record<string, unknown>);
          nodePort.onmessage?.({ data: msg });
        },
      };
      this.port = nodePort;
    }
    connect(): void {}
    disconnect(): void {}
  }

  class MockAudioContext {
    readonly sampleRate = SAMPLE_RATE_HZ;
    readonly state = 'running';
    readonly currentTime = 0;
    readonly baseLatency = 0;
    readonly outputLatency = 0;
    readonly destination = {};
    readonly audioWorklet = { addModule: async (): Promise<void> => undefined };
    async resume(): Promise<void> {}
  }

  const winScope: Record<string, unknown> = {
    Float32Array, Uint8Array, Int32Array, ArrayBuffer, DataView, Map, Set, Math, Number, String,
    Boolean, Object, JSON, Date, Promise, Error, RegExp, console, TextEncoder, TextDecoder,
    performance, setTimeout, clearTimeout, setInterval, clearInterval,
    MessageChannel: attachWorkerPort ? function MockChannel() { return channel; } : undefined,
    AudioContext: MockAudioContext, AudioWorkletNode: MockAudioWorkletNode, TonaWasmAudioRuntimeFactory: runtimeFactory,
    registerProcessor: (name: string, ctor: new () => ProcHandle) => {
      if (name === 'tona-rust-audio-worklet-processor') registeredCtor = ctor;
    },
  };
  winScope.globalThis = winScope;
  const winCtx = vm.createContext(winScope);
  vm.runInContext(readWebBundle('telemetry_decoder.js'), winCtx);
  vm.runInContext(readWebBundle('tona_rust_worklet.js'), winCtx);
  vm.runInContext(readWebBundle('tonband.js'), winCtx);
  const bridge = winScope.TonbandBridge as TonbandBridgeApi;

  if (attachWorkerPort) {
    const workerWasm = Object.assign(async () => undefined, {
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_ingest_audio_telemetry: () => true,
      tona_studio_wasm_ingest_audio_telemetry_f32: () => true,
      tona_studio_wasm_attach_opfs_sync_handle: () => false,
      tona_studio_wasm_handle_envelope: (b: Uint8Array) => b,
      tona_studio_wasm_execute_bridge_command_json: () => '{}',
      tona_studio_wasm_dispatch_worker_message_json: () => '{"shouldPersist":false}',
      tona_studio_wasm_dispatch_js_event: () => '{"shouldPersist":false}',
      tona_studio_wasm_tick_telemetry: () => new Uint8Array(0),
      tona_studio_wasm_tick_telemetry_json: () => '{}',
      tona_studio_wasm_save_snapshot: () => new Uint8Array(0),
      tona_studio_wasm_load_snapshot: () => true,
      tona_studio_wasm_get_state_json: () => '{"revision":1}',
      tona_studio_wasm_load_state_json: () => true,
      ...(supportWorkerCompile
        ? {
            tona_studio_wasm_compile_worklet_graph_json(src: string, pid: string): string {
              workerCompileCalls.push({ source: src, projectId: pid });
              const key = `${pid}::${src}`, hit = workerCache.get(key);
              if (hit !== undefined) return JSON.stringify({ ok: true, compiled_graph_json: hit, cache_hit: true });
              if (src.includes('SYNTAX_ERR')) return JSON.stringify({ ok: false, error: 'Tona compilation failed: error: unexpected token', cache_hit: false });
              const compiled = buildPrecompiledGraphJson(src, `worker:${src.trim()}`);
              workerCache.set(key, compiled);
              return JSON.stringify({ ok: true, compiled_graph_json: compiled, cache_hit: false });
            },
          }
        : {}),
    });
    const workerScope: Record<string, unknown> = {
      Float32Array, Uint8Array, Int32Array, ArrayBuffer, DataView, Map, Set, Math, Number, String,
      Boolean, Object, JSON, Date, Promise, Error, RegExp, console, TextEncoder, TextDecoder,
      setInterval, clearInterval, setTimeout, clearTimeout,
      wasm_bindgen: workerWasm, location: { hash: `#s=${projectId}` }, postMessage: () => undefined, onmessage: null,
    };
    workerScope.globalThis = workerScope;
    workerScope.self = workerScope;
    vm.runInContext(readWebBundle('tona_studio_worker.js'), vm.createContext(workerScope));
    const audioPort = bridge.takeStudioWorkerAudioPort();
    expect(audioPort).not.toBeNull();
    const onMsg = workerScope.onmessage as ((ev: { data: unknown }) => Promise<void>) | null;
    if (!onMsg) throw new Error('tona_studio_worker did not register onmessage');
    await onMsg({ data: { type: 'init', projectId, audioPort } });
  }

  if (opts.preloadBeforeInit !== undefined) bridge.loadScript(opts.preloadBeforeInit);
  bridge.setPlaying(true, 128);
  await new Promise<void>((resolve) => setTimeout(resolve, 0));

  return {
    bridge, channel, runtimeCalls, workerCompileCalls, bridgeEvents,
    renderWorkletBlock(): { readonly left: Float32Array; readonly right: Float32Array } {
      if (!activeProcessor) throw new Error('AudioWorkletProcessor not initialized');
      const left = new Float32Array(WORKLET_QUANTUM_FRAMES), right = new Float32Array(WORKLET_QUANTUM_FRAMES);
      activeProcessor.process([], [[left, right]]);
      return { left, right };
    },
  };
}

describe('ML.106c: off-worklet Tona compilation & precompiled graph handoff', () => {
  it('compiles bridge.loadScript off-RT in tona_studio_worker with zero audio-thread load_script calls', async () => {
    const h = await bootOffWorkletCompileStack({ projectId: 'daw_proj_42' });
    const song = 'bpm: 134\nkick = Drum(#kick)\nkick [X _ _ _]\n';
    h.bridge.loadScript(song);

    expect(h.runtimeCalls.loadScriptCalls).toHaveLength(0);
    expect(h.workerCompileCalls).toEqual([{ source: song, projectId: 'daw_proj_42' }]);
    expect(h.runtimeCalls.loadCompiledCalls).toHaveLength(1);
    expect(h.runtimeCalls.loadCompiledCalls[0]?.source).toBe(song);
    expect(h.runtimeCalls.loadCompiledCalls[0]?.quantizeBars).toBeNull();
    expect(h.runtimeCalls.activeBpm).toBe(134);
    expect(h.bridge.getAudioHealthStats().scriptReloadCount).toBe(1);
    expect(h.channel.sent2to1[0]).toMatchObject({ type: 'compiled_worklet_script', reqSeq: 1, ok: true, source: song, cacheHit: false });

    const song2 = 'bpm: 140\nkick = Drum(#kick)\nkick [X _ X _]\n';
    h.bridge.postWorkletCommand({ type: 'load_script', source: song2, quantizeBeats: 8 });
    expect(h.runtimeCalls.loadScriptCalls).toHaveLength(0);
    expect(h.runtimeCalls.loadCompiledCalls[1]).toMatchObject({ source: song2, quantizeBars: 2 });

    // Re-loading `song` after switching via `bridge.loadScript` hits the worker's O(1) cache.
    h.bridge.loadScript('bpm: 138\nkick = Drum(#kick)\nkick [X X _ _]\n');
    h.bridge.loadScript(song);
    expect(h.runtimeCalls.loadScriptCalls).toHaveLength(0);
    expect(h.runtimeCalls.loadCompiledCalls).toHaveLength(4);
    expect(h.channel.sent2to1[h.channel.sent2to1.length - 1]).toMatchObject({ type: 'compiled_worklet_script', ok: true, source: song, cacheHit: true });

    // Boot-time loadScript queued before AudioWorklet init also offloads with 0 load_script calls.
    const bootQueued = await bootOffWorkletCompileStack({ projectId: 'boot_proj', preloadBeforeInit: song });
    expect(bootQueued.runtimeCalls.loadScriptCalls).toHaveLength(0);
    expect(bootQueued.runtimeCalls.loadCompiledCalls).toHaveLength(1);
    expect(bootQueued.runtimeCalls.activeBpm).toBe(134);
  });

  it('suppresses stale out-of-order reqSeq replies during rapid live-coding edits', async () => {
    const h = await bootOffWorkletCompileStack();
    h.channel.setHold2to1(true);
    const edit1 = 'bpm: 110\nkick = Drum(#kick)\n';
    const edit2 = 'bpm: 125\nkick = Drum(#kick)\n';
    const edit3 = 'bpm: 148\nkick = Drum(#kick)\n';
    h.bridge.loadScript(edit1);
    h.bridge.loadScript(edit2);
    h.bridge.loadScript(edit3);

    const replies = h.channel.takeHeld2to1();
    expect(replies).toHaveLength(3);
    h.channel.deliverTo1(replies[1] ?? {});
    h.channel.deliverTo1(replies[0] ?? {});
    expect(h.runtimeCalls.loadCompiledCalls).toHaveLength(0);

    h.channel.deliverTo1(replies[2] ?? {});
    h.channel.deliverTo1(replies[1] ?? {});
    expect(h.runtimeCalls.loadScriptCalls).toHaveLength(0);
    expect(h.runtimeCalls.loadCompiledCalls).toHaveLength(1);
    expect(h.runtimeCalls.loadCompiledCalls[0]?.source).toBe(edit3);
    expect(h.runtimeCalls.activeBpm).toBe(148);
    expect(h.bridge.getAudioHealthStats().scriptReloadCount).toBe(1);

    // Direct loadCompiledGraph cancels an older in-flight worker compile reply.
    h.bridge.loadScript('bpm: 115\nkick = Drum(#kick)\n');
    const inFlight = h.channel.takeHeld2to1();
    const edit5 = 'bpm: 160\nkick = Drum(#kick)\n';
    h.bridge.loadCompiledGraph(edit5, buildPrecompiledGraphJson(edit5, 'direct:edit5'), false);
    h.channel.deliverTo1(inFlight[0] ?? {});
    expect(h.runtimeCalls.loadScriptCalls).toHaveLength(0);
    expect(h.runtimeCalls.loadCompiledCalls).toHaveLength(2);
    expect(h.runtimeCalls.activeTag).toBe('direct:edit5');
  });

  it('preserves running audio graph and emits script_error when worker compile fails', async () => {
    const h = await bootOffWorkletCompileStack();
    h.bridge.loadScript('bpm: 132\nlead = PolySynth()\nlead [C4 E4 G4 B4]\n');
    expect(Math.max(...Array.from(h.renderWorkletBlock().left, Math.abs))).toBeGreaterThan(0.1);

    h.bridgeEvents.length = 0;
    h.bridge.loadScript('bpm: 90\nlead = SYNTAX_ERR\n');
    expect(h.runtimeCalls.loadScriptCalls).toHaveLength(0);
    expect(h.runtimeCalls.loadCompiledCalls).toHaveLength(1);
    expect(h.runtimeCalls.activeBpm).toBe(132);
    expect(h.bridge.getAudioHealthStats().scriptReloadCount).toBe(1);
    const errEvents = h.bridgeEvents.filter((e) => e.type === 'script_error');
    expect(errEvents).toHaveLength(1);
    expect(String(errEvents[0]?.error ?? '')).toContain('Tona compilation failed:');
    expect(Math.max(...Array.from(h.renderWorkletBlock().left, Math.abs))).toBeGreaterThan(0.1);
  });

  it('falls back seamlessly to load_script on unsupported: true, legacy runtime, or missing worker port', async () => {
    const song = 'bpm: 122\nkick = Drum(#kick)\nkick [X _ _ _]\n';
    const legacyWorker = await bootOffWorkletCompileStack({ supportWorkerCompile: false });
    legacyWorker.bridge.postWorkletCommand({ type: 'load_script', source: song, quantized: false });
    expect(legacyWorker.channel.sent2to1[0]).toMatchObject({ type: 'compiled_worklet_script', reqSeq: 1, ok: false, unsupported: true, source: song, quantized: false });
    expect(legacyWorker.runtimeCalls.loadCompiledCalls).toHaveLength(0);
    expect(legacyWorker.runtimeCalls.loadScriptCalls).toEqual([{ source: song, quantizeBars: 0 }]);
    expect(legacyWorker.bridgeEvents.some((e) => e.type === 'script_loaded')).toBe(true);

    const legacyRt = await bootOffWorkletCompileStack({ supportRuntimeCompiledLoad: false });
    legacyRt.bridge.loadScript(song);
    expect(legacyRt.workerCompileCalls).toHaveLength(0);
    expect(legacyRt.runtimeCalls.loadScriptCalls).toEqual([{ source: song, quantizeBars: null }]);

    const standalone = await bootOffWorkletCompileStack({ attachWorkerPort: false });
    standalone.bridge.loadScript(song);
    expect(standalone.runtimeCalls.loadScriptCalls).toEqual([{ source: song, quantizeBars: null }]);
  });

  it('installs direct bridge.loadCompiledGraph with zero worker roundtrips and keeps tonband.js < 300 lines', async () => {
    const h = await bootOffWorkletCompileStack();
    const songA = 'bpm: 128\nloop 1..5\npad = PolySynth()\n', graphA = buildPrecompiledGraphJson(songA, 'pre_a');
    const songB = 'bpm: 145\npad = PolySynth()\n', graphB = buildPrecompiledGraphJson(songB, 'pre_b');
    h.bridge.loadCompiledGraph(songA, graphA);
    h.bridge.loadCompiledGraph(songB, graphB, false);

    expect(h.workerCompileCalls).toHaveLength(0);
    expect(h.channel.sent1to2.filter((m) => m.type === 'compile_worklet_script')).toHaveLength(0);
    expect(h.runtimeCalls.loadScriptCalls).toHaveLength(0);
    expect(h.runtimeCalls.loadCompiledCalls).toEqual([
      { graphJson: graphA, source: songA, quantizeBars: null },
      { graphJson: graphB, source: songB, quantizeBars: 0 },
    ]);
    expect(h.runtimeCalls.activeBpm).toBe(145);
    expect(JSON.parse(h.bridge.getLoopState()) as { bpm: number }).toMatchObject({ bpm: 145 });

    const tonbandJs = readWebBundle('tonband.js');
    const lineCount = tonbandJs.endsWith('\n') ? tonbandJs.split('\n').length - 1 : tonbandJs.split('\n').length;
    expect(lineCount).toBeLessThan(MAX_TONBAND_JS_LINES);
  });
});
