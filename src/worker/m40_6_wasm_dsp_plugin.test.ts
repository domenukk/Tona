import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { describe, expect, it } from 'vitest';

interface WasmDspPluginMetadata {
  readonly id: string;
  readonly name: string;
  readonly sampleRate: number;
  readonly maxBlockFrames: number;
  readonly paramCount: number;
  readonly hasInit: boolean;
  readonly hasReset: boolean;
  readonly hasSetParam: boolean;
  readonly usesPluginAllocator: boolean;
  readonly inLPtr: number;
  readonly inRPtr: number;
  readonly outLPtr: number;
  readonly outRPtr: number;
  bypassed: boolean;
  faulted: boolean;
  lastFaultMessage: string | null;
}

interface TonaWasmDspHostInstance {
  readonly count: number;
  loadPluginFromBytes(
    wasmSource: ArrayBuffer | ArrayBufferView,
    options: {
      id: string;
      name?: string;
      sampleRate?: number;
      maxBlockFrames?: number;
    },
  ): { ok: boolean; plugin?: WasmDspPluginMetadata; error?: string };
  unloadPlugin(id: string): boolean;
  setParam(id: string, index: number, value: number): boolean;
  setBypassed(id: string, bypassed: boolean): boolean;
  getPlugin(id: string): WasmDspPluginMetadata | undefined;
  listPlugins(): WasmDspPluginMetadata[];
  processPlugin(
    id: string,
    inL: Float32Array,
    inR: Float32Array,
    outL: Float32Array,
    outR: Float32Array,
    frames: number,
  ): boolean;
  processChain(
    inL: Float32Array,
    inR: Float32Array,
    outL: Float32Array,
    outR: Float32Array,
    frames: number,
  ): void;
}

interface TonaWasmDspNamespace {
  Host: new (sampleRate?: number, maxBlockFrames?: number) => TonaWasmDspHostInstance;
  validateWasmBinaryHeader(bytes: Uint8Array): string | null;
  dispatchWasmPluginWorkletCommand(
    host: TonaWasmDspHostInstance,
    msg: Record<string, unknown>,
  ): {
    handled: boolean;
    eventType?: string;
    ok?: boolean;
    plugin?: WasmDspPluginMetadata;
    plugins?: readonly WasmDspPluginMetadata[];
    error?: string;
  };
}

function encodeUleb128(value: number): number[] {
  const out: number[] = [];
  let v = value >>> 0;
  do {
    let byte = v & 0x7f;
    v >>>= 7;
    if (v !== 0) byte |= 0x80;
    out.push(byte);
  } while (v !== 0);
  return out;
}

function encodeF32(value: number): number[] {
  const buf = new ArrayBuffer(4);
  new DataView(buf).setFloat32(0, value, true);
  return Array.from(new Uint8Array(buf));
}

function encodeString(text: string): number[] {
  const raw = Array.from(Buffer.from(text, 'utf8'));
  return [...encodeUleb128(raw.length), ...raw];
}

function encodeSection(sectionId: number, payload: number[]): number[] {
  return [sectionId, ...encodeUleb128(payload.length), ...payload];
}

function encodeVec(items: number[][]): number[] {
  const flat: number[] = [...encodeUleb128(items.length)];
  for (const item of items) {
    flat.push(...item);
  }
  return flat;
}

function encodeFuncBody(locals: Array<[number, number]>, code: number[]): number[] {
  const localDecls = encodeVec(
    locals.map(([count, valType]) => [...encodeUleb128(count), valType]),
  );
  const full = [...localDecls, ...code, 0x0b];
  return [...encodeUleb128(full.length), ...full];
}

const T_I32 = 0x7f;
const T_F32 = 0x7d;
const WASM_HEADER = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];

/**
 * Hand-assembles a self-contained WebAssembly stereo Pade-tanh soft-clipper & gain DSP plug-in:
 *   y = gain * (u * (27 + u^2) / (27 + 9 * u^2)), where u = drive * x.
 * Exports: `memory`, `init(sampleRate)`, `set_param(idx, val)`, `get_param_count()`, `process(...)`.
 */
