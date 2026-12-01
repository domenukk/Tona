# Web & Node.js Embedding Guide (`tonband` & `tonband/worklet`)

The `tonband` WebAssembly package (built from [`crates/tonband-wasm`](../crates/tonband-wasm/README.md) and [`src/sdk/worklet.ts`](../src/sdk/worklet.ts)) lets you embed either the low-level `tonband` modular DSP graph (`WasmModularGraph`) or the `tonalang` live and adaptive music runtime (`WasmAudioRuntime`) in browser `AudioWorklet` apps, Web Workers, Electron apps, and Node.js (`>= 20`) services. Steady-state audio callbacks run with zero heap allocations.

Runnable examples live in [`examples/web_embedding/`](../examples/web_embedding/README.md) (browser `AudioWorklet`) and [`examples/node_embedding/`](../examples/node_embedding/README.md) (Node.js). See [WebAssembly Bundles, Profiles, and Size Budgets](./web_bundles.md) for toolchain versions, profile settings, and `.wasm` size caps.

---

## 1. Package Entrypoints & Decision Matrix

### npm Subpath Exports (`npm install tonband`)

| Import Path                      | Environment                       | Exports                                                                                                                                                                                         |
| :------------------------------- | :-------------------------------- | :---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `"tonband"`                      | Node.js (`>= 20`) & Browsers      | Conditional entry: synchronous Node.js loader (`tonband_wasm.node.mjs` + DOM-free `.node.d.mts`) or browser ESM (`tonband_wasm.js` + `.d.ts`)                                                   |
| `"tonband/worklet"`              | Main thread, `AudioWorklet`, Node | `installWorkletPolyfills`, `buildWorkletPolyfillDataUrl`, `PlanarRenderView`, `encodeWavPcm16`, `encodeWavFloat32`, `interleaveStereo`, `BINARY_TELEMETRY_F32_LEN` (`768`), `TELEM_*` constants |
| `"tonband/node"`                 | Node.js (`>= 20`)                 | Explicit synchronous Node.js loader and ES2023/DOM-free TypeScript declarations                                                                                                                 |
| `"tonband/browser"`              | Browsers & `AudioWorklet`         | Explicit browser/worklet ESM bindings                                                                                                                                                           |
| `"tonband/tonband_wasm_bg.wasm"` | Browsers & bundlers               | Raw stripped WebAssembly binary to `fetch()` on the main thread and pass via `processorOptions`                                                                                                 |

### Choosing Between `WasmModularGraph` and `WasmAudioRuntime`

| Requirement                   | `WasmModularGraph` (alias `WasmAudioEngine`)                                           | `WasmAudioRuntime` + Compiler SDK                                                                                                                                                           |
| :---------------------------- | :------------------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **Primary abstraction**       | Explicit DSP nodes (`u32` IDs), port-to-port wires, and parameter modulation routes    | Declarative `.tona` scripts, patterns, `#section` scenes, `macro` knobs, and `mix` blocks                                                                                                   |
| **Best fit**                  | Custom web synthesizers, MIDI instruments, FX racks, procedural game SFX               | Adaptive game soundtracks, live-coding editors, pattern sequencers, collaborative web DAWs                                                                                                  |
| **Control model**             | `spawn_node`, `connect_nodes`, `note_on` / `note_off`, `set_node_parameter_fast`       | `load_script_quantized`, `set_macro_value`, `morph_to_section`, `launch_scene`, `set_node_parameter`                                                                                        |
| **Introspection & IDE tools** | `list_available_modules_json`, `module_descriptor_json`                                | `list_tracks_json`, `list_sections_json`, `list_macros_json`, `validate_tona_script_json`, `get_tona_script_completions_json`, `format_tona_script_wasm`, `scrub_tona_value_in_source_wasm` |
| **Zero-alloc worklet output** | `PlanarRenderView` (`render_planar_in_place` + `planar_left_ptr` / `planar_right_ptr`) | `PlanarRenderView` + `capture_telemetry_in_place()` (`BINARY_TELEMETRY_F32_LEN = 768` floats in WASM memory)                                                                                |
| **Offline & Node.js export**  | `render_interleaved_block` + `encodeWavPcm16` / `encodeWavFloat32` / `encode_flac`     | `render_interleaved_block`, `render_tona_script_offline_wav16_wasm`, `render_tona_script_offline_flac_wasm`                                                                                 |

---

## 2. Building, Packaging, and Serving

### Building from Source

```bash
npm run build:wasm:embed
npm run build:embed
```

`npm run build:wasm:embed` builds `tonband-wasm` for `wasm32-unknown-unknown --release` with SIMD128 and `--remap-path-prefix` path scrubbing, runs `wasm-bindgen --target web`, optimizes with `wasm-opt -Oz`, strips custom/name sections with `wasm-strip`, writes `.gz` sidecars, and runs `node scripts/finalize_tonband_wasm_pkg.mjs` (compiling `src/sdk/worklet.ts`, generating Node bindings and types, and running live export-parity and `PlanarRenderView` smoke checks).

Inspect the publishable npm tarball with:

```bash
just check-release
# or directly:
cd examples/web_embedding/pkg && npm pack --dry-run && npm publish --dry-run
```

