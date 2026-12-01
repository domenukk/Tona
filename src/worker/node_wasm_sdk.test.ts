import vm from "node:vm";
import { describe, expect, it } from "vitest";

import initWasm, {
  WasmAudioEngine,
  WasmAudioRuntime,
  WasmModularGraph,
  encode_flac,
  encode_pcm_to_flac_wasm,
  encode_pcm_to_wav16_wasm,
  format_tona_script_fix_wasm,
  format_tona_script_wasm,
  get_tona_script_completions_json,
  initSync,
  list_available_modules_json,
  module_descriptor_json,
  render_tona_script_offline_flac_wasm,
  render_tona_script_offline_wav16_wasm,
  scrub_tona_value_in_source_wasm,
  validate_tona_script_json,
} from "../../examples/web_embedding/pkg/tonband_wasm.node.mjs";
import {
  BINARY_TELEMETRY_F32_LEN,
  PlanarRenderView,
  buildWorkletPolyfillDataUrl,
  encodeWavFloat32,
  encodeWavPcm16,
  installWorkletPolyfills,
  interleaveStereo,
} from "../../examples/web_embedding/pkg/worklet.mjs";

const SAMPLE_RATE_HZ = 48_000;
const WORKLET_QUANTUM_FRAMES = 128;
const BLOCK_FRAMES = 256;
const MAX_PLANAR_FRAMES = 4_096;
const EXPECTED_TELEMETRY_FLOATS = 768;
const WAV_HEADER_MIN_BYTES = 44;
const WAV_FORMAT_PCM = 1;
const WAV_FORMAT_IEEE_FLOAT = 3;
const FLAC_HEADER_MIN_BYTES = 42;
const MEMORY_GROW_PAGES = 4;

interface ValidationReportDto {
  readonly ok: boolean;
  readonly bpm: number;
  readonly node_count: number;
  readonly event_count: number;
  readonly diagnostics: readonly unknown[];
}

interface TrackSummaryDto {
  readonly name: string;
  readonly module_type: string;
  readonly is_generator: boolean;
  readonly is_return_bus: boolean;
  readonly muted: boolean;
  readonly soloed: boolean;
  readonly gain: number;
  readonly fx_count: number;
}

interface SectionSummaryDto {
  readonly index: number;
  readonly name: string;
  readonly start_beat: number;
  readonly duration_beats: number;
  readonly duration_bars: number;
  readonly time_scale: number;
  readonly active_tracks: readonly string[];
}

interface MacroSummaryDto {
  readonly name: string;
  readonly value: number;
  readonly targets: readonly {
    readonly target_node: string;
    readonly target_param: string;
    readonly min_value: number;
    readonly max_value: number;
    readonly scaling: string;
  }[];
}

interface CompletionItemDto {
  readonly label: string;
  readonly kind: string;
  readonly detail: string | null;
}

interface DecodedWav {
  readonly audioFormat: number;
  readonly sampleRateHz: number;
  readonly channels: number;
  readonly bitsPerSample: number;
  readonly frames: number;
  readonly factFrames: number | null;
  readonly maxAbsSample: number;
  readonly samples: Float32Array;
}

function decodeRiffWav(bytes: Uint8Array): DecodedWav {
  expect(bytes.byteLength).toBeGreaterThanOrEqual(WAV_HEADER_MIN_BYTES);
  expect(Buffer.from(bytes.subarray(0, 4)).toString("ascii")).toBe("RIFF");
  expect(Buffer.from(bytes.subarray(8, 12)).toString("ascii")).toBe("WAVE");

  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const riffBodyBytes = view.getUint32(4, true);
  expect(riffBodyBytes + 8).toBe(bytes.byteLength);

  const audioFormat = view.getUint16(20, true);
  const channels = view.getUint16(22, true);
  const sampleRateHz = view.getUint32(24, true);
  const bitsPerSample = view.getUint16(34, true);
  let factFrames: number | null = null;

  let offset = 36;
  while (offset + 8 <= bytes.byteLength) {
    const chunkId = Buffer.from(bytes.subarray(offset, offset + 4)).toString(
      "ascii",
    );
    const chunkSize = view.getUint32(offset + 4, true);
    const dataStart = offset + 8;
    const dataEnd = Math.min(bytes.byteLength, dataStart + chunkSize);

    if (chunkId === "fact" && chunkSize >= 4) {
      factFrames = view.getUint32(dataStart, true);
    } else if (chunkId === "data") {
      const bytesPerSample = bitsPerSample / 8;
      const sampleCount = Math.floor((dataEnd - dataStart) / bytesPerSample);
      const samples = new Float32Array(sampleCount);
      let maxAbs = 0;
      for (let i = 0; i < sampleCount; i += 1) {
        const val =
          audioFormat === WAV_FORMAT_IEEE_FLOAT
            ? view.getFloat32(dataStart + i * 4, true)
            : view.getInt16(dataStart + i * 2, true) / 32768.0;
        expect(Number.isFinite(val)).toBe(true);
        samples[i] = val;
        const absVal = Math.abs(val);
        if (absVal > maxAbs) {
          maxAbs = absVal;
        }
      }
      return {
        audioFormat,
        sampleRateHz,
        channels,
        bitsPerSample,
        frames: Math.floor(sampleCount / channels),
        factFrames,
        maxAbsSample: maxAbs,
        samples,
      };
    }
    offset += 8 + chunkSize + (chunkSize % 2);
  }
  throw new Error("Missing data chunk in WAV payload");
}