function buildStereoTanhGainWasm(): Uint8Array {
  // Types:
  //   0: (f32) -> ()                      init
  //   1: (i32, f32) -> ()                 set_param
  //   2: () -> (i32)                      get_param_count
  //   3: (i32, i32, i32, i32, i32) -> ()  process
  //   4: (f32) -> (f32)                   internal pade_tanh_gain helper
  const types = encodeVec([
    [0x60, 0x01, T_F32, 0x00],
    [0x60, 0x02, T_I32, T_F32, 0x00],
    [0x60, 0x00, 0x01, T_I32],
    [0x60, 0x05, T_I32, T_I32, T_I32, T_I32, T_I32, 0x00],
    [0x60, 0x01, T_F32, 0x01, T_F32],
  ]);

  // Functions: 0->init, 1->set_param, 2->get_param_count, 3->process, 4->shape_sample
  const funcs = encodeVec([[0], [1], [2], [3], [4]]);

  // Memory: min=1 page, max=8 pages
  const memories = encodeVec([[0x01, ...encodeUleb128(1), ...encodeUleb128(8)]]);

  // Mutable f32 globals: 0=gain(1.0), 1=drive(1.0), 2=sampleRate(0.0)
  const globals = encodeVec([
    [T_F32, 0x01, 0x43, ...encodeF32(1.0), 0x0b],
    [T_F32, 0x01, 0x43, ...encodeF32(1.0), 0x0b],
    [T_F32, 0x01, 0x43, ...encodeF32(0.0), 0x0b],
  ]);

  const exportsSec = encodeVec([
    [...encodeString('memory'), 0x02, 0x00],
    [...encodeString('init'), 0x00, 0x00],
    [...encodeString('set_param'), 0x00, 0x01],
    [...encodeString('get_param_count'), 0x00, 0x02],
    [...encodeString('process'), 0x00, 0x03],
  ]);

  // func 0: init(sr) { global[2] = sr; }
  const initBody = encodeFuncBody([], [0x20, 0x00, 0x24, 0x02]);

  // func 1: set_param(idx, val) { if (idx == 0) global[0] = val; if (idx == 1) global[1] = val; }
  const setParamBody = encodeFuncBody(
    [],
    [
      0x20, 0x00, 0x45, 0x04, 0x40, 0x20, 0x01, 0x24, 0x00, 0x0b,
      0x20, 0x00, 0x41, 0x01, 0x46, 0x04, 0x40, 0x20, 0x01, 0x24, 0x01, 0x0b,
    ],
  );

  // func 2: get_param_count() -> 2
  const getParamCountBody = encodeFuncBody([], [0x41, 0x02]);

  // func 4: shape_sample(x: f32) -> f32
  // locals: 1=u:f32, 2=u2:f32
  // u = x * global[1] (drive); u2 = u * u;
  // return global[0] (gain) * (u * (27 + u2) / (27 + 9 * u2));
  const shapeBody = encodeFuncBody(
    [[2, T_F32]],
    [
      0x20, 0x00, 0x23, 0x01, 0x94, 0x22, 0x01, // u = x * drive (tee local 1)
      0x20, 0x01, 0x94, 0x21, 0x02, // u2 = u * u (set local 2)
      0x20, 0x01, // u
      0x43, ...encodeF32(27.0), 0x20, 0x02, 0x92, // 27 + u2
      0x94, // u * (27 + u2)
      0x43, ...encodeF32(27.0), // 27
      0x43, ...encodeF32(9.0), 0x20, 0x02, 0x94, // 9 * u2
      0x92, // 27 + 9 * u2
      0x95, // numerator / denominator
      0x23, 0x00, 0x94, // * gain
    ],
  );

  // func 3: process(inL:0, inR:1, outL:2, outR:3, frames:4)
  // locals: 5=i:i32, 6=byteOff:i32
  const processBody = encodeFuncBody(
    [[2, T_I32]],
    [
      0x02, 0x40, // block $done
      0x03, 0x40, // loop $step
      0x20, 0x05, 0x20, 0x04, 0x4f, 0x0d, 0x01, // br_if $done (i >=u frames)
      0x20, 0x05, 0x41, 0x02, 0x74, 0x21, 0x06, // byteOff = i << 2
      // outL[i] = shape_sample(inL[i])
      0x20, 0x02, 0x20, 0x06, 0x6a, // outL + byteOff
      0x20, 0x00, 0x20, 0x06, 0x6a, 0x2a, 0x02, 0x00, // f32.load(inL + byteOff)
      0x10, 0x04, // call shape_sample
      0x38, 0x02, 0x00, // f32.store
      // outR[i] = shape_sample(inR[i])
      0x20, 0x03, 0x20, 0x06, 0x6a, // outR + byteOff
      0x20, 0x01, 0x20, 0x06, 0x6a, 0x2a, 0x02, 0x00, // f32.load(inR + byteOff)
      0x10, 0x04, // call shape_sample
      0x38, 0x02, 0x00, // f32.store
      // i = i + 1; br $step
      0x20, 0x05, 0x41, 0x01, 0x6a, 0x21, 0x05,
      0x0c, 0x00,
      0x0b, // end loop
      0x0b, // end block
    ],
  );

  const codeSec = encodeVec([initBody, setParamBody, getParamCountBody, processBody, shapeBody]);
  return new Uint8Array([
    ...WASM_HEADER,
    ...encodeSection(1, types),
    ...encodeSection(3, funcs),
    ...encodeSection(5, memories),
    ...encodeSection(6, globals),
    ...encodeSection(7, exportsSec),
    ...encodeSection(10, codeSec),
  ]);
}