### HTTP Server Headers

1. **`Content-Type: application/wasm`** for `.wasm` files and **`application/javascript`** for `.js` / `.mjs` modules (`scripts/serve_wasm.py` configures MIME types and RFC 9110 `Accept-Encoding: gzip` negotiation).
2. **`Cache-Control: no-store`** during local development so edits to `.wasm` and worklet scripts take effect on reload.
3. **Optional `COOP` / `COEP` headers** (`Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp`): only needed if your own application uses `SharedArrayBuffer` (`tonband` itself uses standard unshared WebAssembly memory and runs without cross-origin isolation).

---

## 3. The `"tonband/worklet"` Helper Module

`"tonband/worklet"` compiles without DOM or Node ambient dependencies (`skipLibCheck: false`, `lib: ["ES2023"]`) so the same helpers work on the main thread, inside `AudioWorkletGlobalScope`, in Web Workers, and in Node.js:

| Export                        | Signature / Type                                                                              | Description                                                                                                                                                                                          |
| :---------------------------- | :-------------------------------------------------------------------------------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `installWorkletPolyfills`     | `(audioContext: WorkletCapableAudioContext, seed?: readonly [number, number]): Promise<void>` | Loads a self-contained module into `audioContext.audioWorklet` that installs RFC 3629 UTF-8 `TextDecoder`/`TextEncoder` (`encodeInto`) and `xorshift128+` `crypto.getRandomValues` only when missing |
| `buildWorkletPolyfillDataUrl` | `(seed?: readonly [number, number]): string`                                                  | Returns the `data:text/javascript;charset=utf-8,...` module URL loaded by `installWorkletPolyfills` (seeds from `globalThis.crypto.getRandomValues` when `seed` is omitted)                          |
| `PlanarRenderView`            | `new PlanarRenderView(source: PlanarWasmSource, memory: WasmMemoryHandle)`                    | Caches `Float32Array` views over `planar_left_ptr()` / `planar_right_ptr()` and refreshes them automatically if `memory.buffer` grows or frame count changes                                         |
| `view.renderInto`             | `(leftOut: Float32Array, rightOut: Float32Array): number`                                     | Zero-alloc render into caller planar buffers (auto-chunks requests `> maxPlanarFrames` and handles mono `rightOut === leftOut`)                                                                      |
| `view.renderQuantum`          | `(frames: number): PlanarQuantum`                                                             | Renders up to `maxPlanarFrames` (`4096`) frames and returns a reused `{ left, right, frames }` view directly over WASM memory                                                                        |
| `view.renderInterleavedInto`  | `(interleavedOut: Float32Array): number`                                                      | Renders `Math.floor(interleavedOut.length / 2)` stereo frames into a pre-allocated `[L0, R0, L1, R1, ...]` buffer with auto-chunking (trailing odd element zeroed)                                   |
| `view.maxPlanarFrames`        | `number` (getter)                                                                             | Delegates to `source.max_planar_frames()` (`4096`)                                                                                                                                                   |
| `view.invalidate`             | `(): void`                                                                                    | Drops cached typed-array references before calling `source.free()`                                                                                                                                   |
| `interleaveStereo`            | `(left: Float32Array, right: Float32Array): Float32Array`                                     | Interleaves equal-length planar stereo channels into `[L0, R0, L1, R1, ...]`                                                                                                                         |
| `encodeWavPcm16`              | `(interleaved: Float32Array, sampleRate: number, channels = 2): Uint8Array`                   | Encodes interleaved normalized `f32` PCM into a 16-bit signed integer RIFF/WAVE (`WAVE_FORMAT_PCM`) byte array                                                                                       |
| `encodeWavFloat32`            | `(interleaved: Float32Array, sampleRate: number, channels = 2): Uint8Array`                   | Encodes interleaved normalized `f32` PCM into a 32-bit IEEE float RIFF/WAVE (`WAVE_FORMAT_IEEE_FLOAT`, with `fact` chunk) byte array                                                                 |
| `BINARY_TELEMETRY_F32_LEN`    | `768`                                                                                         | Fixed `f32` length (`3,072` bytes) populated by `WasmAudioRuntime.capture_telemetry_in_place()`                                                                                                      |
| `TELEM_*` constants           | `number` constants                                                                            | Named indices for header fields (`TELEM_IDX_CURRENT_BEAT` .. `TELEM_IDX_INTEGRATED_LUFS`), scope offsets (`12`, `140`, `268`), and master spectrum (`396`, len `64`)                                 |

Because `fetch()` is unavailable inside `AudioWorkletGlobalScope`, always fetch `tonband_wasm_bg.wasm` on the main thread (or in a Web Worker), call `await installWorkletPolyfills(ctx)` before `addModule(...)`, and pass `{ module_or_path: wasmBytes }` to `initWasm(...)` inside the processor.

**TypeScript `tsconfig.json` note for standalone `.worklet.ts` files**: While `"tonband/worklet"` and the Node.js `"tonband"` condition are completely DOM-free (`lib: ["ES2023"]`), the browser `"tonband"` declarations (`tonband_wasm.d.ts`) reference standard `fetch` and `WebAssembly` types—configure `lib: ["ES2023", "WebWorker"]` (or `["ES2023", "DOM"]`) in any standalone worklet `tsconfig.json` that imports `"tonband"`.

