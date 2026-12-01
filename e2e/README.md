# Browser End-to-End Tests (`e2e/`)

Playwright Chromium end-to-end test suites verifying [`Tona`](../tona/README.md), [`TonaRack`](../crates/tonarack/README.md) WebGL2/WebGPU builds, Web Worker + OPFS offline persistence, multi-client WebSocket collaboration, and [`examples/web_embedding/`](../examples/web_embedding/README.md) `AudioWorklet` demos.

## Suites

- `web_embedding_examples.spec.ts` — Verifies both standalone `AudioWorklet` embedding demos (`WasmModularGraph` and `WasmAudioRuntime`).
- `full_studio_e2e.spec.ts` & `m25_full_daw_hookup.spec.ts` — Full studio transport, code editor, mixer, and piano roll workflows.
- `collab_multi_client.spec.ts` — Multi-client `#<hash>` WebSocket Span-OT synchronization.
- `offline_studio_worker.spec.ts` & `web_audio_resume.spec.ts` — Service Worker / Web Worker offline boot and `AudioContext` resume lifecycle.
- `sampler_reverse_boundary.spec.ts` — Sampler reverse slice playback boundary checks.
- `tonarack_and_tona_browser_screenshots.spec.ts` — Visual regression and headless browser render checks.
- `m39_full_daw_release_e2e.spec.ts` & `m40_optimal_daw_e2e.spec.ts` — Release DAW verification covering `.wasm` `ETag` `304` caching, HTML5 OS file drag-and-drop, Export Studio, `Cmd+K` Command Palette, Web `TonaWasmDspPluginHost` + `kIsWeb` gating, brand-free UI semantics, and responsive multi-viewport rendering.

## Running

```bash
# Type-check all Playwright specs
tsc -p e2e/tsconfig.json --noEmit

# Run the web embedding E2E suite
npx playwright test e2e/web_embedding_examples.spec.ts --workers=1
```
