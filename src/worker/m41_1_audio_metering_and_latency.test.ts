import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { compileWorkerSources } from './test_support/compile_worker_sources';

const REPO_ROOT = path.resolve(__dirname, '..', '..');
const COMPILED_DIR = path.join(REPO_ROOT, 'target', 'vitest_m41_1_worker_compile');

interface TelemetryManifest {
  readonly track_ids: readonly string[];
  readonly compressor_slots: readonly never[];
  readonly mod_routes: readonly never[];
  readonly selected_eq_track?: string | null;
}

interface DecodedTelemetryFrame {
  readonly peak_l: number;
  readonly peak_r: number;
  readonly track_peaks: Readonly<Record<string, readonly [number, number]>>;
}

interface TelemetryDecoderApi {
  readonly BINARY_TELEMETRY_F32_LEN: number;
  readonly MAX_TRACK_PEAK_LINEAR: number;
  readonly TELEM_IDX_PEAK_L: number;
  readonly TELEM_IDX_PEAK_R: number;
  readonly TELEM_IDX_TRACK_METER_COUNT: number;
  readonly TELEM_OFFSET_TRACK_PEAKS: number;
  readonly TELEM_TRACK_PEAK_STRIDE: number;
  decodeBinaryTelemetryF32(
    f32: Float32Array,
    isRunning: boolean,
    manifest?: TelemetryManifest | null,
  ): DecodedTelemetryFrame;
}

interface TonbandBridgeApi {
  loadScript(source: string): void;
  setLoop(startBeat: number, lengthBeats: number, enabled?: boolean): void;
  seekToBeat(beat: number): void;
  setPlaying(playing: boolean, bpm: number): void;
  getCurrentBeat(): number;
  setNodeParameter(nodeName: string, paramName: string, value: number): void;
  resetLoudnessMeter(): void;
  previewSample(sampleName: string, maxDurationSec?: number): void;
  noteOff(noteName: string, instrumentId?: string): void;
  ingestWorkletMessage(data: Record<string, unknown>): void;
}

interface WorkletProcessorInstance {
  port: {
    onmessage: ((event: { data: unknown }) => void) | null;
    postMessage(msg: Record<string, unknown>, transfer?: Transferable[]): void;
  };
  maxSampleJump: number;
  glitchClickCount: number;
  hasPrevSample: boolean;
  outputLatencySec: number;
  process(inputs: Float32Array[][], outputs: Float32Array[][]): boolean;
}

interface WorkletProcessorCtor {
  new (): WorkletProcessorInstance;
  computeCurrentBeat(state: Record<string, unknown>, ctx: unknown): number;
  resolveOutputLatencySec(ctx: unknown, fallbackSec?: number): number;
  connectAudioNode: (
    ctx: unknown,
    wasmP: unknown,
    onTelem: unknown,
    onReady: (node: unknown, bytes: null, isFallback: boolean) => void,
  ) => void;
}

beforeAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
  compileWorkerSources(REPO_ROOT, COMPILED_DIR);
});

afterAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
});

function bootVm(extraScope: Record<string, unknown> = {}): {
  readonly decoder: TelemetryDecoderApi;
  readonly bridge: TonbandBridgeApi;
  readonly WorkletCtor: WorkletProcessorCtor;
  readonly scope: Record<string, unknown>;
} {
  const scope: Record<string, unknown> = {
    Float32Array,
    Uint8Array,
    Int32Array,
    ArrayBuffer,
    DataView,
    Map,
    Set,
    Math,
    Number,
    String,
    Boolean,
    Object,
    Array,
    JSON,
    Date,
    Promise,
    Error,
    console,
    sampleRate: 48000,
    performance: { now: () => 0.0 },
    ...extraScope,
  };
  scope.globalThis = scope;
  scope.self = scope;
  const ctx = vm.createContext(scope);
  vm.runInContext(fs.readFileSync(path.join(COMPILED_DIR, 'telemetry_decoder.js'), 'utf8'), ctx);
  vm.runInContext(fs.readFileSync(path.join(COMPILED_DIR, 'tona_rust_worklet.js'), 'utf8'), ctx);
  vm.runInContext(fs.readFileSync(path.join(COMPILED_DIR, 'tonband.js'), 'utf8'), ctx);
  return {
    decoder: scope.TonaTelemetryDecoder as TelemetryDecoderApi,
    bridge: scope.TonbandBridge as TonbandBridgeApi,
    WorkletCtor: scope.TonaRustAudioWorkletProcessor as WorkletProcessorCtor,
    scope,
  };
}