function assertFlacStreamInfo(
  flacBytes: Uint8Array,
  expectedSampleRateHz: number,
  expectedChannels: number,
  expectedBitsPerSample: number,
  expectedFrames: number,
): void {
  expect(flacBytes.byteLength).toBeGreaterThan(FLAC_HEADER_MIN_BYTES);
  expect(Buffer.from(flacBytes.subarray(0, 4)).toString("ascii")).toBe("fLaC");
  expect((flacBytes[4] ?? 0xff) & 0x7f).toBe(0);

  const view = new DataView(
    flacBytes.buffer,
    flacBytes.byteOffset,
    flacBytes.byteLength,
  );
  const hi = BigInt(view.getUint32(18, false));
  const lo = BigInt(view.getUint32(22, false));
  const packed = (hi << 32n) | lo;

  expect(Number(packed >> 44n)).toBe(expectedSampleRateHz);
  expect(Number((packed >> 41n) & 0x07n) + 1).toBe(expectedChannels);
  expect(Number((packed >> 36n) & 0x1fn) + 1).toBe(expectedBitsPerSample);
  expect(Number(packed & 0x000f_ffff_ffffn)).toBe(expectedFrames);
}

describe("tonband + tonband/worklet SDK & npm package", () => {
  it("supports WasmModularGraph, WasmAudioRuntime introspection, live macros, completions, and WAV/FLAC export", async () => {
    const wasmA = await initWasm();
    const wasmB = await initWasm();
    expect(wasmA).toBe(wasmB);
    expect(wasmA.memory).toBeInstanceOf(WebAssembly.Memory);
    expect(typeof initSync).toBe("function");
    expect(typeof WasmAudioEngine).toBe("function");
    expect(BINARY_TELEMETRY_F32_LEN).toBe(EXPECTED_TELEMETRY_FLOATS);

    const modules = JSON.parse(list_available_modules_json()) as readonly {
      readonly name: string;
    }[];
    expect(modules.length).toBeGreaterThan(40);
    const filterDesc = JSON.parse(module_descriptor_json("ZdfFilter")) as {
      readonly name: string;
      readonly snake_name: string;
    };
    expect(filterDesc.name).toBe("ZdfFilter");
    expect(filterDesc.snake_name).toBe("zdf_filter");

    // 1. WasmModularGraph synthesis + PlanarRenderView
    const graph = new WasmModularGraph(SAMPLE_RATE_HZ);
    try {
      expect(graph.max_planar_frames()).toBe(MAX_PLANAR_FRAMES);
      expect(graph.spawn_node(1, "PolySynth")).toBe(true);
      expect(graph.spawn_node(2, "ZdfFilter")).toBe(true);
      expect(graph.spawn_node(3, "MasterBus")).toBe(true);
      expect(graph.connect_nodes(1, "out", 2, "in")).toBe(true);
      expect(graph.connect_nodes(2, "out", 3, "in")).toBe(true);
      expect(graph.set_master_output(3)).toBe(true);

      const cutoffIdx = graph.resolve_param_index(2, "cutoff");
      expect(cutoffIdx).toBeGreaterThanOrEqual(0);
      expect(graph.set_node_parameter_fast(2, cutoffIdx, 2_400)).toBe(true);
      expect(graph.note_on(1, 0, 60, 0.82, 0)).toBe(true);

      const view = new PlanarRenderView(graph, wasmA.memory);
      expect(view.maxPlanarFrames).toBe(MAX_PLANAR_FRAMES);

      // Verify zero-object-allocation reuse across steady-state 128-frame worklet quanta
      const q1 = view.renderQuantum(WORKLET_QUANTUM_FRAMES);
      const q1Left = q1.left;
      const q1Right = q1.right;
      const q2 = view.renderQuantum(WORKLET_QUANTUM_FRAMES);
      expect(q2).toBe(q1);
      expect(q2.left).toBe(q1Left);
      expect(q2.right).toBe(q1Right);
      expect(q2.frames).toBe(WORKLET_QUANTUM_FRAMES);

      // Verify auto-chunking when rendering > max_planar_frames() (4096)
      const largeFrames = MAX_PLANAR_FRAMES + 512;
      const leftOut = new Float32Array(largeFrames);
      const rightOut = new Float32Array(largeFrames);
      expect(view.renderInto(leftOut, rightOut)).toBe(largeFrames);
      expect(graph.peak_left()).toBeGreaterThan(0.02);

      const wav = encode_pcm_to_wav16_wasm(leftOut, rightOut, SAMPLE_RATE_HZ);
      const decoded = decodeRiffWav(wav);
      expect(decoded.audioFormat).toBe(WAV_FORMAT_PCM);
      expect(decoded.sampleRateHz).toBe(SAMPLE_RATE_HZ);
      expect(decoded.frames).toBe(largeFrames);
      expect(decoded.maxAbsSample).toBeGreaterThan(0.02);
    } finally {
      graph.free();
    }

    // 2. Tona compiler, completions, song introspection, live macros, chunked interleaved, WAV & FLAC
    const rawScript = [
      "bpm: 126",
      "bass = PolySynth(waveform: #saw, cutoff: 260hz, res: 0.20)",
      "lead = PolySynth(waveform: #saw, cutoff: 1400hz, res: 0.30)",
      "    .reverb(0.20, decay: 0.50)",
      "macro energy = 0.25 { lead.cutoff: 400hz..6.5khz, bass.cutoff: 180hz..1.4khz }",
      "#explore 2bars { bass [C2:8]  lead [C4 Eb4 G4 Bb4  G4 Eb4 C4 G3] }",
      "#combat 2bars { bass [C2 C2 Eb2 G2  F2 Eb2 D2 G1]  lead [C5 Bb4 G4 Eb4  F4 G4 Bb4 C5] }",
      "song { #explore  #combat }",
      "",
    ].join("\n");
    const fixedScript = format_tona_script_fix_wasm(rawScript);
    const formatted = format_tona_script_wasm(fixedScript);
    const cutoffToken = "1.4khz";
    const startByte = formatted.indexOf(cutoffToken);
    expect(startByte).toBeGreaterThan(0);
    const scrubbed = scrub_tona_value_in_source_wasm(
      formatted,
      startByte,
      startByte + cutoffToken.length,
      "2.2khz",
    );
    expect(scrubbed).toContain("2.2khz");

    const validation = JSON.parse(
      validate_tona_script_json(scrubbed),
    ) as ValidationReportDto;
    expect(validation.ok).toBe(true);
    expect(validation.bpm).toBe(126);
    expect(validation.diagnostics.length).toBe(0);

    const draft = "pad = ";
    const completions = JSON.parse(
      get_tona_script_completions_json(draft, draft.length),
    ) as readonly CompletionItemDto[];
    expect(completions.some((c) => c.label === "PolySynth")).toBe(true);

    const runtime = new WasmAudioRuntime(SAMPLE_RATE_HZ);
    try {
      expect(runtime.max_planar_frames()).toBe(MAX_PLANAR_FRAMES);
      expect(runtime.render_interleaved_block(0).length).toBe(0);

      const loadSummary = JSON.parse(
        runtime.load_script_quantized(scrubbed, 0),
      ) as {
        readonly ok: boolean;
      };
      expect(loadSummary.ok).toBe(true);

      const tracks = JSON.parse(
        runtime.list_tracks_json(),
      ) as readonly TrackSummaryDto[];
      expect(tracks.map((t) => t.name)).toContain("lead");
      expect(tracks.map((t) => t.name)).toContain("bass");
      expect(
        tracks.find((t) => t.name === "lead")?.fx_count,
      ).toBeGreaterThanOrEqual(1);

      const sections = JSON.parse(
        runtime.list_sections_json(),
      ) as readonly SectionSummaryDto[];
      expect(sections.map((s) => s.name)).toEqual(["explore", "combat"]);
      expect(sections[0]?.duration_bars).toBeCloseTo(2.0, 5);
      expect(sections[1]?.start_beat).toBeCloseTo(8.0, 5);

      const macros = JSON.parse(
        runtime.list_macros_json(),
      ) as readonly MacroSummaryDto[];
      expect(macros.length).toBe(1);
      expect(macros[0]?.name).toBe("energy");
      expect(macros[0]?.value).toBeCloseTo(0.25, 4);
      expect(macros[0]?.targets.length).toBe(2);

      expect(runtime.set_macro_value("energy", 0.9)).toBe(true);
      expect(runtime.get_macro_value("energy")).toBeCloseTo(0.9, 5);
      expect(runtime.set_macro_value("nonexistent", 0.5)).toBe(false);
      expect(runtime.get_macro_value("nonexistent")).toBeUndefined();

      // Ergonomic one-call chunked interleaved rendering (> 4096 frames)
      const chunkFrames = MAX_PLANAR_FRAMES + BLOCK_FRAMES;
      const interleaved = runtime.render_interleaved_block(chunkFrames);
      expect(interleaved.length).toBe(chunkFrames * 2);
      expect(runtime.capture_telemetry_in_place()).toBe(
        EXPECTED_TELEMETRY_FLOATS,
      );

      const rtLeft = new Float32Array(BLOCK_FRAMES * 4);
      const rtRight = new Float32Array(BLOCK_FRAMES * 4);
      const rtView = new PlanarRenderView(runtime, wasmA.memory);
      expect(rtView.renderInto(rtLeft, rtRight)).toBe(rtLeft.length);

      const flacA = encode_flac(rtLeft, rtRight, SAMPLE_RATE_HZ, 16);
      const flacB = encode_pcm_to_flac_wasm(
        rtLeft,
        rtRight,
        SAMPLE_RATE_HZ,
        16,
      );
      assertFlacStreamInfo(flacA, SAMPLE_RATE_HZ, 2, 16, rtLeft.length);
      expect(flacB.byteLength).toBe(flacA.byteLength);

      const offlineWav = render_tona_script_offline_wav16_wasm(
        scrubbed,
        0.5,
        SAMPLE_RATE_HZ,
      );
      const decodedWav = decodeRiffWav(offlineWav);
      expect(decodedWav.frames).toBe(SAMPLE_RATE_HZ / 2);
      expect(decodedWav.maxAbsSample).toBeGreaterThan(0.02);

      const offlineFlac = render_tona_script_offline_flac_wasm(
        scrubbed,
        0.5,
        SAMPLE_RATE_HZ,
      );
      assertFlacStreamInfo(
        offlineFlac,
        SAMPLE_RATE_HZ,
        2,
        16,
        SAMPLE_RATE_HZ / 2,
      );
    } finally {
      runtime.free();
    }
  });

  it("survives real WebAssembly.Memory.grow(4) mid-stream without detached ArrayBuffer errors", async () => {
    const wasm = await initWasm();
    const graph = new WasmModularGraph(SAMPLE_RATE_HZ);
    const runtime = new WasmAudioRuntime(SAMPLE_RATE_HZ);
    try {
      graph.spawn_node(1, "PolySynth");
      graph.set_master_output(1);
      graph.note_on(1, 0, 64, 0.85, 0);

      runtime.load_script_quantized(
        "bpm: 120\nlead = PolySynth(waveform: #saw, attack: 0.002, sustain: 0.9)\n#a 2bars { lead [C4:1bar C4:1bar] }\nsong { #a }\n",
        0,
      );

      const graphView = new PlanarRenderView(graph, wasm.memory);
      const rtView = new PlanarRenderView(runtime, wasm.memory);
      const left = new Float32Array(WORKLET_QUANTUM_FRAMES);
      const right = new Float32Array(WORKLET_QUANTUM_FRAMES);
      const POST_GROW_FRAMES = 1_024;
      const interleaved = new Float32Array(POST_GROW_FRAMES * 2);

      // Warm cached Float32Array views before growing memory
      expect(graphView.renderInto(left, right)).toBe(WORKLET_QUANTUM_FRAMES);
      expect(rtView.renderQuantum(WORKLET_QUANTUM_FRAMES).frames).toBe(
        WORKLET_QUANTUM_FRAMES,
      );

      const preGrowBuffer = wasm.memory.buffer;
      const oldPages = wasm.memory.grow(MEMORY_GROW_PAGES);
      expect(oldPages).toBeGreaterThan(0);
      expect(preGrowBuffer.byteLength).toBe(0);
      expect(wasm.memory.buffer).not.toBe(preGrowBuffer);

      // Immediately render after memory.grow — must rebind views cleanly with zero TypeError
      expect(graphView.renderInto(left, right)).toBe(WORKLET_QUANTUM_FRAMES);
      let graphPeak = 0;
      for (let i = 0; i < left.length; i += 1) {
        const l = left[i] ?? Number.NaN;
        const r = right[i] ?? Number.NaN;
        expect(Number.isFinite(l) && Number.isFinite(r)).toBe(true);
        graphPeak = Math.max(graphPeak, Math.abs(l), Math.abs(r));
      }
      expect(graphPeak).toBeGreaterThan(0.02);

      expect(rtView.renderInterleavedInto(interleaved)).toBe(POST_GROW_FRAMES);
      let rtPeak = 0;
      for (let i = 0; i < interleaved.length; i += 1) {
        const s = interleaved[i] ?? Number.NaN;
        expect(Number.isFinite(s)).toBe(true);
        rtPeak = Math.max(rtPeak, Math.abs(s));
      }
      expect(rtPeak).toBeGreaterThan(0.02);
    } finally {
      graph.free();
      runtime.free();
    }
  });

  it("validates encodeWavPcm16, encodeWavFloat32, and AudioWorkletGlobalScope UTF-8 + PRNG polyfills", async () => {
    // 1. WAV PCM16 + Float32 round-trip and NaN/Infinity clamping
    const stereoInput = interleaveStereo(
      new Float32Array([
        0.0,
        0.5,
        -0.5,
        2.5,
        Number.NaN,
        Number.POSITIVE_INFINITY,
      ]),
      new Float32Array([
        0.25,
        -0.25,
        1.0,
        -2.5,
        Number.NEGATIVE_INFINITY,
        -0.75,
      ]),
    );
    const wav16 = decodeRiffWav(encodeWavPcm16(stereoInput, SAMPLE_RATE_HZ));
    expect(wav16.audioFormat).toBe(WAV_FORMAT_PCM);
    expect(wav16.bitsPerSample).toBe(16);
    expect(wav16.channels).toBe(2);
    expect(wav16.frames).toBe(6);
    expect(wav16.samples[6]).toBeCloseTo(1.0, 3);
    expect(wav16.samples[7]).toBeCloseTo(-1.0, 3);
    expect(wav16.samples[8]).toBe(0);
    expect(wav16.samples[9]).toBeCloseTo(-1.0, 3);
    expect(wav16.samples[10]).toBeCloseTo(1.0, 3);

    const wavF32 = decodeRiffWav(encodeWavFloat32(stereoInput, SAMPLE_RATE_HZ));
    expect(wavF32.audioFormat).toBe(WAV_FORMAT_IEEE_FLOAT);
    expect(wavF32.bitsPerSample).toBe(32);
    expect(wavF32.channels).toBe(2);
    expect(wavF32.frames).toBe(6);
    expect(wavF32.factFrames).toBe(6);
    expect(wavF32.samples[2]).toBeCloseTo(0.5, 6);
    expect(wavF32.samples[3]).toBeCloseTo(-0.25, 6);
    expect(wavF32.samples[8]).toBe(0);
    expect(wavF32.samples[9]).toBe(-1);
    expect(wavF32.samples[10]).toBe(1);

    // Mono WAV support + strict input rejection
    const monoWav = decodeRiffWav(
      encodeWavPcm16(new Float32Array([0.25, -0.25]), 44_100, 1),
    );
    expect(monoWav.channels).toBe(1);
    expect(monoWav.sampleRateHz).toBe(44_100);
    expect(monoWav.frames).toBe(2);

    expect(() => encodeWavPcm16(new Float32Array(4), 0)).toThrow(RangeError);
    expect(() => encodeWavPcm16(new Float32Array(4), Number.NaN)).toThrow(
      RangeError,
    );
    expect(() => encodeWavFloat32(new Float32Array(4), 48_000, 0)).toThrow(
      RangeError,
    );
    expect(() => encodeWavFloat32(new Float32Array(3), 48_000, 2)).toThrow(
      RangeError,
    );
    expect(() => buildWorkletPolyfillDataUrl([Number.NaN, 1])).toThrow(
      RangeError,
    );

    // 2. Execute polyfill inside an isolated worklet-like scope with TextDecoder/TextEncoder/crypto missing
    const loadedUrls: string[] = [];
    await installWorkletPolyfills(
      {
        audioWorklet: {
          async addModule(moduleUrl: string): Promise<void> {
            loadedUrls.push(moduleUrl);
          },
        },
      },
      [0x1234_5678, 0x9abc_def0],
    );
    expect(loadedUrls.length).toBe(1);
    const dataUrl = loadedUrls[0] ?? "";
    const prefix = "data:text/javascript;charset=utf-8,";
    expect(dataUrl.startsWith(prefix)).toBe(true);
    const polyfillSource = decodeURIComponent(dataUrl.slice(prefix.length));

    interface PolyfillProbeResult {
      readonly roundTrip: string;
      readonly partialRead: number;
      readonly partialWritten: number;
      readonly fatalThrew: boolean;
      readonly quotaThrew: boolean;
      readonly rngHex: string;
    }

    const runPolyfillProbe = (): PolyfillProbeResult => {
      const sandbox: Record<string, unknown> = {
        Uint8Array,
        Uint32Array,
        ArrayBuffer,
        BigInt,
        TypeError,
        Error,
        Boolean,
        Number,
        String,
      };
      sandbox.globalThis = sandbox;
      vm.runInNewContext(polyfillSource, sandbox);
      return vm.runInNewContext(
        `(() => {
          const enc = new globalThis.TextEncoder();
          const dec = new globalThis.TextDecoder('utf-8', { fatal: true });
          const sample = 'C♯4 → E♭5 ♪ 𝄞 🎹';
          const bytes = enc.encode(sample);
          const roundTrip = dec.decode(bytes);
          const tiny = new Uint8Array(5);
          const partial = enc.encodeInto('🎹A', tiny);
          let fatalThrew = false;
          try { dec.decode(new Uint8Array([0xed, 0xa0, 0x80])); } catch { fatalThrew = true; }
          let quotaThrew = false;
          try { globalThis.crypto.getRandomValues(new Uint8Array(65537)); } catch { quotaThrew = true; }
          const rand = new Uint8Array(16);
          globalThis.crypto.getRandomValues(rand);
          const rngHex = Array.from(rand, (b) => b.toString(16).padStart(2, '0')).join('');
          return { roundTrip, partialRead: partial.read, partialWritten: partial.written, fatalThrew, quotaThrew, rngHex };
        })()`,
        sandbox,
      ) as PolyfillProbeResult;
    };

    const probeA = runPolyfillProbe();
    const probeB = runPolyfillProbe();
    expect(probeA.roundTrip).toBe("C♯4 → E♭5 ♪ 𝄞 🎹");
    expect(probeA.partialRead).toBe(3);
    expect(probeA.partialWritten).toBe(5);
    expect(probeA.fatalThrew).toBe(true);
    expect(probeA.quotaThrew).toBe(true);
    expect(probeA.rngHex).toHaveLength(32);
    expect(probeA.rngHex).not.toBe("0".repeat(32));
    expect(probeA.rngHex).toBe(probeB.rngHex);
  });

  it("guards PlanarRenderView against zero-frame restores, repeated OOB/unaligned pointers, >2 GiB unsigned offsets, and odd interleaved buffers", () => {
    const BYTES_PER_F32 = 4;
    const SENTINEL = 42.5;
    const rawBuffer = new ArrayBuffer(
      WORKLET_QUANTUM_FRAMES * BYTES_PER_F32 * 4,
    );
    const validLeftPtr = 0;
    const validRightPtr = WORKLET_QUANTUM_FRAMES * BYTES_PER_F32;

    let leftPtr = validLeftPtr;
    let rightPtr = validRightPtr;
    let renderedOverride: number | null = null;
    let renderTick = 0;

    const source = {
      render_planar_in_place(frames: number): number {
        if (renderedOverride !== null) {
          return renderedOverride;
        }
        renderTick += 1;
        const lView = new Float32Array(rawBuffer, validLeftPtr, frames);
        const rView = new Float32Array(rawBuffer, validRightPtr, frames);
        lView.fill(0.25 * renderTick);
        rView.fill(-0.25 * renderTick);
        return frames;
      },
      planar_left_ptr(): number {
        return leftPtr;
      },
      planar_right_ptr(): number {
        return rightPtr;
      },
      max_planar_frames(): number {
        return MAX_PLANAR_FRAMES;
      },
    };

    const view = new PlanarRenderView(source, { buffer: rawBuffer });

    // 1. renderQuantum(128) -> renderQuantum(0) -> renderQuantum(128) restores cached live views
    const q1 = view.renderQuantum(WORKLET_QUANTUM_FRAMES);
    const initialLeftView = q1.left;
    const initialRightView = q1.right;
    expect(q1.frames).toBe(WORKLET_QUANTUM_FRAMES);
    expect(q1.left.length).toBe(WORKLET_QUANTUM_FRAMES);
    expect(q1.left[0]).toBeCloseTo(0.25, 6);
    expect(q1.right[0]).toBeCloseTo(-0.25, 6);

    const qZero = view.renderQuantum(0);
    expect(qZero.frames).toBe(0);
    expect(qZero.left.length).toBe(0);
    expect(qZero.right.length).toBe(0);

    const qRestored = view.renderQuantum(WORKLET_QUANTUM_FRAMES);
    expect(qRestored.frames).toBe(WORKLET_QUANTUM_FRAMES);
    expect(qRestored.left).toBe(initialLeftView);
    expect(qRestored.right).toBe(initialRightView);
    expect(qRestored.left[0]).toBeCloseTo(0.5, 6);
    expect(qRestored.right[0]).toBeCloseTo(-0.5, 6);

    // Source returning 0 mid-stream also restores cleanly on the next 128-frame quantum
    renderedOverride = 0;
    expect(view.renderQuantum(WORKLET_QUANTUM_FRAMES).frames).toBe(0);
    renderedOverride = null;
    const qAfterSourceZero = view.renderQuantum(WORKLET_QUANTUM_FRAMES);
    expect(qAfterSourceZero.frames).toBe(WORKLET_QUANTUM_FRAMES);
    expect(qAfterSourceZero.left).toBe(initialLeftView);
    expect(qAfterSourceZero.left[0]).toBeCloseTo(0.75, 6);

    // 2. Invalid rendered frame counts (negative, fractional, NaN, > requested) throw RangeError
    for (const badRendered of [
      -1,
      1.5,
      Number.NaN,
      WORKLET_QUANTUM_FRAMES + 1,
    ]) {
      renderedOverride = badRendered;
      expect(() => view.renderQuantum(WORKLET_QUANTUM_FRAMES)).toThrow(
        RangeError,
      );
    }
    renderedOverride = null;

    // 3. Repeated OOB and unaligned pointers throw RangeError on EVERY call (never mask with stale view)
    leftPtr =
      rawBuffer.byteLength - (WORKLET_QUANTUM_FRAMES - 1) * BYTES_PER_F32;
    expect(() => view.renderQuantum(WORKLET_QUANTUM_FRAMES)).toThrow(
      RangeError,
    );
    expect(() => view.renderQuantum(WORKLET_QUANTUM_FRAMES)).toThrow(
      RangeError,
    );
    leftPtr = validLeftPtr;

    rightPtr = rawBuffer.byteLength - 4;
    expect(() => view.renderQuantum(WORKLET_QUANTUM_FRAMES)).toThrow(
      RangeError,
    );
    expect(() => view.renderQuantum(WORKLET_QUANTUM_FRAMES)).toThrow(
      RangeError,
    );

    rightPtr = validRightPtr + 2; // 2-byte unaligned
    expect(() => view.renderQuantum(WORKLET_QUANTUM_FRAMES)).toThrow(
      RangeError,
    );
    expect(() => view.renderQuantum(WORKLET_QUANTUM_FRAMES)).toThrow(
      RangeError,
    );
    rightPtr = validRightPtr;

    // Valid call immediately recovers with intact reused views
    const qRecovered = view.renderQuantum(WORKLET_QUANTUM_FRAMES);
    expect(qRecovered.frames).toBe(WORKLET_QUANTUM_FRAMES);
    expect(qRecovered.left).toBe(initialLeftView);
    expect(qRecovered.right).toBe(initialRightView);

    // 4. Signed negative i32 pointers (> 2 GiB linear memory offsets) coerce via `>>> 0`
    const TWO_GIB_LEFT_OFFSET = 0x8000_0000;
    const TWO_GIB_RIGHT_OFFSET =
      TWO_GIB_LEFT_OFFSET + WORKLET_QUANTUM_FRAMES * BYTES_PER_F32;
    const SIGNED_I32_LEFT = TWO_GIB_LEFT_OFFSET | 0; // -2147483648
    const SIGNED_I32_RIGHT = TWO_GIB_RIGHT_OFFSET | 0; // -2147483136
    expect(SIGNED_I32_LEFT).toBeLessThan(0);
    expect(SIGNED_I32_RIGHT).toBeLessThan(0);

    // Against small memory, negative i32 wraps to >2 GiB unsigned and throws RangeError twice
    leftPtr = SIGNED_I32_LEFT;
    rightPtr = SIGNED_I32_RIGHT;
    expect(() => view.renderQuantum(WORKLET_QUANTUM_FRAMES)).toThrow(
      RangeError,
    );
    expect(() => view.renderQuantum(WORKLET_QUANTUM_FRAMES)).toThrow(
      RangeError,
    );
    leftPtr = validLeftPtr;
    rightPtr = validRightPtr;

    // Against a >2 GiB buffer, `>>> 0` passes unsigned >= 2 GiB byte offsets to Float32Array
    const FOUR_GIB_BYTES = 0x1_0000_0000;
    const observedOffsets: number[] = [];
    const OriginalFloat32Array = globalThis.Float32Array;
    const mockedHighMem = {
      byteLength: FOUR_GIB_BYTES,
    } as unknown as ArrayBufferLike;
    const highLeftBacking = new OriginalFloat32Array(
      WORKLET_QUANTUM_FRAMES,
    ).fill(0.625);
    const highRightBacking = new OriginalFloat32Array(
      WORKLET_QUANTUM_FRAMES,
    ).fill(-0.375);
    const Float32Proxy = new Proxy(OriginalFloat32Array, {
      construct(target, args: unknown[]) {
        if (args[0] === mockedHighMem) {
          const byteOffset = Number(args[1]);
          const length = Number(args[2]);
          observedOffsets.push(byteOffset);
          expect(length).toBe(WORKLET_QUANTUM_FRAMES);
          return byteOffset === TWO_GIB_LEFT_OFFSET
            ? highLeftBacking
            : highRightBacking;
        }
        return Reflect.construct(target, args) as Float32Array;
      },
    });
    globalThis.Float32Array = Float32Proxy;
    try {
      const highView = new PlanarRenderView(
        {
          render_planar_in_place: (frames: number) => frames,
          planar_left_ptr: () => SIGNED_I32_LEFT,
          planar_right_ptr: () => SIGNED_I32_RIGHT,
          max_planar_frames: () => MAX_PLANAR_FRAMES,
        },
        { buffer: mockedHighMem },
      );
      const qHigh = highView.renderQuantum(WORKLET_QUANTUM_FRAMES);
      expect(observedOffsets).toEqual([
        TWO_GIB_LEFT_OFFSET,
        TWO_GIB_RIGHT_OFFSET,
      ]);
      expect(qHigh.frames).toBe(WORKLET_QUANTUM_FRAMES);
      expect(qHigh.left[0]).toBeCloseTo(0.625, 6);
      expect(qHigh.right[0]).toBeCloseTo(-0.375, 6);

      // OOB near 4 GiB boundary (4 GiB - 64 bytes with 128 frames) still throws RangeError cleanly
      const near4GiBOob = (FOUR_GIB_BYTES - 64) | 0; // -64 signed i32 -> 0xffff_ffc0 unsigned
      const oob4GiBView = new PlanarRenderView(
        {
          render_planar_in_place: (frames: number) => frames,
          planar_left_ptr: () => near4GiBOob,
          planar_right_ptr: () => SIGNED_I32_RIGHT,
          max_planar_frames: () => MAX_PLANAR_FRAMES,
        },
        { buffer: mockedHighMem },
      );
      expect(() => oob4GiBView.renderQuantum(WORKLET_QUANTUM_FRAMES)).toThrow(
        RangeError,
      );
      expect(() => oob4GiBView.renderQuantum(WORKLET_QUANTUM_FRAMES)).toThrow(
        RangeError,
      );
    } finally {
      globalThis.Float32Array = OriginalFloat32Array;
    }

    // 5. Odd-length `renderInterleavedInto` zeroes trailing odd sample (both len=1 and len=2N+1)
    const singleOdd = new Float32Array([SENTINEL]);
    expect(view.renderInterleavedInto(singleOdd)).toBe(0);
    expect(singleOdd[0]).toBe(0);

    const oddStereo = new Float32Array(WORKLET_QUANTUM_FRAMES * 2 + 1).fill(
      SENTINEL,
    );
    expect(view.renderInterleavedInto(oddStereo)).toBe(WORKLET_QUANTUM_FRAMES);
    expect(oddStereo[oddStereo.length - 1]).toBe(0);
    expect(oddStereo[0]).not.toBe(SENTINEL);
    expect(oddStereo[1]).not.toBe(SENTINEL);
  });
});
