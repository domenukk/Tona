import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { compileWorkerSources } from './test_support/compile_worker_sources';

const REPO_ROOT = path.resolve(__dirname, '..', '..');
const COMPILED_DIR = path.join(REPO_ROOT, 'target', 'vitest_m39_5_worker_compile');

interface TelemetryManifest {
  readonly track_ids: readonly string[];
  readonly compressor_slots: readonly {
    readonly slot_key: string;
    readonly track_id: string;
    readonly slot_index: number;
    readonly node_name: string;
  }[];
  readonly mod_routes: readonly {
    readonly source_id: string;
    readonly target_node: string;
    readonly target_track: string;
    readonly target_param: string;
    readonly depth: number;
  }[];
  readonly selected_eq_track?: string | null;
}

interface DecodedTelemetryFrame {
  readonly phase_correlation: number;
  readonly momentary_lufs: number;
  readonly short_term_lufs: number;
  readonly integrated_lufs: number;
  readonly track_peaks: Readonly<Record<string, readonly [number, number]>>;
  readonly compressor_gr_db: Readonly<Record<string, number>>;
  readonly active_modulations: readonly {
    readonly param_id: string;
    readonly modulator_name: string;
    readonly current_excursion: number;
  }[];
  readonly track_eq_spectrum_bins: readonly number[];
  readonly active_source_spans: readonly {
    readonly start_byte: number;
    readonly end_byte: number;
    readonly until_beat: number;
  }[];
}

interface TelemetryDecoderApi {
  readonly LEGACY_BINARY_TELEMETRY_F32_LEN: number;
  readonly BINARY_TELEMETRY_F32_LEN: number;
  readonly TELEM_IDX_CURRENT_BEAT: number;
  readonly TELEM_IDX_BPM: number;
  readonly TELEM_IDX_PEAK_L: number;
  readonly TELEM_IDX_PEAK_R: number;
  readonly TELEM_IDX_RMS: number;
  readonly TELEM_IDX_LOOP_LENGTH_BEATS: number;
  readonly TELEM_IDX_PHASE_CORRELATION: number;
  readonly TELEM_IDX_MOMENTARY_LUFS: number;
  readonly TELEM_IDX_SHORT_TERM_LUFS: number;
  readonly TELEM_IDX_INTEGRATED_LUFS: number;
  readonly TELEM_OFFSET_LEFT_SCOPE: number;
  readonly TELEM_OFFSET_RIGHT_SCOPE: number;
  readonly TELEM_IDX_TRACK_METER_COUNT: number;
  readonly TELEM_OFFSET_TRACK_PEAKS: number;
  readonly TELEM_TRACK_PEAK_STRIDE: number;
  readonly TELEM_IDX_COMP_GR_COUNT: number;
  readonly TELEM_OFFSET_COMP_GR: number;
  readonly TELEM_IDX_MOD_ARC_COUNT: number;
  readonly TELEM_OFFSET_MOD_ARCS: number;
  readonly TELEM_MOD_ARC_STRIDE: number;
  readonly TELEM_OFFSET_TRACK_EQ_SPECTRUM: number;
  readonly TELEM_IDX_ACTIVE_SPAN_COUNT: number;
  readonly TELEM_OFFSET_ACTIVE_SPANS: number;
  readonly TELEM_ACTIVE_SPAN_STRIDE: number;
  decodeBinaryTelemetryF32(
    f32: Float32Array,
    isRunning: boolean,
    manifest?: TelemetryManifest | null,
  ): DecodedTelemetryFrame;
  parseTelemetryManifest(raw: unknown): TelemetryManifest | null;
}

let decoder: TelemetryDecoderApi;

function loadCompiledTelemetryDecoder(): TelemetryDecoderApi {
  const scope: Record<string, unknown> = {
    Float32Array,
    Math,
    Number,
    String,
    Boolean,
    Object,
    Array,
    JSON,
    console,
  };
  scope.globalThis = scope;
  vm.runInContext(
    fs.readFileSync(path.join(COMPILED_DIR, 'telemetry_decoder.js'), 'utf8'),
    vm.createContext(scope),
  );
  return scope.TonaTelemetryDecoder as TelemetryDecoderApi;
}

beforeAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
  compileWorkerSources(REPO_ROOT, COMPILED_DIR);
  decoder = loadCompiledTelemetryDecoder();
});

afterAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
});