---

## 4. Guide 1: Embedding `tonband` (`WasmModularGraph`)

### Zero-Allocation `AudioWorkletProcessor` (`synth.worklet.ts`)

```ts
import initWasm, { WasmModularGraph } from "tonband";
import { PlanarRenderView } from "tonband/worklet";

const NODE_SYNTH = 1;
const NODE_FILTER = 2;
const NODE_REVERB = 3;
const NODE_MASTER = 4;

export type EngineCommand =
  | {
      readonly type: "note_on";
      readonly note: number;
      readonly velocity: number;
    }
  | { readonly type: "note_off"; readonly note: number }
  | { readonly type: "set_cutoff"; readonly hz: number }
  | {
      readonly type: "set_param";
      readonly nodeId: number;
      readonly param: string;
      readonly value: number;
    }
  | { readonly type: "reset" };

class ModularGraphProcessor extends AudioWorkletProcessor {
  private graph: WasmModularGraph | null = null;
  private view: PlanarRenderView | null = null;
  private queued: EngineCommand[] = [];
  private cutoffIdx = -1;
  private blocks = 0;

  constructor(options?: AudioWorkletNodeOptions) {
    super();
    const wasmBytes = options?.processorOptions?.wasmBytes as
      | ArrayBuffer
      | undefined;
    this.port.onmessage = (ev: MessageEvent<EngineCommand>) => {
      if (!this.graph) {
        this.queued.push(ev.data);
        return;
      }
      this.apply(ev.data);
    };
    if (wasmBytes) void this.init(wasmBytes);
  }

  private async init(wasmBytes: ArrayBuffer): Promise<void> {
    try {
      const wasm = await initWasm({ module_or_path: wasmBytes });
      const g = new WasmModularGraph(sampleRate);
      g.spawn_node(NODE_SYNTH, "PolySynth");
      g.spawn_node(NODE_FILTER, "ZdfFilter");
      g.spawn_node(NODE_REVERB, "Reverb");
      g.spawn_node(NODE_MASTER, "MasterBus");
      g.connect_nodes(NODE_SYNTH, "out", NODE_FILTER, "in");
      g.connect_nodes(NODE_FILTER, "out", NODE_REVERB, "in");
      g.connect_nodes(NODE_REVERB, "out", NODE_MASTER, "in");
      g.set_master_output(NODE_MASTER);

      this.cutoffIdx = g.resolve_param_index(NODE_FILTER, "cutoff");
      g.set_node_parameter(NODE_FILTER, "cutoff", 2_400);
      g.set_node_parameter(NODE_FILTER, "resonance", 0.35);
      g.set_node_parameter(NODE_REVERB, "mix", 0.22);

      this.graph = g;
      this.view = new PlanarRenderView(g, wasm.memory);
      for (const cmd of this.queued) this.apply(cmd);
      this.queued = [];
      this.port.postMessage({
        type: "ready",
        nodeCount: g.node_count(),
        latencySamples: g.total_latency_samples(),
      });
    } catch (err) {
      this.port.postMessage({ type: "error", message: String(err) });
    }
  }

  private apply(cmd: EngineCommand): void {
    const g = this.graph;
    if (!g) return;
    switch (cmd.type) {
      case "note_on":
        g.note_on(NODE_SYNTH, 0, cmd.note, cmd.velocity, 0);
        break;
      case "note_off":
        g.note_off(NODE_SYNTH, 0, cmd.note, 0);
        break;
      case "set_cutoff":
        if (this.cutoffIdx >= 0)
          g.set_node_parameter_fast(NODE_FILTER, this.cutoffIdx, cmd.hz);
        break;
      case "set_param":
        g.set_node_parameter(cmd.nodeId, cmd.param, cmd.value);
        break;
      case "reset":
        g.reset();
        this.cutoffIdx = g.resolve_param_index(NODE_FILTER, "cutoff");
        break;
    }
  }

  override process(
    _inputs: Float32Array[][],
    outputs: Float32Array[][],
  ): boolean {
    const out = outputs[0];
    const outL = out?.[0];
    if (!outL) return true;
    const outR = out[1] ?? outL;

    if (!this.view || !this.graph) {
      outL.fill(0);
      outR.fill(0);
      return true;
    }
    this.view.renderInto(outL, outR);

    this.blocks += 1;
    if ((this.blocks & 7) === 0) {
      this.port.postMessage({
        type: "meters",
        peakL: this.graph.peak_left(),
        peakR: this.graph.peak_right(),
        rms: this.graph.rms_level(),
        activeVoices: this.graph.active_voice_count(),
      });
    }
    return true;
  }
}

registerProcessor("modular-graph-processor", ModularGraphProcessor);
```

### Main-Thread Loader (`main.ts`)