/**
 * Hand-assembles a plug-in exporting custom `alloc(bytes)` and asymmetric stereo gain
 * (`outL = inL * 0.5`, `outR = inR * -0.25`) to prove independent L/R routing.
 */
function buildCustomAllocStereoGainWasm(): Uint8Array {
  const types = encodeVec([
    [0x60, 0x01, T_I32, 0x01, T_I32], // alloc(len) -> ptr
    [0x60, 0x05, T_I32, T_I32, T_I32, T_I32, T_I32, 0x00], // process
  ]);
  const funcs = encodeVec([[0], [1]]);
  const memories = encodeVec([[0x00, ...encodeUleb128(1)]]);
  const exportsSec = encodeVec([
    [...encodeString('memory'), 0x02, 0x00],
    [...encodeString('alloc'), 0x00, 0x00],
    [...encodeString('process'), 0x00, 0x01],
  ]);
  // alloc returns fixed 16-byte-aligned offset 4096 within page 0.
  const allocBody = encodeFuncBody([], [0x41, ...encodeUleb128(4096)]);
  const processBody = encodeFuncBody(
    [[2, T_I32]],
    [
      0x02, 0x40, 0x03, 0x40,
      0x20, 0x05, 0x20, 0x04, 0x4f, 0x0d, 0x01,
      0x20, 0x05, 0x41, 0x02, 0x74, 0x21, 0x06,
      0x20, 0x02, 0x20, 0x06, 0x6a,
      0x20, 0x00, 0x20, 0x06, 0x6a, 0x2a, 0x02, 0x00,
      0x43, ...encodeF32(0.5), 0x94,
      0x38, 0x02, 0x00,
      0x20, 0x03, 0x20, 0x06, 0x6a,
      0x20, 0x01, 0x20, 0x06, 0x6a, 0x2a, 0x02, 0x00,
      0x43, ...encodeF32(-0.25), 0x94,
      0x38, 0x02, 0x00,
      0x20, 0x05, 0x41, 0x01, 0x6a, 0x21, 0x05,
      0x0c, 0x00, 0x0b, 0x0b,
    ],
  );
  return new Uint8Array([
    ...WASM_HEADER,
    ...encodeSection(1, types),
    ...encodeSection(3, funcs),
    ...encodeSection(5, memories),
    ...encodeSection(7, exportsSec),
    ...encodeSection(10, encodeVec([allocBody, processBody])),
  ]);
}

/** Hand-assembles a trapping `.wasm` plug-in whose `process` executes `unreachable`. */
function buildTrappingWasm(): Uint8Array {
  const types = encodeVec([[0x60, 0x05, T_I32, T_I32, T_I32, T_I32, T_I32, 0x00]]);
  const funcs = encodeVec([[0]]);
  const memories = encodeVec([[0x00, ...encodeUleb128(1)]]);
  const exportsSec = encodeVec([
    [...encodeString('memory'), 0x02, 0x00],
    [...encodeString('process'), 0x00, 0x00],
  ]);
  const trapBody = encodeFuncBody([], [0x00]); // unreachable
  return new Uint8Array([
    ...WASM_HEADER,
    ...encodeSection(1, types),
    ...encodeSection(3, funcs),
    ...encodeSection(5, memories),
    ...encodeSection(7, exportsSec),
    ...encodeSection(10, encodeVec([trapBody])),
  ]);
}

/** Hand-assembles a `.wasm` plug-in missing the required `process` export. */
function buildMissingProcessWasm(): Uint8Array {
  const memories = encodeVec([[0x00, ...encodeUleb128(1)]]);
  const exportsSec = encodeVec([[...encodeString('memory'), 0x02, 0x00]]);
  return new Uint8Array([
    ...WASM_HEADER,
    ...encodeSection(5, memories),
    ...encodeSection(7, exportsSec),
  ]);
}

