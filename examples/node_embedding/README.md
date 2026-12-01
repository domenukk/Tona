# Node.js Embedding Examples (`examples/node_embedding/`)

Runnable Node.js (`>= 20`) examples showing how to embed `tonband` (`WasmModularGraph`, `WasmAudioRuntime`, compiler/autocomplete helpers, and FLAC export) alongside `tonband/worklet` (`PlanarRenderView` and `encodeWavPcm16`) in CLI tools, game asset pipelines, Electron processes, and local servers.

## Examples

1. **[`audio_engine_node.mjs`](./audio_engine_node.mjs)** — Patches a `PolySynth -> ZdfFilter -> Reverb -> MasterBus` modular DSP graph, resolves the filter cutoff parameter index once (`resolve_param_index`), automates cutoff per block (`set_node_parameter_fast`), renders zero-allocation blocks through `PlanarRenderView`, and writes a 16-bit stereo `.wav` via `encodeWavPcm16`.
2. **[`tona_node.mjs`](./tona_node.mjs)** — Formats and validates `.tona` source (`format_tona_script_wasm`, `validate_tona_script_json`), queries context-aware editor completions (`get_tona_script_completions_json`), renders real-time `WasmAudioRuntime` blocks through `PlanarRenderView` across a bar-quantized hot-reload (`load_script_quantized`), and writes both real-time and offline `.wav` and lossless `.flac` renders (`encodeWavPcm16`, `encode_flac`, `render_tona_script_offline_wav16_wasm`, `render_tona_script_offline_flac_wasm`).
3. **[`adaptive_game_music.mjs`](./adaptive_game_music.mjs)** — Loads a multi-section `#explore` -> `#combat` -> `#victory` game soundtrack, inspects tracks, sections, and macros dynamically (`list_tracks_json`, `list_sections_json`, `list_macros_json`), modulates `intensity` and `space` macros in real time (`set_macro_value`), transitions between scenes smoothly with `morph_to_section`, renders through `PlanarRenderView`, and exports `.wav` and lossless `.flac` files.

## Building & Running

```bash
npm run build:wasm:embed

node examples/node_embedding/audio_engine_node.mjs
node examples/node_embedding/tona_node.mjs
node examples/node_embedding/adaptive_game_music.mjs
```

Pass an explicit output file (`audio_engine_node.mjs <out.wav>`) or directory (`tona_node.mjs <dir>`, `adaptive_game_music.mjs <dir>`) to write to a specific location instead of the OS temporary directory.

## Automated Verification

```bash
npx vitest run src/worker/node_wasm_sdk.test.ts
```