```ts
import { installWorkletPolyfills } from "tonband/worklet";

export async function bootModularSynth(): Promise<AudioWorkletNode> {
  // Standard ESM / import-map resolution (for Vite `?url` or Webpack `new URL(...)`, see Section 7).
  const wasmUrl = import.meta.resolve("tonband/tonband_wasm_bg.wasm");
  const wasmResp = await fetch(wasmUrl);
  if (!wasmResp.ok)
    throw new Error(`Failed to fetch WASM: HTTP ${wasmResp.status}`);
  const wasmBytes = await wasmResp.arrayBuffer();

  const ctx = new AudioContext({ latencyHint: "interactive" });
  await installWorkletPolyfills(ctx);
  await ctx.audioWorklet.addModule(
    new URL("./synth.worklet.js", import.meta.url),
  );

  const node = new AudioWorkletNode(ctx, "modular-graph-processor", {
    numberOfInputs: 0,
    numberOfOutputs: 1,
    outputChannelCount: [2],
    processorOptions: { wasmBytes },
  });

  await new Promise<void>((resolve, reject) => {
    const timer = window.setTimeout(
      () => reject(new Error("Worklet ready timeout")),
      8_000,
    );
    node.port.onmessage = (
      ev: MessageEvent<{ type: string; message?: string }>,
    ) => {
      if (ev.data.type === "ready") {
        window.clearTimeout(timer);
        resolve();
      } else if (ev.data.type === "error") {
        window.clearTimeout(timer);
        reject(new Error(ev.data.message ?? "Worklet init failed"));
      }
    };
    node.connect(ctx.destination);
  });

  await ctx.resume();
  node.port.postMessage({ type: "note_on", note: 60, velocity: 0.85 });
  node.port.postMessage({ type: "set_cutoff", hz: 3_600 });
  return node;
}
```

### `WasmModularGraph` / `WasmAudioEngine` API Reference

| Method / Function                              | Signature                                                                                                      | Behavior                                                                                                                                                                                                                                                                        |
| :--------------------------------------------- | :------------------------------------------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `new`                                          | `new WasmModularGraph(sampleRate: number)`                                                                     | Creates a stereo graph clamped to `8000..=192000 Hz` with pre-allocated buffer pools                                                                                                                                                                                            |
| `wasm_linear_memory`                           | `wasm_linear_memory(): WebAssembly.Memory \| undefined`                                                        | Returns the active WASM memory handle (also returned as `(await initWasm(...)).memory`)                                                                                                                                                                                         |
| `list_available_modules_json`                  | `list_available_modules_json(): string`                                                                        | JSON array of all registered `tonband` modules (`name`, `category`, `aliases`)                                                                                                                                                                                                  |
| `module_descriptor_json`                       | `module_descriptor_json(moduleType: string): string`                                                           | JSON port and parameter schema (`min`, `max`, `default`, `unit`) for `moduleType`; throws if `moduleType` is unknown                                                                                                                                                            |
| `spawn_node` / `despawn_node`                  | `spawn_node(nodeId, moduleType): boolean` / `despawn_node(nodeId): boolean`                                    | Spawns (`spawn_node` throws on unknown `moduleType` or topology error) or removes (`despawn_node` returns `false` if absent) a node and recompiles topology                                                                                                                     |
| `connect_nodes` / `disconnect_nodes`           | `connect_nodes(fromId, fromPort, toId, toPort): boolean` / `disconnect_nodes(...): boolean`                    | Adds or removes an audio/MIDI cable; both throw if either node ID or port name is invalid or topology compilation fails (`disconnect_nodes` returns `false` when no matching cable existed)                                                                                     |
| `connect_modulation` / `disconnect_modulation` | `connect_modulation(srcId, srcPort, dstId, dstParam, amount): boolean` / `disconnect_modulation(...): boolean` | Adds or removes a parameter modulation binding; `connect_modulation` throws on non-finite `amount`, unspawned node, out-of-bounds `srcPort`, unknown `dstParam`, or topology error                                                                                              |
| `set_master_output`                            | `set_master_output(nodeId: number): boolean`                                                                   | Routes `nodeId` to the stereo master output                                                                                                                                                                                                                                     |
| `resolve_param_index`                          | `resolve_param_index(nodeId: number, paramName: string): number`                                               | Resolves `paramName` to its dense O(1) index (`-1` if not found)                                                                                                                                                                                                                |
| `set_node_parameter_fast`                      | `set_node_parameter_fast(nodeId, paramIndex, value): boolean`                                                  | Updates parameter `paramIndex` in O(1) with zero string encodings or allocations                                                                                                                                                                                                |
| `set_node_parameter` / `get_node_parameter`    | `set_node_parameter(id, name, val): boolean` / `get_node_parameter(id, name): number \| undefined`             | Reads or updates a parameter by name (ignores `NaN`/`Infinity`)                                                                                                                                                                                                                 |
| `load_sample_pcm`                              | `load_sample_pcm(nodeId, rootNote, pcmInterleaved, sampleRate, ch): boolean`                                   | Loads interleaved `f32` PCM (`1..=8` ch) into `Sampler`, `Convolution`, `Granular`, or `Wavetable`; throws if `nodeId` is unspawned, `rootNote > 127`, `ch` is outside `1..=8`, `pcmInterleaved` is empty or not a multiple of `ch`, or `sampleRate` is non-positive/non-finite |
| `note_on` / `note_off` / `all_notes_off`       | `note_on(nodeId, ch, note, vel, frameOffset): boolean`                                                         | Sample-accurate MIDI note injection and voice release                                                                                                                                                                                                                           |
| `control_change` / `pitch_bend`                | `control_change(id, ch, cc, val, ofs)` / `pitch_bend(id, ch, bend, ofs)`                                       | Sample-accurate MIDI CC and pitch-bend (`-1.0..=1.0`) injection                                                                                                                                                                                                                 |
| `render_planar_in_place`                       | `render_planar_in_place(frames: number): number`                                                               | Zero-alloc render into WASM linear memory (`planar_left_ptr()`, `planar_right_ptr()`)                                                                                                                                                                                           |
| `max_planar_frames`                            | `max_planar_frames(): number`                                                                                  | Maximum stereo frames per `render_planar_in_place` call (`4096`)                                                                                                                                                                                                                |
| `render_planar_block`                          | `render_planar_block(leftOut, rightOut): number`                                                               | Copies rendered planar stereo frames into caller `Float32Array` buffers                                                                                                                                                                                                         |
| `render_interleaved_block`                     | `render_interleaved_block(frames: number): Float32Array`                                                       | Renders interleaved `[L0, R0, L1, R1, ...]` stereo PCM (auto-chunks large frame counts)                                                                                                                                                                                         |
| `active_voice_count` / `node_active_voices`    | `active_voice_count(): number` / `node_active_voices(nodeId): number`                                          | Active voice count across the graph or on a single node                                                                                                                                                                                                                         |
| `peak_left` / `peak_right` / `rms_level`       | `peak_left(): number` / `peak_right(): number` / `rms_level(): number`                                         | Peak linear amplitude and block RMS of the latest rendered block                                                                                                                                                                                                                |
| `total_latency_samples` / `reset`              | `total_latency_samples(): number` / `reset(): void`                                                            | Compensated graph latency (PDC) in samples and deterministic DSP state reset                                                                                                                                                                                                    |