function buildSample768Telemetry(): { f32: Float32Array; manifest: TelemetryManifest } {
  const f32 = new Float32Array(decoder.BINARY_TELEMETRY_F32_LEN);
  f32[decoder.TELEM_IDX_CURRENT_BEAT] = 5.5;
  f32[decoder.TELEM_IDX_BPM] = 134.0;
  f32[decoder.TELEM_IDX_PEAK_L] = 0.82;
  f32[decoder.TELEM_IDX_PEAK_R] = 0.77;
  f32[decoder.TELEM_IDX_RMS] = 0.41;
  f32[decoder.TELEM_IDX_LOOP_LENGTH_BEATS] = 16.0;
  f32[decoder.TELEM_IDX_PHASE_CORRELATION] = -0.65;
  f32[decoder.TELEM_IDX_MOMENTARY_LUFS] = -11.4;
  f32[decoder.TELEM_IDX_SHORT_TERM_LUFS] = -12.8;
  f32[decoder.TELEM_IDX_INTEGRATED_LUFS] = -13.9;

  f32[decoder.TELEM_IDX_TRACK_METER_COUNT] = 3;
  f32[decoder.TELEM_OFFSET_TRACK_PEAKS] = 0.74;
  f32[decoder.TELEM_OFFSET_TRACK_PEAKS + 1] = 0.68;
  f32[decoder.TELEM_OFFSET_TRACK_PEAKS + decoder.TELEM_TRACK_PEAK_STRIDE] = 0.51;
  f32[decoder.TELEM_OFFSET_TRACK_PEAKS + decoder.TELEM_TRACK_PEAK_STRIDE + 1] = 0.49;
  f32[decoder.TELEM_OFFSET_TRACK_PEAKS + 2 * decoder.TELEM_TRACK_PEAK_STRIDE] = 0.33;
  f32[decoder.TELEM_OFFSET_TRACK_PEAKS + 2 * decoder.TELEM_TRACK_PEAK_STRIDE + 1] = 0.35;

  f32[decoder.TELEM_IDX_COMP_GR_COUNT] = 2;
  f32[decoder.TELEM_OFFSET_COMP_GR] = 5.25;
  f32[decoder.TELEM_OFFSET_COMP_GR + 1] = 1.75;

  f32[decoder.TELEM_IDX_MOD_ARC_COUNT] = 1;
  f32[decoder.TELEM_OFFSET_MOD_ARCS] = 0.45;
  f32[decoder.TELEM_OFFSET_MOD_ARCS + 1] = 0.72;
  f32[decoder.TELEM_OFFSET_MOD_ARCS + 2] = 0.4;
  f32[decoder.TELEM_OFFSET_MOD_ARCS + 3] = 0.27;

  for (let b = 0; b < 64; b++) {
    f32[decoder.TELEM_OFFSET_TRACK_EQ_SPECTRUM + b] = b === 20 ? 0.91 : 0.08;
  }

  f32[decoder.TELEM_IDX_ACTIVE_SPAN_COUNT] = 2;
  f32[decoder.TELEM_OFFSET_ACTIVE_SPANS] = 48;
  f32[decoder.TELEM_OFFSET_ACTIVE_SPANS + 1] = 56;
  f32[decoder.TELEM_OFFSET_ACTIVE_SPANS + 2] = 6.0;
  f32[decoder.TELEM_OFFSET_ACTIVE_SPANS + decoder.TELEM_ACTIVE_SPAN_STRIDE] = 82;
  f32[decoder.TELEM_OFFSET_ACTIVE_SPANS + decoder.TELEM_ACTIVE_SPAN_STRIDE + 1] = 90;
  f32[decoder.TELEM_OFFSET_ACTIVE_SPANS + decoder.TELEM_ACTIVE_SPAN_STRIDE + 2] = 6.5;

  const manifest: TelemetryManifest = {
    track_ids: ['lead', 'send_1', 'send_2'],
    compressor_slots: [
      { slot_key: 'lead_fx_1', track_id: 'lead', slot_index: 1, node_name: 'lead_compress_1' },
      { slot_key: 'master', track_id: 'master', slot_index: 0, node_name: 'master' },
    ],
    mod_routes: [
      { source_id: 'lfo_1', target_node: 'lead', target_track: 'lead', target_param: 'cutoff', depth: 0.4 },
    ],
    selected_eq_track: 'lead',
  };
  return { f32, manifest };
}