/** Hand-assembles a `.wasm` plug-in that calls `memory.grow(1)` mid-`process` and writes NaN/Inf/extreme samples. */
function buildMemoryGrowAndExtremeValuesWasm(): Uint8Array {
  const types = encodeVec([[0x60, 0x05, T_I32, T_I32, T_I32, T_I32, T_I32, 0x00]]);
  const funcs = encodeVec([[0]]);
  // Growable memory: min=1, max=8 pages
  const memories = encodeVec([[0x01, ...encodeUleb128(1), ...encodeUleb128(8)]]);
  const exportsSec = encodeVec([
    [...encodeString('memory'), 0x02, 0x00],
    [...encodeString('process'), 0x00, 0x00],
  ]);
  // Grows memory by 1 page on first call (when memory.size < 4), then writes:
  // outL[0] = inL[0] * 2.0 (proves post-detach read/write intact)
  // outL[1] = NaN (0.0 / 0.0 -> sanitized to 0.0)
  // outL[2] = +Infinity (1.0 / 0.0 -> sanitized to 0.0)
  // outL[3] = 250.0 (clamped to +64.0)
  // outR[0] = inR[0] * -3.0
  // outR[1] = -Infinity (-1.0 / 0.0 -> sanitized to 0.0)
  // outR[2] = -500.0 (clamped to -64.0)
  // outR[3] = 0.25
  const body = encodeFuncBody(
    [],
    [
      0x3f, 0x00, 0x41, 0x04, 0x49, // memory.size <u 4
      0x04, 0x40, 0x41, 0x01, 0x40, 0x00, 0x1a, 0x0b, // drop(memory.grow(1))
      // outL[0] = inL[0] * 2.0
      0x20, 0x02, 0x20, 0x00, 0x2a, 0x02, 0x00, 0x43, ...encodeF32(2.0), 0x94, 0x38, 0x02, 0x00,
      // outL[1] = 0.0 / 0.0 (NaN)
      0x20, 0x02, 0x43, ...encodeF32(0.0), 0x43, ...encodeF32(0.0), 0x95, 0x38, 0x02, 0x04,
      // outL[2] = 1.0 / 0.0 (+Inf)
      0x20, 0x02, 0x43, ...encodeF32(1.0), 0x43, ...encodeF32(0.0), 0x95, 0x38, 0x02, 0x08,
      // outL[3] = 250.0 (clamped to 64.0)
      0x20, 0x02, 0x43, ...encodeF32(250.0), 0x38, 0x02, 0x0c,
      // outR[0] = inR[0] * -3.0
      0x20, 0x03, 0x20, 0x01, 0x2a, 0x02, 0x00, 0x43, ...encodeF32(-3.0), 0x94, 0x38, 0x02, 0x00,
      // outR[1] = -1.0 / 0.0 (-Inf)
      0x20, 0x03, 0x43, ...encodeF32(-1.0), 0x43, ...encodeF32(0.0), 0x95, 0x38, 0x02, 0x04,
      // outR[2] = -500.0 (clamped to -64.0)
      0x20, 0x03, 0x43, ...encodeF32(-500.0), 0x38, 0x02, 0x08,
      // outR[3] = 0.25
      0x20, 0x03, 0x43, ...encodeF32(0.25), 0x38, 0x02, 0x0c,
    ],
  );
  return new Uint8Array([
    ...WASM_HEADER,
    ...encodeSection(1, types),
    ...encodeSection(3, funcs),
    ...encodeSection(5, memories),
    ...encodeSection(7, exportsSec),
    ...encodeSection(10, encodeVec([body])),
  ]);
}

function loadCompiledHost(): {
  ns: TonaWasmDspNamespace;
  scope: Record<string, unknown>;
} {
  const jsPath = path.resolve(__dirname, '../../tona/web/wasm_plugin_host.js');
  const jsSource = fs.readFileSync(jsPath, 'utf8');
  const scope: Record<string, unknown> = {
    WebAssembly,
    ArrayBuffer,
    Float32Array,
    Uint8Array,
    Math,
    Number,
    String,
    Boolean,
    Error,
    Map,
    console,
  };
  scope.globalThis = scope;
  vm.runInContext(jsSource, vm.createContext(scope));
  return {
    ns: scope.TonaWasmDspPluginHost as TonaWasmDspNamespace,
    scope,
  };
}

function expectedTanhGain(x: number, gain: number, drive: number): number {
  const u = Math.fround(Math.fround(x) * Math.fround(drive));
  const u2 = Math.fround(u * u);
  const num = Math.fround(u * Math.fround(27.0 + u2));
  const den = Math.fround(27.0 + Math.fround(9.0 * u2));
  return Math.fround(Math.fround(num / den) * Math.fround(gain));
}