---

## 5. Guide 2: Embedding `tonalang` (`WasmAudioRuntime` & Compiler SDK)

### Compiler, Autocomplete, Scrubbing, and Offline WAV/FLAC Helpers

| Function                                  | Signature                                                                                 | Behavior                                                                                                                                                                               |
| :---------------------------------------- | :---------------------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `validate_tona_script_json`               | `(source: string): string`                                                                | Compiles `source` and returns JSON `{ ok, bpm, loop_length_beats, node_count, event_count, diagnostics }`                                                                              |
| `get_tona_script_completions_json`        | `(code: string, cursorUtf8ByteOffset: number): string`                                    | Context-aware autocomplete items as JSON `[{ label, kind, detail }]` (clamps and snaps UTF-8 boundaries)                                                                               |
| `format_tona_script_wasm`                 | `(source: string): string`                                                                | Formats `.tona` code into canonical `SPEC.md` style                                                                                                                                    |
| `format_tona_script_fix_wasm`             | `(source: string): string`                                                                | Rewrites deprecated `.tona` spellings into canonical syntax and formats                                                                                                                |
| `scrub_tona_value_in_source_wasm`         | `(source: string, startByte: number, endByte: number, newText: string): string`           | Surgically replaces a numeric/unit literal or `#tag` span while preserving comments and layout (throws on invalid span or value)                                                       |
| `render_tona_script_offline_wav16_wasm`   | `(source: string, durationSecs: number, sampleRate: number): Uint8Array`                  | One-call offline stereo render (`<= 600 s`, clamped to `8_000..=192_000 Hz`) encoded as 16-bit PCM WAV (throws on compile or invalid-config errors)                                    |
| `render_tona_script_offline_flac_wasm`    | `(source: string, durationSecs: number, sampleRate: number): Uint8Array`                  | One-call offline stereo render (`<= 600 s`, `8_000..=96_000 Hz`) encoded as lossless 16-bit FLAC (throws on out-of-range sample rate, non-positive/non-finite args, or compile errors) |
| `encode_pcm_to_wav16_wasm`                | `(left: Float32Array, right: Float32Array, sampleRate: number): Uint8Array`               | Encodes planar mono (`right` empty) or stereo (`right` non-empty, zero-padding shorter channel) `f32` PCM into 16-bit PCM WAV                                                          |
| `encode_flac` / `encode_pcm_to_flac_wasm` | `(left: Float32Array, right: Float32Array, sampleRate: number, bits: number): Uint8Array` | Encodes planar mono (`right` empty) or stereo `f32` PCM at `1..=96_000 Hz` into lossless `8`/`16`/`24`-bit FLAC (returns empty `Uint8Array` if out of bounds)                          |
| `compute_peaks_csv_wasm`                  | `(ch0: Float32Array, ch1: Float32Array, bucketCount: number): string`                     | Computes comma-separated normalized peak amplitudes (`0.0000..1.0000`) across `bucketCount` bins (`64` when `0`) from mono or stereo planar channels                                   |

### `WasmAudioRuntime` Key Methods