describe('M41.1 metering, stop click detection, latency playhead sync, previewSample & scoped noteOff', () => {
  it('preserves > 0 dBFS per-track and master peaks up to 4.0 (+12 dBFS) in telemetry_decoder.ts', () => {
    const { decoder } = bootVm();
    expect(decoder.MAX_TRACK_PEAK_LINEAR).toBe(4.0);

    const f32 = new Float32Array(decoder.BINARY_TELEMETRY_F32_LEN);
    f32[decoder.TELEM_IDX_PEAK_L] = 1.45;
    f32[decoder.TELEM_IDX_PEAK_R] = 5.2;
    f32[decoder.TELEM_IDX_TRACK_METER_COUNT] = 3;
    f32[decoder.TELEM_OFFSET_TRACK_PEAKS] = 1.62;
    f32[decoder.TELEM_OFFSET_TRACK_PEAKS + 1] = 1.48;
    f32[decoder.TELEM_OFFSET_TRACK_PEAKS + decoder.TELEM_TRACK_PEAK_STRIDE] = 3.25;
    f32[decoder.TELEM_OFFSET_TRACK_PEAKS + decoder.TELEM_TRACK_PEAK_STRIDE + 1] = 4.85;
    f32[decoder.TELEM_OFFSET_TRACK_PEAKS + 2 * decoder.TELEM_TRACK_PEAK_STRIDE] = -0.5;
    f32[decoder.TELEM_OFFSET_TRACK_PEAKS + 2 * decoder.TELEM_TRACK_PEAK_STRIDE + 1] = Number.NaN;

    const manifest: TelemetryManifest = {
      track_ids: ['kick', 'bass', 'pad'],
      compressor_slots: [],
      mod_routes: [],
    };
    const decoded = decoder.decodeBinaryTelemetryF32(f32, true, manifest);
    expect(decoded.peak_l).toBeCloseTo(1.45, 5);
    expect(decoded.peak_r).toBeCloseTo(4.0, 5);
    expect(decoded.track_peaks.kick?.[0]).toBeCloseTo(1.62, 5);
    expect(decoded.track_peaks.kick?.[1]).toBeCloseTo(1.48, 5);
    expect(decoded.track_peaks.bass?.[0]).toBeCloseTo(3.25, 5);
    expect(decoded.track_peaks.bass?.[1]).toBeCloseTo(4.0, 5);
    expect(decoded.track_peaks.pad).toEqual([0.0, 0.0]);
  });

  it('keeps worklet click detector active across Stop/Pause transitions (detecting hard steps, passing 96-sample cosine fade)', () => {
    const runStopTransition = (useCosineStopRamp: boolean): { maxJump: number; clicks: number } => {
      let playing = false;
      let declickPos = 96;
      class ProbeRuntime {
        set_playing(p: boolean): void {
          if (!p && playing && useCosineStopRamp) declickPos = 0;
          playing = p;
        }
        set_bpm(): void {}
        set_node_parameter(): boolean {
          return true;
        }
        trigger_punch_in_fx(): void {}
        render_planar_block(left: Float32Array, right: Float32Array): number {
          for (let i = 0; i < left.length; i++) {
            let s = 0.0;
            if (playing) {
              s = 0.95;
            } else if (declickPos < 96) {
              s = 0.95 * 0.5 * (1.0 + Math.cos((Math.PI * declickPos) / 96.0));
              declickPos += 1;
            }
            left[i] = s;
            right[i] = s;
          }
          return left.length;
        }
        capture_telemetry_json(): string {
          return '{}';
        }
      }

      const { WorkletCtor } = bootVm({ WasmAudioRuntime: ProbeRuntime });
      const proc = new WorkletCtor();
      proc.port.onmessage?.({ data: { type: 'init_wasm', sampleRate: 48000 } });
      proc.port.onmessage?.({ data: { type: 'set_playing', playing: true, bpm: 120 } });
      const outL = new Float32Array(128);
      const outR = new Float32Array(128);
      proc.process([], [[outL, outR]]);
      expect(proc.hasPrevSample).toBe(true);

      // Stop playback: `hasPrevSample` must remain true so sample step across Stop is monitored!
      proc.port.onmessage?.({ data: { type: 'set_playing', playing: false, bpm: 120 } });
      expect(proc.hasPrevSample).toBe(true);
      proc.process([], [[outL, outR]]);
      return { maxJump: proc.maxSampleJump, clicks: proc.glitchClickCount };
    };

    const abrupt = runStopTransition(false);
    expect(abrupt.maxJump).toBeGreaterThanOrEqual(0.94);
    expect(abrupt.clicks).toBeGreaterThanOrEqual(1);

    const smooth = runStopTransition(true);
    expect(smooth.clicks).toBe(0);
    expect(smooth.maxJump).toBeLessThan(0.03);
  });

  it('subtracts AudioContext baseLatency + outputLatency from visual playhead with clean pre-wrap clamp and C0 loop wrapping', () => {
    const audioClock = { currentTime: 0.0, baseLatency: 0.01, outputLatency: 0.04, state: 'running' };
    const postedToWorklet: Record<string, unknown>[] = [];

    class FakeAudioContext {
      sampleRate = 48000;
      get state(): string {
        return audioClock.state;
      }
      get currentTime(): number {
        return audioClock.currentTime;
      }
      get baseLatency(): number {
        return audioClock.baseLatency;
      }
      get outputLatency(): number {
        return audioClock.outputLatency;
      }
      destination = {};
      resume(): Promise<void> {
        return Promise.resolve();
      }
      createBuffer(channels: number, length: number, sampleRate: number): {
        numberOfChannels: number;
        length: number;
        sampleRate: number;
        getChannelData: (ch: number) => Float32Array;
      } {
        const bufs = Array.from({ length: channels }, () => new Float32Array(length));
        return {
          numberOfChannels: channels,
          length,
          sampleRate,
          getChannelData: (ch: number) => bufs[ch] ?? bufs[0],
        };
      }
      createBufferSource(): {
        buffer: unknown;
        onended: (() => void) | null;
        connect: () => void;
        disconnect: () => void;
        start: () => void;
        stop: () => void;
      } {
        return { buffer: null, onended: null, connect: () => {}, disconnect: () => {}, start: () => {}, stop: () => {} };
      }
    }

    const { bridge, WorkletCtor } = bootVm({
      AudioContext: FakeAudioContext,
    });
    expect(WorkletCtor.resolveOutputLatencySec(audioClock as unknown)).toBeCloseTo(0.05, 6);

    // Capture messages posted into the worklet node via postWorkletCommand / setPlaying
    const origConnect = WorkletCtor.connectAudioNode;
    WorkletCtor.connectAudioNode = (
      ctx: unknown,
      _wasmP: unknown,
      _onTelem: unknown,
      onReady: (node: unknown, bytes: null, isFallback: boolean) => void,
    ) => {
      const fakePort = {
        onmessage: null,
        postMessage: (msg: Record<string, unknown>) => {
          postedToWorklet.push(msg);
        },
      };
      onReady({ context: ctx, port: fakePort, connect: () => {}, disconnect: () => {} }, null, false);
    };

    try {
      // 120 BPM = 2 beats/sec; 50 ms output latency = 0.10 beats.
      bridge.loadScript(`bpm: 120
meter: 4/4
song {
    loop 2..6
}
`);
      bridge.seekToBeat(0.0);
      bridge.setPlaying(true, 120.0);

      expect(postedToWorklet.some((m) => m.type === 'init_wasm' && Math.abs(Number(m.outputLatencySec) - 0.05) < 1e-6)).toBe(true);
      expect(postedToWorklet.some((m) => m.type === 'set_playing' && Math.abs(Number(m.outputLatencySec) - 0.05) < 1e-6)).toBe(true);

      // 1. Before first wrap at t = 0.02s (uncomp = 0.04 < 0.10 latencyBeats): clamps cleanly at 0.0 (never wraps to 19.94!)
      audioClock.currentTime = 0.02;
      expect(bridge.getCurrentBeat()).toBeCloseTo(0.0, 5);

      // 2. At t = 1.05s (uncomp = 2.10): visual beat is 2.10 - 0.10 = 2.00
      audioClock.currentTime = 1.05;
      expect(bridge.getCurrentBeat()).toBeCloseTo(2.0, 5);

      // 3. Entering loop [4.0, 20.0) on pass 1 (t = 2.02s -> uncomp = 4.04): speaker is still at 3.94 in intro!
      audioClock.currentTime = 2.02;
      expect(bridge.getCurrentBeat()).toBeCloseTo(3.94, 5);

      // 4. Crossing loop end 20.0 (t = 10.02s -> uncomp = 20.04): compensated = 19.94 inside [4.0, 20.0)
      audioClock.currentTime = 10.02;
      expect(bridge.getCurrentBeat()).toBeCloseTo(19.94, 5);

      // 5. Worklet telemetry arrives at t = 10.02s reporting wrapped currentBeat = 4.04:
      //    visual playhead MUST stay C0-continuous at 19.94 (4.0 + ((4.04 - 0.10 - 4.0) mod 16.0))!
      bridge.ingestWorkletMessage({ type: 'telemetry', currentBeat: 4.04, bpm: 120.0 });
      expect(bridge.getCurrentBeat()).toBeCloseTo(19.94, 5);

      // 6. 50 ms later (t = 10.07s -> uncomp = 4.14): visual playhead smoothly crosses into 4.04!
      audioClock.currentTime = 10.07;
      expect(bridge.getCurrentBeat()).toBeCloseTo(4.04, 5);
    } finally {
      WorkletCtor.connectAudioNode = origConnect;
    }
  });

  it('routes previewSample, track-scoped note_off_scoped, unscoped note_off, and resetLoudnessMeter cleanly from bridge through worklet to WASM', () => {
    const previewCalls: Array<{ name: string; dur: number }> = [];
    const sliceCalls: string[] = [];
    const paramCalls: string[] = [];
    const noteOffScopedCalls: Array<{ note: string; synth: string }> = [];
    const noteOffCalls: Array<{ note: string; target: string | undefined }> = [];
    let resetCalls = 0;

    class SpyWasmRuntime {
      set_playing(): void {}
      set_bpm(): void {}
      preview_sample(name: string, dur: number): boolean {
        previewCalls.push({ name, dur });
        return true;
      }
      play_sample_slice(name: string): boolean {
        sliceCalls.push(name);
        return true;
      }
      set_node_parameter(node: string, param: string): boolean {
        paramCalls.push(`${node}.${param}`);
        return true;
      }
      note_off_scoped(note: string, synth: string): boolean {
        noteOffScopedCalls.push({ note, synth });
        return true;
      }
      note_off(note: string, target?: string): boolean {
        noteOffCalls.push({ note, target });
        return true;
      }
      reset_loudness_meter(): void {
        resetCalls += 1;
      }
      trigger_punch_in_fx(): void {}
      render_planar_block(l: Float32Array, r: Float32Array): number {
        l.fill(0);
        r.fill(0);
        return l.length;
      }
      capture_telemetry_json(): string {
        return '{}';
      }
    }

    class MinimalAudioContext {
      sampleRate = 48000;
      state = 'running';
      currentTime = 0.0;
      destination = {};
      resume(): Promise<void> {
        return Promise.resolve();
      }
    }

    const { bridge, WorkletCtor } = bootVm({
      AudioContext: MinimalAudioContext,
      WasmAudioRuntime: SpyWasmRuntime,
    });
    const proc = new WorkletCtor();
    proc.port.onmessage?.({ data: { type: 'init_wasm', sampleRate: 48000 } });

    const origConnect = WorkletCtor.connectAudioNode;
    WorkletCtor.connectAudioNode = (
      ctx: unknown,
      _wasmP: unknown,
      _onTelem: unknown,
      onReady: (node: unknown, bytes: null, isFallback: boolean) => void,
    ) => {
      const port = {
        onmessage: null,
        postMessage: (msg: Record<string, unknown>) => {
          if (msg.type !== 'init_wasm') proc.port.onmessage?.({ data: msg });
        },
      };
      onReady({ context: ctx, port, connect: () => {}, disconnect: () => {} }, null, false);
    };

    try {
      bridge.previewSample('amen_break.wav', 2.25);
      bridge.previewSample('long_pad.wav', 15.0);
      expect(previewCalls).toEqual([
        { name: 'amen_break.wav', dur: 2.25 },
        { name: 'long_pad.wav', dur: 4.0 },
      ]);
      expect(sliceCalls).toEqual([]);
      expect(paramCalls).toEqual([]);

      bridge.noteOff('Eb4', 'lead');
      bridge.noteOff('C3');
      expect(noteOffScopedCalls).toEqual([{ note: 'Eb4', synth: 'lead' }]);
      expect(noteOffCalls).toEqual([{ note: 'C3', target: undefined }]);

      bridge.resetLoudnessMeter();
      expect(resetCalls).toBe(1);
      bridge.setNodeParameter('master', 'reset_loudness_meter', 1.0);
      expect(resetCalls).toBe(2);
      bridge.setNodeParameter('__tona_loudness__', 'reset_loudness_meter', 1.0);
      expect(resetCalls).toBe(3);
    } finally {
      WorkletCtor.connectAudioNode = origConnect;
    }
  });

  it('enforces line-count budgets (< 1,150 lines on tona_rust_worklet.ts and < 300 lines on compiled tonband.js)', () => {
    const workletLines = fs
      .readFileSync(path.join(REPO_ROOT, 'src', 'worker', 'tona_rust_worklet.ts'), 'utf8')
      .split('\n').length;
    // Trailing newline produces 1 extra empty split element; compare physical line count (`wc -l` <= 1149).
    expect(workletLines - 1).toBeLessThan(1150);

    const compiledAudioJsLines = fs
      .readFileSync(path.join(COMPILED_DIR, 'tonband.js'), 'utf8')
      .split('\n').length;
    expect(compiledAudioJsLines - 1).toBeLessThan(300);
  });
});