describe('M40.6 Zero-RT-Alloc Browser WebAssembly.Instance Custom DSP Plugin Host', () => {
  it('processes 256 stereo 128-frame AudioWorklet quanta via real .wasm tanh/gain DSP with 0 per-quantum allocations', () => {
    const { ns, scope } = loadCompiledHost();
    const host = new ns.Host(48000, 128);
    const wasmBytes = buildStereoTanhGainWasm();

    const loaded = host.loadPluginFromBytes(wasmBytes, {
      id: 'warm_tanh_drive',
      name: 'Warm Tanh Drive',
      sampleRate: 48000,
      maxBlockFrames: 128,
    });
    expect(loaded.ok).toBe(true);
    expect(loaded.plugin?.hasInit).toBe(true);
    expect(loaded.plugin?.hasSetParam).toBe(true);
    expect(loaded.plugin?.paramCount).toBe(2);
    expect(loaded.plugin?.usesPluginAllocator).toBe(false);
    expect((loaded.plugin?.inLPtr ?? 0) % 16).toBe(0);

    // Configure gain = 0.8, drive = 2.25.
    expect(host.setParam('warm_tanh_drive', 0, 0.8)).toBe(true);
    expect(host.setParam('warm_tanh_drive', 1, 2.25)).toBe(true);

    const quantum = 128;
    const inL = new Float32Array(quantum);
    const inR = new Float32Array(quantum);
    const outL = new Float32Array(quantum);
    const outR = new Float32Array(quantum);
    for (let i = 0; i < quantum; i += 1) {
      inL[i] = Math.sin((2.0 * Math.PI * i) / quantum) * 0.9;
      inR[i] = Math.cos((2.0 * Math.PI * i) / quantum) * -0.75;
    }

    // Poison TypedArray & ArrayBuffer constructors in the VM scope so ANY per-quantum view/buffer
    // allocation throws immediately inside the hot AudioWorklet loop.
    let rtAllocCount = 0;
    const trapAlloc = (): never => {
      rtAllocCount += 1;
      throw new Error('Forbidden real-time buffer allocation during processQuantum');
    };
    scope.Float32Array = trapAlloc;
    scope.Uint8Array = trapAlloc;
    scope.ArrayBuffer = trapAlloc;

    for (let block = 0; block < 256; block += 1) {
      const ok = host.processPlugin('warm_tanh_drive', inL, inR, outL, outR, quantum);
      expect(ok).toBe(true);
    }
    expect(rtAllocCount).toBe(0);

    for (let i = 0; i < quantum; i += 1) {
      expect(outL[i]).toBeCloseTo(expectedTanhGain(inL[i], 0.8, 2.25), 5);
      expect(outR[i]).toBeCloseTo(expectedTanhGain(inR[i], 0.8, 2.25), 5);
    }

    // Bypass passes dry signal untouched with 0 allocations.
    expect(host.setBypassed('warm_tanh_drive', true)).toBe(true);
    host.processChain(inL, inR, outL, outR, quantum);
    for (let i = 0; i < quantum; i += 1) {
      expect(outL[i]).toBeCloseTo(inL[i], 6);
      expect(outR[i]).toBeCloseTo(inR[i], 6);
    }
  });

  it('supports plugin-exported alloc(), AudioWorklet message dispatch, and independent L/R stereo channels', () => {
    const { ns } = loadCompiledHost();
    const host = new ns.Host(48000, 128);

    const outcome = ns.dispatchWasmPluginWorkletCommand(host, {
      type: 'load_wasm_plugin',
      id: 'stereo_trim',
      name: 'Stereo Trim',
      wasmBytes: buildCustomAllocStereoGainWasm(),
    });
    expect(outcome.handled).toBe(true);
    expect(outcome.ok).toBe(true);
    expect(outcome.eventType).toBe('wasm_plugin_loaded');
    expect(outcome.plugin?.usesPluginAllocator).toBe(true);
    expect(outcome.plugin?.inLPtr).toBe(4096);

    const inL = new Float32Array([0.4, -0.8, 1.0, -0.2]);
    const inR = new Float32Array([0.8, -0.4, 0.6, -1.0]);
    const outL = new Float32Array(4);
    const outR = new Float32Array(4);
    host.processChain(inL, inR, outL, outR, 4);

    expect(Array.from(outL)).toEqual([
      Math.fround(0.2),
      Math.fround(-0.4),
      Math.fround(0.5),
      Math.fround(-0.1),
    ]);
    expect(Array.from(outR)).toEqual([
      Math.fround(-0.2),
      Math.fround(0.1),
      Math.fround(-0.15),
      Math.fround(0.25),
    ]);

    const unloaded = ns.dispatchWasmPluginWorkletCommand(host, {
      type: 'unload_wasm_plugin',
      id: 'stereo_trim',
    });
    expect(unloaded.ok).toBe(true);
    expect(host.count).toBe(0);
  });

  it('rejects malformed/missing-export modules and auto-bypasses trapping plugins without dropping dry audio', () => {
    const { ns } = loadCompiledHost();
    const host = new ns.Host(48000, 128);

    // Invalid magic header
    const badMagic = host.loadPluginFromBytes(new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]), {
      id: 'bad_magic',
    });
    expect(badMagic.ok).toBe(false);
    expect(badMagic.error).toContain('magic');

    // Valid WASM missing `process` export
    const noProc = host.loadPluginFromBytes(buildMissingProcessWasm(), {
      id: 'missing_proc',
    });
    expect(noProc.ok).toBe(false);
    expect(noProc.error).toContain('process');

    // Valid exports but `process` traps via `unreachable` -> auto-bypasses & preserves dry audio
    const trapLoad = host.loadPluginFromBytes(buildTrappingWasm(), {
      id: 'trapping_fx',
      name: 'Faulty FX',
    });
    expect(trapLoad.ok).toBe(true);

    const dryL = new Float32Array([0.25, -0.5, 0.75, -0.125]);
    const dryR = new Float32Array([-0.25, 0.5, -0.75, 0.125]);
    const outL = new Float32Array(4);
    const outR = new Float32Array(4);

    const ranClean = host.processPlugin('trapping_fx', dryL, dryR, outL, outR, 4);
    expect(ranClean).toBe(false);
    expect(host.getPlugin('trapping_fx')?.faulted).toBe(true);
    expect(host.getPlugin('trapping_fx')?.bypassed).toBe(true);
    expect(Array.from(outL)).toEqual(Array.from(dryL));
    expect(Array.from(outR)).toEqual(Array.from(dryR));
  });

  it('refreshes detached ArrayBuffer on mid-process memory.grow, clamps NaN/Inf/>64, and enforces single canonical wire keys', () => {
    const { ns } = loadCompiledHost();
    const host = new ns.Host(48000, 128);

    // Non-canonical synonym keys (`pluginId`, `bytes`, `paramIndex`) are rejected cleanly.
    const badBytesKey = ns.dispatchWasmPluginWorkletCommand(host, {
      type: 'load_wasm_plugin',
      id: 'canon_test',
      bytes: buildMemoryGrowAndExtremeValuesWasm(),
    });
    expect(badBytesKey.ok).toBe(false);

    const badIdKey = ns.dispatchWasmPluginWorkletCommand(host, {
      type: 'load_wasm_plugin',
      pluginId: 'canon_test',
      wasmBytes: buildMemoryGrowAndExtremeValuesWasm(),
    });
    expect(badIdKey.ok).toBe(false);

    const okLoad = ns.dispatchWasmPluginWorkletCommand(host, {
      type: 'load_wasm_plugin',
      id: 'grow_and_clamp',
      name: 'Grow & Clamp',
      wasmBytes: buildMemoryGrowAndExtremeValuesWasm(),
    });
    expect(okLoad.ok).toBe(true);

    const inL = new Float32Array([0.35, 0.1, 0.2, 0.3]);
    const inR = new Float32Array([0.2, -0.1, -0.2, -0.3]);
    const outL = new Float32Array(4);
    const outR = new Float32Array(4);

    expect(host.processPlugin('grow_and_clamp', inL, inR, outL, outR, 4)).toBe(true);
    expect(outL[0]).toBeCloseTo(0.7, 5);
    expect(outL[1]).toBe(0.0); // NaN -> 0.0
    expect(outL[2]).toBe(0.0); // +Inf -> 0.0
    expect(outL[3]).toBe(64.0); // 250 -> +64.0
    expect(outR[0]).toBeCloseTo(-0.6, 5);
    expect(outR[1]).toBe(0.0); // -Inf -> 0.0
    expect(outR[2]).toBe(-64.0); // -500 -> -64.0
    expect(outR[3]).toBeCloseTo(0.25, 6);

    // Non-canonical `paramIndex` synonym is rejected on parameter updates.
    host.loadPluginFromBytes(buildStereoTanhGainWasm(), { id: 'param_canon' });
    const badParamKey = ns.dispatchWasmPluginWorkletCommand(host, {
      type: 'set_wasm_plugin_param',
      id: 'param_canon',
      paramIndex: 0,
      value: 0.5,
    });
    expect(badParamKey.ok).toBe(false);
    const goodParamKey = ns.dispatchWasmPluginWorkletCommand(host, {
      type: 'set_wasm_plugin_param',
      id: 'param_canon',
      index: 0,
      value: 0.5,
    });
    expect(goodParamKey.ok).toBe(true);
  });

  it('wires wasm_plugin_host end-to-end inside TonaRustAudioWorkletProcessor, TonbandBridge (pre/post unlock), index.html, and sw.js', async () => {
    const webDir = path.resolve(__dirname, '../../tona/web');
    const swSource = fs.readFileSync(path.join(webDir, 'sw.js'), 'utf8');
    const indexHtml = fs.readFileSync(path.join(webDir, 'index.html'), 'utf8');
    expect(swSource).toContain("'./wasm_plugin_host.js'");
    const hostIdx = indexHtml.indexOf('wasm_plugin_host.js');
    const workletIdx = indexHtml.indexOf('tona_rust_worklet.js');
    expect(hostIdx).toBeGreaterThan(0);
    expect(hostIdx).toBeLessThan(workletIdx);

    const emittedEvents: Array<Record<string, unknown>> = [];
    const registeredProcessors = new Map<string, new () => {
      port: { onmessage: ((ev: { data: unknown }) => void) | null; postMessage: (msg: Record<string, unknown>) => void };
      wasmRuntime: unknown;
      wasmPluginHost: { activeCount: number; count: number } | null;
      process(inputs: Float32Array[][], outputs: Float32Array[][]): boolean;
    }>();

    const addedModules: string[] = [];
    let liveWorkletPort: { onmessage: ((ev: { data: unknown }) => void) | null; postMessage: (msg: Record<string, unknown>) => void } | null = null;
    const procRef: {
      mounted: {
        port: { onmessage: ((ev: { data: unknown }) => void) | null; postMessage: (msg: Record<string, unknown>) => void };
        wasmRuntime: unknown;
        wasmPluginHost: { activeCount: number; count: number } | null;
        process(inputs: Float32Array[][], outputs: Float32Array[][]): boolean;
      } | null;
    } = { mounted: null };

    class MockAudioWorkletNode {
      readonly port: {
        onmessage: ((ev: MessageEvent) => void) | null;
        postMessage: (msg: Record<string, unknown>) => void;
      };
      constructor(_ctx: unknown, name: string) {
        const Ctor = registeredProcessors.get(name);
        if (!Ctor) throw new Error(`Missing processor ${name}`);
        const inst = new Ctor();
        procRef.mounted = inst;
        const nodePort = {
          onmessage: null as ((ev: MessageEvent) => void) | null,
          postMessage(msg: Record<string, unknown>): void {
            inst.port.onmessage?.({ data: msg });
          },
        };
        inst.port.postMessage = (outMsg: Record<string, unknown>) => {
          emittedEvents.push(outMsg);
          nodePort.onmessage?.({ data: outMsg } as MessageEvent);
        };
        liveWorkletPort = inst.port;
        this.port = nodePort;
      }
      connect(): void {}
      disconnect(): void {}
    }

    class MockAudioContext {
      sampleRate = 48000;
      currentTime = 0;
      state = 'running';
      destination = {};
      audioWorklet = {
        addModule: async (moduleUrl: string): Promise<void> => {
          addedModules.push(moduleUrl);
        },
      };
      async resume(): Promise<void> {}
    }

    const workletScope: Record<string, unknown> = {
      WebAssembly,
      ArrayBuffer,
      Float32Array,
      Uint8Array,
      Int32Array,
      DataView,
      Math,
      Number,
      String,
      Boolean,
      Object,
      Array,
      Error,
      Map,
      Set,
      Promise,
      JSON,
      Date,
      performance,
      console,
      sampleRate: 48000,
      AudioContext: MockAudioContext,
      AudioWorkletNode: MockAudioWorkletNode,
      AudioWorkletProcessor: class {
        port = {
          onmessage: null as ((ev: { data: unknown }) => void) | null,
          postMessage: (_msg: Record<string, unknown>): void => {},
        };
      },
      registerProcessor: (name: string, ctor: unknown) => {
        registeredProcessors.set(
          name,
          ctor as new () => NonNullable<typeof procRef.mounted>,
        );
      },
    };
    workletScope.globalThis = workletScope;
    const ctx = vm.createContext(workletScope);
    vm.runInContext(fs.readFileSync(path.join(webDir, 'telemetry_decoder.js'), 'utf8'), ctx);
    vm.runInContext(fs.readFileSync(path.join(webDir, 'wasm_plugin_host.js'), 'utf8'), ctx);
    vm.runInContext(fs.readFileSync(path.join(webDir, 'tona_rust_worklet.js'), 'utf8'), ctx);
    vm.runInContext(fs.readFileSync(path.join(webDir, 'tonband.js'), 'utf8'), ctx);

    const audioBridge = workletScope.TonbandBridge as {
      getWorkletNode(): unknown;
      postWorkletCommand(msg: Record<string, unknown>, activate?: boolean): void;
      setPlaying(playing: boolean, bpm: number): void;
    };

    // 1. Pre-unlock queuing: load_wasm_plugin & set_wasm_plugin_param sent BEFORE AudioContext exists!
    expect(audioBridge.getWorkletNode()).toBeNull();
    audioBridge.postWorkletCommand({
      type: 'load_wasm_plugin',
      id: 'master_saturator',
      name: 'Master Saturator',
      wasmBytes: buildStereoTanhGainWasm(),
      sampleRate: 48000,
    });
    audioBridge.postWorkletCommand({
      type: 'set_wasm_plugin_param',
      id: 'master_saturator',
      index: 0,
      value: 0.75,
    });
    audioBridge.postWorkletCommand({
      type: 'set_wasm_plugin_param',
      id: 'master_saturator',
      index: 1,
      value: 2.0,
    });

    // Unlock AudioContext via transport start -> addModule loads wasm_plugin_host.js before tona_rust_worklet.js
    // and flushes queued plugin messages into TonaRustAudioWorkletProcessor.
    audioBridge.setPlaying(true, 128);
    await new Promise((resolve) => setTimeout(resolve, 15));

    expect(addedModules[0]).toBe('wasm_plugin_host.js');
    expect(addedModules.indexOf('wasm_plugin_host.js')).toBeLessThan(
      addedModules.indexOf('tona_rust_worklet.js'),
    );
    expect(procRef.mounted).not.toBeNull();
    expect(liveWorkletPort).not.toBeNull();
    expect(emittedEvents.some((e) => e.type === 'wasm_plugin_loaded' && e.ok === true)).toBe(true);

    // Bind a deterministic dry stereo generator as wasmRuntime and process a 4-frame quantum.
    const dryL = [0.6, -0.4, 0.8, -0.2];
    const dryR = [-0.5, 0.7, -0.3, 0.9];
    const activeProc = procRef.mounted;
    if (activeProc === null) throw new Error('expected mounted processor');
    activeProc.wasmRuntime = {
      render_planar_block(left: Float32Array, right: Float32Array): void {
        for (let i = 0; i < left.length; i += 1) {
          left[i] = dryL[i % dryL.length];
          right[i] = dryR[i % dryR.length];
        }
      },
      capture_telemetry_json(): string {
        return '{}';
      },
    };
    expect(activeProc.wasmPluginHost?.activeCount).toBe(1);

    const outL = new Float32Array(4);
    const outR = new Float32Array(4);
    activeProc.process([], [[outL, outR]]);
    for (let i = 0; i < 4; i += 1) {
      expect(outL[i]).toBeCloseTo(expectedTanhGain(dryL[i], 0.75, 2.0), 5);
      expect(outR[i]).toBeCloseTo(expectedTanhGain(dryR[i], 0.75, 2.0), 5);
    }

    // 2. Post-unlock bypass returns exact dry stereo audio (activeCount === 0).
    audioBridge.postWorkletCommand({
      type: 'set_wasm_plugin_bypass',
      id: 'master_saturator',
      bypassed: true,
    });
    expect(activeProc.wasmPluginHost?.activeCount).toBe(0);
    activeProc.process([], [[outL, outR]]);
    for (let i = 0; i < 4; i += 1) {
      expect(outL[i]).toBeCloseTo(dryL[i], 6);
      expect(outR[i]).toBeCloseTo(dryR[i], 6);
    }

    // 3. Re-enable -> DSP transforms again; reset + unload -> returns to exact dry stereo audio.
    audioBridge.postWorkletCommand({
      type: 'set_wasm_plugin_bypass',
      id: 'master_saturator',
      bypassed: false,
    });
    activeProc.process([], [[outL, outR]]);
    expect(outL[0]).toBeCloseTo(expectedTanhGain(dryL[0], 0.75, 2.0), 5);

    audioBridge.postWorkletCommand({ type: 'reset_wasm_plugin', id: 'master_saturator' });
    expect(emittedEvents.some((e) => e.type === 'wasm_plugin_reset' && e.ok === true)).toBe(true);

    audioBridge.postWorkletCommand({ type: 'unload_wasm_plugin', id: 'master_saturator' });
    expect(activeProc.wasmPluginHost?.count).toBe(0);
    expect(activeProc.wasmPluginHost?.activeCount).toBe(0);
    activeProc.process([], [[outL, outR]]);
    for (let i = 0; i < 4; i += 1) {
      expect(outL[i]).toBeCloseTo(dryL[i], 6);
      expect(outR[i]).toBeCloseTo(dryR[i], 6);
    }
  });
});