| Category                | Methods & Signatures                                                                                                                                                                                                                                                                                                                                                          |
| :---------------------- | :---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Lifecycle & load**    | `new WasmAudioRuntime(sampleRate: number)`, `load_script(source): string`, `load_script_quantized(source, quantizeBars): string`, `pending_bar_swap_beat(): number`, `register_sample_pcm(name, pcm, sampleRate, channels): boolean`, `free()`                                                                                                                                |
| **Rendering**           | `render_planar_in_place(frames): number`, `planar_left_ptr(): number`, `planar_right_ptr(): number`, `max_planar_frames(): number` (`4096`), `render_planar_block(leftOut, rightOut): number`, `render_interleaved_block(frames): Float32Array` (auto-chunks `> 4096` frames)                                                                                                 |
| **Song introspection**  | `list_tracks_json(): string` (`[{ name, module_type, is_generator, is_return_bus, muted, soloed, gain, fx_count }]`), `list_sections_json(): string` (`[{ index, name, start_beat, duration_beats, duration_bars, time_scale, active_tracks }]`), `list_macros_json(): string` (`[{ name, value, targets: [{ target_node, target_param, min_value, max_value, scaling }] }]`) |
| **Macros & parameters** | `set_macro_value(macroName, value01): boolean` (zero-alloc), `get_macro_value(macroName): number \| undefined`, `set_node_parameter(nodeName, paramName, value): boolean`, `set_track_solo(trackName, solo): boolean`                                                                                                                                                         |
| **Scenes & live FX**    | `set_launch_quantize_token(token: string): void` (`"1/4"`, `"1bar"`, `"2bars"`, `"none"`), `launch_scene(sectionName, immediate): boolean`, `morph_to_section(sectionName, bars): number` (throws if unknown), `trigger_punch_in_fx(fxSlug, active, intensity): void` (throws if unknown), `clear_all_punch_in_pads(): void`                                                  |
| **Transport**           | `set_playing(playing): void`, `set_bpm(bpm): void`, `bpm(): number`, `current_beat(): number`, `set_loop(startBeat, lengthBeats): void`, `seek_to_beat_warm(targetBeat, preRollBeats): void`, `set_metronome(enabled, volumeDb): void`                                                                                                                                        |
| **Telemetry**           | `capture_telemetry_in_place(): number` (`768`), `telemetry_f32_ptr(): number`, `telemetry_f32_len(): number` (`768`), `telemetry_manifest_json(): string`, `set_selected_telemetry_track(trackName): boolean`, `reset_loudness_meter(): void`, `capture_telemetry_json(): string`                                                                                             |

### Zero-Allocation Binary Telemetry Layout (`BINARY_TELEMETRY_F32_LEN = 768`)

`rt.capture_telemetry_in_place()` writes a fixed `768`-float (`3,072`-byte) buffer at `rt.telemetry_f32_ptr()` with zero Rust heap allocations. Slot indices in `[464..608]` match the arrays returned by `rt.telemetry_manifest_json()`:

| `f32` Slice   | Length | Contents                                                                                                               |
| :------------ | -----: | :--------------------------------------------------------------------------------------------------------------------- |
| `[0]` / `[1]` |      2 | `current_beat`, `bpm`                                                                                                  |
| `[2]`..`[4]`  |      3 | `peak_l`, `peak_r`, `rms` (linear amplitude)                                                                           |
| `[5]`         |      1 | `pending_bar_swap_beat` (`-1.0` when no quantized hot-reload is queued)                                                |
| `[6]` / `[7]` |      2 | `loop_start_beat`, `loop_length_beats`                                                                                 |
| `[8]`         |      1 | Stereo Pearson `phase_correlation` in `[-1.0, +1.0]`                                                                   |
| `[9]`..`[11]` |      3 | ITU-R BS.1770-4 `momentary_lufs` (400 ms), `short_term_lufs` (3 s), `integrated_lufs` (`-70..+6`)                      |
| `[12..140]`   |    128 | Mono oscilloscope waveform (`[-1.0, 1.0]`)                                                                             |
| `[140..268]`  |    128 | Left-channel oscilloscope waveform (`[-1.0, 1.0]`)                                                                     |
| `[268..396]`  |    128 | Right-channel oscilloscope waveform (`[-1.0, 1.0]`)                                                                    |
| `[396..460]`  |     64 | Normalized master FFT spectrum bins (`[0.0, 1.0]`)                                                                     |
| `[460..464]`  |      4 | Counts: `track_meter_count` (`<=32`), `comp_gr_count` (`<=16`), `mod_arc_count` (`<=16`), `active_span_count` (`<=32`) |
| `[464..528]`  |     64 | Up to 32 per-track/return `[peak_l, peak_r]` pairs (stride `2`)                                                        |
| `[528..544]`  |     16 | Up to 16 compressor/limiter gain-reduction values in dB                                                                |
| `[544..608]`  |     64 | Up to 16 live modulation arc tuples `[base_value, current_value, depth, excursion]` (stride `4`)                       |
| `[608..672]`  |     64 | 64-bin log-spaced (`20 Hz..20 kHz`) post-EQ FFT for `set_selected_telemetry_track`                                     |
| `[672..768]`  |     96 | Up to 32 active `.tona` source spans `[start_byte, end_byte, until_beat]` (stride `3`)                                 |

### Live `WasmAudioRuntime` Worklet with Ping-Pong Telemetry

