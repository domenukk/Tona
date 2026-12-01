# Web Embedding Examples (`examples/web_embedding/`)

Self-contained browser examples showing how to embed the `tonband` modular synthesizer and the `tonalang` live runtime inside an `AudioWorkletProcessor` using [`crates/tonband-wasm`](../../crates/tonband-wasm/README.md) (`tonband` and `tonband/worklet` on npm).

See [`docs/web_embedding.md`](../../docs/web_embedding.md) for the full architecture guide and [`pkg/README.md`](./pkg/README.md) for npm installation and bundler configuration.

## Examples

1. **[`audio_engine_worklet/`](./audio_engine_worklet/index.html)** — Runs a `PolySynth -> ZdfFilter -> Reverb -> MasterBus` modular DSP graph (`WasmModularGraph`) inside an `AudioWorkletProcessor` via `PlanarRenderView` (`tonband/worklet`), with O(1) indexed parameter updates (`set_node_parameter_fast`), transferable ping-pong scope buffers, note pads, oscilloscope view, and voice/peak/latency meters.
2. **[`tona_live_embed/`](./tona_live_embed/index.html)** — Runs `WasmAudioRuntime` inside an `AudioWorkletProcessor` via `PlanarRenderView` with `validate_tona_script_json` and `format_tona_script_wasm`, initialized from [`starter_patch.tona`](./tona_live_embed/starter_patch.tona), featuring bar-quantized hot-reload, uninterrupted playback on syntax errors, live parameter scrubbers, diagnostics display, 768-float binary telemetry (`capture_telemetry_in_place`), and in-browser WAV and lossless FLAC export.
3. **[`shared/worklet_polyfills.ts`](./shared/worklet_polyfills.ts)** — Thin local re-export of `tonband/worklet` (`buildWorkletPolyfillDataUrl`, `installWorkletPolyfills`, and binary telemetry layout constants) compiled from [`src/sdk/worklet.ts`](../../src/sdk/worklet.ts).

## Building & Running Locally

```bash
npm run build:wasm:embed
npm run build:embed
TONA_WASM_PORT=8090 python3 scripts/serve_wasm.py
```

Open either demo in a browser:

- `http://127.0.0.1:8090/examples/web_embedding/audio_engine_worklet/index.html`
- `http://127.0.0.1:8090/examples/web_embedding/tona_live_embed/index.html`

## Verification

```bash
tsc -p examples/web_embedding/tsconfig.json --noEmit
python3 scripts/lint_hygiene.py
npx playwright test e2e/web_embedding_examples.spec.ts --workers=1
```