describe('M39.5 expanded 768-float binary telemetry protocol', () => {
  it('decodes per-track/return peaks, BS.1770-4 M/S/I LUFS, real phase correlation, GR, mod arcs, log EQ FFT, and active spans', () => {
    const { f32, manifest } = buildSample768Telemetry();
    const decoded = decoder.decodeBinaryTelemetryF32(f32, true, manifest);

    expect(decoded.phase_correlation).toBeCloseTo(-0.65, 4);
    expect(decoded.momentary_lufs).toBeCloseTo(-11.4, 3);
    expect(decoded.short_term_lufs).toBeCloseTo(-12.8, 3);
    expect(decoded.integrated_lufs).toBeCloseTo(-13.9, 3);

    expect(decoded.track_peaks.lead?.[0]).toBeCloseTo(0.74, 4);
    expect(decoded.track_peaks.lead?.[1]).toBeCloseTo(0.68, 4);
    expect(decoded.track_peaks.send_1?.[0]).toBeCloseTo(0.51, 4);
    expect(decoded.track_peaks.send_2?.[1]).toBeCloseTo(0.35, 4);

    expect(decoded.compressor_gr_db.lead_fx_1).toBeCloseTo(5.25, 4);
    expect(decoded.compressor_gr_db.lead_compress_1).toBeCloseTo(5.25, 4);
    expect(decoded.compressor_gr_db.master).toBeCloseTo(1.75, 4);

    expect(decoded.active_modulations).toHaveLength(1);
    expect(decoded.active_modulations[0]?.param_id).toBe('lead.cutoff');
    expect(decoded.active_modulations[0]?.modulator_name).toBe('lfo_1');
    expect(decoded.active_modulations[0]?.current_excursion).toBeCloseTo(0.27, 4);

    expect(decoded.track_eq_spectrum_bins).toHaveLength(64);
    expect(decoded.track_eq_spectrum_bins[20]).toBeCloseTo(0.91, 4);

    expect(decoded.active_source_spans).toEqual([
      { start_byte: 48, end_byte: 56, until_beat: 6.0 },
      { start_byte: 82, end_byte: 90, until_beat: 6.5 },
    ]);

    expect(decoder.parseTelemetryManifest(JSON.stringify(manifest))?.track_ids).toEqual(['lead', 'send_1', 'send_2']);
  });

  it('derives real phase correlation from stereo scope on legacy 460-float payloads instead of hardcoding 1.0', () => {
    const legacy = new Float32Array(decoder.LEGACY_BINARY_TELEMETRY_F32_LEN);
    for (let i = 0; i < 128; i++) {
      const s = Math.sin(i * 0.25) * 0.5;
      legacy[decoder.TELEM_OFFSET_LEFT_SCOPE + i] = s;
      legacy[decoder.TELEM_OFFSET_RIGHT_SCOPE + i] = -s;
    }
    const decoded = decoder.decodeBinaryTelemetryF32(legacy, true, null);
    expect(decoded.phase_correlation).toBeLessThan(-0.99);
  });

  it('streams 768-float binary telemetry via shared telemetry_decoder.js with 0 Float32Array allocations in process(), hydrates manifest JSON, and wires setSelectedTrack', () => {
    const wasmMemory = new WebAssembly.Memory({ initial: 2 });
    const LEFT_PTR = 1024;
    const RIGHT_PTR = 2048;
    const TELEM_PTR = 4096;
    const QUANTUM = 128;

    const linearLeft = new Float32Array(wasmMemory.buffer, LEFT_PTR, QUANTUM);
    const linearRight = new Float32Array(wasmMemory.buffer, RIGHT_PTR, QUANTUM);
    const linearTelem = new Float32Array(wasmMemory.buffer, TELEM_PTR, decoder.BINARY_TELEMETRY_F32_LEN);
    const { f32: sampleTelem, manifest } = buildSample768Telemetry();
    const manifestJson = JSON.stringify(manifest);

    let allocCount = 0;
    const CountingFloat32Array = new Proxy(Float32Array, {
      construct(target, args, newTarget) {
        allocCount += 1;
        return Reflect.construct(target, args, newTarget) as Float32Array;
      },
    });
    const selectedTrackCalls: string[] = [];

    class ExpandedWasmRuntime {
      set_playing(): void {}
      set_bpm(): void {}
      current_beat(): number { return 5.5; }
      pending_bar_swap_beat(): number { return -1.0; }
      planar_left_ptr(): number { return LEFT_PTR; }
      planar_right_ptr(): number { return RIGHT_PTR; }
      telemetry_f32_ptr(): number { return TELEM_PTR; }
      telemetry_f32_len(): number { return decoder.BINARY_TELEMETRY_F32_LEN; }
      telemetry_manifest_json(): string { return manifestJson; }
      set_selected_telemetry_track(name: string): boolean {
        selectedTrackCalls.push(name);
        return true;
      }
      render_planar_in_place(frames: number): number {
        const n = Math.min(frames, QUANTUM);
        linearLeft.fill(0.4);
        linearRight.fill(-0.4);
        return n;
      }
      capture_telemetry_in_place(): number {
        linearTelem.set(sampleTelem);
        return decoder.BINARY_TELEMETRY_F32_LEN;
      }
      render_planar_block(l: Float32Array, r: Float32Array): number { l.fill(0); r.fill(0); return l.length; }
      capture_telemetry_json(): string { return '{}'; }
      set_node_parameter(): boolean { return true; }
      trigger_punch_in_fx(): void {}
    }

    const scope: Record<string, unknown> = {
      Float32Array: CountingFloat32Array,
      Uint8Array, Int32Array, ArrayBuffer, DataView, Map, Set, Math, Number, String, Boolean, Object, JSON, Date, console,
      WebAssembly,
      WasmAudioRuntime: ExpandedWasmRuntime,
      tonband_wasm_bindgen: Object.assign(async () => ({ memory: wasmMemory }), {
        WasmAudioRuntime: ExpandedWasmRuntime,
        wasm_linear_memory: () => wasmMemory,
      }),
    };
    scope.globalThis = scope;
    scope.self = scope;
    const ctx = vm.createContext(scope);
    vm.runInContext(fs.readFileSync(path.join(COMPILED_DIR, 'telemetry_decoder.js'), 'utf8'), ctx);
    vm.runInContext(fs.readFileSync(path.join(COMPILED_DIR, 'tona_rust_worklet.js'), 'utf8'), ctx);
    vm.runInContext(fs.readFileSync(path.join(COMPILED_DIR, 'tonband.js'), 'utf8'), ctx);

    const workletCtor = scope.TonaRustAudioWorkletProcessor as {
      new (): {
        port: { postMessage: (m: Record<string, unknown>) => void; onmessage: ((ev: { data: unknown }) => void) | null };
        process: (i: Float32Array[][], o: Float32Array[][]) => boolean;
      };
    };
    const bridge = scope.TonbandBridge as {
      ingestWorkletMessage: (m: Record<string, unknown>) => void;
      setPlaying: (p: boolean, bpm: number) => void;
      setSelectedTrack: (trackName: string) => void;
      getLatestTelemetryJson: () => string | null;
    };

    const proc = new workletCtor();
    const emitted: Record<string, unknown>[] = [];
    proc.port.postMessage = (msg) => {
      emitted.push(msg);
      bridge.ingestWorkletMessage(msg);
    };

    proc.port.onmessage?.({ data: { type: 'init_wasm', sampleRate: 48000 } });
    expect(typeof bridge.setSelectedTrack).toBe('function');
    proc.port.onmessage?.({ data: { type: 'set_selected_track', trackName: 'lead' } });
    proc.port.onmessage?.({ data: { type: 'set_playing', playing: true, bpm: 134 } });
    expect(selectedTrackCalls).toEqual(['lead']);

    const outL = new Float32Array(QUANTUM);
    const outR = new Float32Array(QUANTUM);
    proc.process([], [[outL, outR]]);
    allocCount = 0;
    for (let q = 0; q < 200; q++) {
      proc.process([], [[outL, outR]]);
    }
    expect(allocCount).toBe(0);

    bridge.setPlaying(true, 134);
    const json = bridge.getLatestTelemetryJson();
    expect(json).not.toBeNull();
    const parsed = JSON.parse(json ?? '{}') as {
      phase_correlation: number;
      momentary_lufs: number;
      short_term_lufs: number;
      integrated_lufs: number;
      track_peaks: Record<string, [number, number]>;
      compressor_gr_db: Record<string, number>;
      active_modulations: { param_id: string; current_excursion: number }[];
      track_eq_spectrum_bins: number[];
      active_source_spans: { start_byte: number; end_byte: number }[];
    };
    expect(parsed.phase_correlation).toBeCloseTo(-0.65, 4);
    expect(parsed.momentary_lufs).toBeCloseTo(-11.4, 3);
    expect(parsed.short_term_lufs).toBeCloseTo(-12.8, 3);
    expect(parsed.integrated_lufs).toBeCloseTo(-13.9, 3);
    expect(parsed.track_peaks.lead?.[0]).toBeCloseTo(0.74, 4);
    expect(parsed.track_peaks.send_1?.[0]).toBeCloseTo(0.51, 4);
    expect(parsed.compressor_gr_db.lead_fx_1).toBeCloseTo(5.25, 4);
    expect(parsed.active_modulations[0]?.param_id).toBe('lead.cutoff');
    expect(parsed.track_eq_spectrum_bins[20]).toBeCloseTo(0.91, 4);
    expect(parsed.active_source_spans).toHaveLength(2);
    expect(decoder.TELEM_MOD_ARC_STRIDE).toBe(4);
  });
});