If `load_script_quantized(source, 1.0)` receives invalid syntax, it throws an error while keeping the last-known-good graph playing without a dropout; when valid, existing synth and reverb tails ring out and the updated pattern schedule enters on the next bar boundary:

```ts
import initWasm, { WasmAudioRuntime } from "tonband";
import { BINARY_TELEMETRY_F32_LEN, PlanarRenderView } from "tonband/worklet";

export type RuntimeCommand =
  | {
      readonly type: "load_script";
      readonly source: string;
      readonly quantizeBars: number;
    }
  | { readonly type: "set_playing"; readonly playing: boolean }
  | {
      readonly type: "set_macro";
      readonly name: string;
      readonly value: number;
    }
  | {
      readonly type: "morph_section";
      readonly name: string;
      readonly bars: number;
    }
  | {
      readonly type: "set_param";
      readonly node: string;
      readonly param: string;
      readonly value: number;
    }
  | { readonly type: "recycle_telemetry"; readonly buffer: ArrayBuffer };

class TonaProcessor extends AudioWorkletProcessor {
  private memory: WebAssembly.Memory | null = null;
  private runtime: WasmAudioRuntime | null = null;
  private view: PlanarRenderView | null = null;
  private telemetryPool: ArrayBuffer[] = [
    new ArrayBuffer(BINARY_TELEMETRY_F32_LEN * 4),
    new ArrayBuffer(BINARY_TELEMETRY_F32_LEN * 4),
  ];
  private blocks = 0;

  constructor(options?: AudioWorkletNodeOptions) {
    super();
    const wasmBytes = options?.processorOptions?.wasmBytes as
      | ArrayBuffer
      | undefined;
    const initialSource = String(
      options?.processorOptions?.initialSource ?? "",
    );
    this.port.onmessage = (ev: MessageEvent<RuntimeCommand>) =>
      this.onCommand(ev.data);
    if (wasmBytes) void this.bootstrap(wasmBytes, initialSource);
  }

  private async bootstrap(
    wasmBytes: ArrayBuffer,
    initialSource: string,
  ): Promise<void> {
    const wasm = await initWasm({ module_or_path: wasmBytes });
    const rt = new WasmAudioRuntime(sampleRate);
    if (initialSource.trim().length > 0)
      rt.load_script_quantized(initialSource, 0);
    this.memory = wasm.memory;
    this.runtime = rt;
    this.view = new PlanarRenderView(rt, wasm.memory);
    this.port.postMessage({
      type: "ready",
      bpm: rt.bpm(),
      tracksJson: rt.list_tracks_json(),
      sectionsJson: rt.list_sections_json(),
      macrosJson: rt.list_macros_json(),
      manifestJson: rt.telemetry_manifest_json(),
    });
  }

  private onCommand(cmd: RuntimeCommand): void {
    if (cmd.type === "recycle_telemetry") {
      this.telemetryPool.push(cmd.buffer);
      return;
    }
    const rt = this.runtime;
    if (!rt) return;
    switch (cmd.type) {
      case "load_script":
        try {
          const summaryJson = rt.load_script_quantized(
            cmd.source,
            cmd.quantizeBars,
          );
          this.port.postMessage({
            type: "script_loaded",
            summaryJson,
            pendingBarSwapBeat: rt.pending_bar_swap_beat(),
          });
        } catch (err) {
          this.port.postMessage({ type: "script_error", error: String(err) });
        }
        break;
      case "set_playing":
        rt.set_playing(cmd.playing);
        break;
      case "set_macro":
        rt.set_macro_value(cmd.name, cmd.value);
        break;
      case "morph_section":
        rt.morph_to_section(cmd.name, cmd.bars);
        break;
      case "set_param":
        rt.set_node_parameter(cmd.node, cmd.param, cmd.value);
        break;
    }
  }

  override process(
    _inputs: Float32Array[][],
    outputs: Float32Array[][],
  ): boolean {
    const out = outputs[0];
    const outL = out?.[0];
    if (!outL) return true;
    const outR = out[1] ?? outL;

    if (!this.view || !this.runtime || !this.memory) {
      outL.fill(0);
      outR.fill(0);
      return true;
    }
    this.view.renderInto(outL, outR);

    this.blocks += 1;
    if (this.blocks % 6 === 0) {
      const buf = this.telemetryPool.pop();
      if (buf) {
        const len = this.runtime.capture_telemetry_in_place();
        const src = new Float32Array(
          this.memory.buffer,
          this.runtime.telemetry_f32_ptr(),
          len,
        );
        new Float32Array(buf, 0, len).set(src);
        this.port.postMessage({ type: "telemetry", buffer: buf }, [buf]);
      }
    }
    return true;
  }
}

registerProcessor("tona-live-processor", TonaProcessor);
```

For 60 FPS knob or literal scrubbing in a code editor, send `{ type: "set_param", node, param, value }` and update the displayed text via `scrub_tona_value_in_source_wasm(...)` during pointer drag (`input`), then commit once on pointer release (`change`) with `load_script_quantized(source, 1.0)`.

---

## 6. Node.js & Adaptive Game Music (`tonband`)

In Node.js (`>= 20`), importing `"tonband"` loads `tonband_wasm_bg.wasm` synchronously from disk via `node:fs` + `initSync`, and `await init()` returns `{ memory }` so shared browser/Node code uses the same startup sequence. Always call `.free()` on `WasmModularGraph` and `WasmAudioRuntime` instances when finished.

```js
import { writeFileSync } from "node:fs";
import init, {
  WasmAudioRuntime,
  get_tona_script_completions_json,
  render_tona_script_offline_flac_wasm,
  validate_tona_script_json,
} from "tonband";
import {
  PlanarRenderView,
  encodeWavFloat32,
  encodeWavPcm16,
} from "tonband/worklet";

const wasm = await init();
const sampleRate = 48_000;

const check = JSON.parse(validate_tona_script_json(scoreSource));
if (!check.ok) throw new Error(JSON.stringify(check.diagnostics));

// Editor autocomplete at a 0-based UTF-8 byte offset
const draft = "lead = ";
const completions = JSON.parse(
  get_tona_script_completions_json(draft, Buffer.byteLength(draft, "utf8")),
);

// Inspect tracks, sections, and macros, modulate macros live, and morph scenes
const rt = new WasmAudioRuntime(sampleRate);
rt.load_script_quantized(scoreSource, 0);
const tracks = JSON.parse(rt.list_tracks_json());
const sections = JSON.parse(rt.list_sections_json());
const macros = JSON.parse(rt.list_macros_json());

rt.set_launch_quantize_token("1bar");
rt.launch_scene(sections[0].name, true);
rt.set_macro_value("intensity", 0.85);
const currentIntensity = rt.get_macro_value("intensity");
if (sections[1]) rt.morph_to_section(sections[1].name, 1.0);

const view = new PlanarRenderView(rt, wasm.memory);
const interleaved = new Float32Array(sampleRate * 4 * 2);
view.renderInterleavedInto(interleaved);
writeFileSync("score_pcm16.wav", encodeWavPcm16(interleaved, sampleRate));
writeFileSync("score_f32.wav", encodeWavFloat32(interleaved, sampleRate));
writeFileSync(
  "score.flac",
  render_tona_script_offline_flac_wasm(scoreSource, 4.0, sampleRate),
);
view.invalidate();
rt.free();
```

Run all three Node.js examples and the Vitest SDK suite:

```bash
node examples/node_embedding/audio_engine_node.mjs /tmp/audio_engine_node.wav
node examples/node_embedding/tona_node.mjs /tmp/tona_node_out
node examples/node_embedding/adaptive_game_music.mjs /tmp/adaptive_game_music_out
npx vitest run src/worker/node_wasm_sdk.test.ts
```

---

## 7. Bundler Integration (Vite, Webpack 5, esbuild, Electron)

- **Vite**: Import the binary URL with `import wasmUrl from "tonband/tonband_wasm_bg.wasm?url"` and the worklet script with `import workletUrl from "./synth.worklet.ts?worker&url"`, then call `installWorkletPolyfills(ctx)`, `ctx.audioWorklet.addModule(workletUrl)`, and `fetch(wasmUrl)`. If dev pre-bundling rewrites WASM URLs, add `optimizeDeps: { exclude: ["tonband"] }` in `vite.config.ts`.
- **Webpack 5**: `new URL("tonband/tonband_wasm_bg.wasm", import.meta.url)` and `ctx.audioWorklet.addModule(new URL("./synth.worklet.js", import.meta.url))` emit static assets directly without extra loaders.
- **esbuild**: Bundle `synth.worklet.ts` as a separate `--format=esm --bundle` entrypoint and configure `--loader:.wasm=file` (or copy `node_modules/tonband/tonband_wasm_bg.wasm` into your static asset directory).
- **Electron**: Renderer `AudioWorklet` code uses the browser flow; main and utility processes import `"tonband"` directly via the synchronous Node.js entrypoint.

---

## 8. Runnable Browser & Node.js Examples

- **[`examples/web_embedding/audio_engine_worklet/`](../examples/web_embedding/audio_engine_worklet/index.html)** — `WasmModularGraph` (`PolySynth` -> `ZdfFilter` -> `Reverb` -> `MasterBus`) running in an `AudioWorkletProcessor` with zero-allocation planar views, O(1) indexed parameter updates, MIDI note buttons, oscilloscope, and voice/latency/peak meters.
- **[`examples/web_embedding/tona_live_embed/`](../examples/web_embedding/tona_live_embed/index.html)** — `WasmAudioRuntime` live-coding editor with bar-quantized hot-reload, last-known-good continuity on syntax errors, parameter scrubbing, compiler diagnostics, WAV/FLAC export, and 60 FPS binary telemetry.
- **[`examples/node_embedding/adaptive_game_music.mjs`](../examples/node_embedding/adaptive_game_music.mjs)** — Multi-scene `#explore` -> `#combat` -> `#victory` adaptive game score driving `list_tracks_json`, `list_sections_json`, `list_macros_json`, `set_macro_value`, `morph_to_section`, `PlanarRenderView`, `encodeWavPcm16`, and `encode_flac`.

Run the automated Chromium Playwright suite against the browser demos:

```bash
npm run build:wasm:embed && npm run build:embed
npx playwright test e2e/web_embedding_examples.spec.ts
```
