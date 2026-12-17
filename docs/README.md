# Tona Documentation

Technical documentation for **Tondaw** ([`tona/`](../tona/README.md), [live web app](https://domenukk.github.io/tona/)), **TonaRack** ([`crates/tonarack/`](../crates/tonarack/README.md), [live web synth](https://domenukk.github.io/tona/modular_synth.html)), the **Tona** language &amp; `tona-render` ([`crates/tonalang/`](../crates/tonalang/README.md)), **`tonband`** ([`crates/tonband/`](../crates/tonband/README.md)), and **`vut`** ([`crates/vut/`](../crates/vut/README.md)).

## Guides & References

- **[Building Your First Tune (UI & Code)](./getting_started_tune.md)**: Step-by-step walkthrough for creating, arranging, mixing, and exporting a track from scratch in both the **Tondaw** visual studio and plain-text **`.tona`** code.
- **[VUT UI Toolkit Landing Page & Showcase](./vut/index.html)** & **[`vut` README](../crates/vut/README.md)**: Cross-platform Bevy `0.20` + `#![no_std]` UI toolkit (`vut`, `vut-core`, `vut-derive`, `vut-audio`) with Dual-Kawase frosted glass, 5-layer OKLCH theming, docking windows, multi-touch, and `AccessKit`.
- **[Web & Node.js Embedding Guide (`tonband` & `tonband/worklet`)](./web_embedding.md)**: Embedding `WasmModularGraph`, `WasmAudioRuntime`, `PlanarRenderView`, and `installWorkletPolyfills` in browser `AudioWorklet` apps ([`examples/web_embedding/`](../examples/web_embedding/README.md)), games, and Node.js scripts ([`examples/node_embedding/`](../examples/node_embedding/README.md)).
- **[WebAssembly Bundles, Profiles, and Size Budgets](./web_bundles.md)**: Required WASM toolchain, `wasm-release` vs `release` Cargo profile settings, measured `.wasm`, `.gz`, and `.br` sizes, and enforced per-bundle byte caps.
- **[`tona-render` CLI Reference](./tona_render.md)**: Offline `.wav` / `.flac` / `.mp3` / `.ogg` export, `--target-lufs` normalization, `--analyze` and `--listen` reports, `--solo` / `--stems` / `--export-instruments` / `--export-melody`, beat windows, presets, and `--video` GPU shader export.
- **[System Architecture](./architecture.md)** & **[Engine Architecture](../engine_architecture.md)**: Audio graph scheduling, buffer pooling, parallel DAG execution, plugin delay compensation, binary shared-memory plugin IPC, and Bevy ECS synchronization.
- **[Tona Language Specification](../crates/tonalang/SPEC.md)** & **[Formal Grammar](../crates/tonalang/GRAMMAR.md)**: Normative language syntax, pattern transforms, timing semantics, and standard library reference.
- **[Agent & Sound Engineering Skills (`skills/tona/`)](../skills/tona/SKILL.md)** & **[Skills Index](../skills/README.md)**: Tested guides for `.tona` authoring, sound design, drum programming, mixing, mastering, audio QA, live DJ performance, slicing, and DSP module authoring.
- **[Examples Index](../examples/README.md)**: Catalog of standalone `.tona` compositions, the 11-movement multi-file suite, 22 GPU shader demos, Rust embedding examples, Node.js scripts, and browser `AudioWorklet` demos.
- **[DSP Modules](./modules)** & **[Generated Reference Tables](./reference/modules.md)**: Per-module port, parameter, diagnostic code, and shader built-in documentation.
- **[Releasing & Packaging](../RELEASING.md)**, **[Changelog](../CHANGELOG.md)**, **[Security Policy](../SECURITY.md)**, & **[Third-Party Notices](../THIRD_PARTY_NOTICES.md)**: Release gates, `crates.io` and `npm` publishing, CI jobs, and license boundaries.

## Design Documents

- **[DSP Filters & Oversampling](./design/aaa_dsp_filters_and_oversampling.md)**: Implicit TPT/ZDF 4-pole transistor ladder, dual-OTA Sallen-Key, coupled diode ladder, and 12th-order HIIR polyphase oversampling.
- **[Sub-Block Scheduling, Envelopes, & Voices](./design/aaa_subblock_scheduling_envelopes_and_voices.md)**: Zero-allocation sub-block event slicing, variable-slope DAHDSR envelopes, VCF/VCA/Pan signal flow, velocity/round-robin matrices, sinc interpolation, and Warp DSP.
- **[Expressive DSL & Bridge](./design/aaa_tonalang_expressive_dsl_and_bridge.md)**: Per-step parameter locks, single-voice legato glide, MPE member-channel rotation, multi-output port routing, and swing/groove scheduling.
- **[Live Studio & Collaborative Server](./design/tona_flutter_live_studio_and_collab_server.md)**: Direct-AST span projection, Flutter + Rust FFI/WASM studio architecture, operational transformation sync, and `#<hash>` WebSocket sessions.

## Repository Layout

- **`crates/tonband` (`tonband`) & `crates/tonband-macros` (`tonband-macros`)**: Real-time and `no_std`-compatible modular DSP graph, 160 built-in DSP modules (including `NeuralAmp` `.nam` v0.5–v0.7 amp modeling), `EmbeddedModularGraph`, and `#[audio_node]` / `#[derive(ParamEnum)]` proc macros.
- **`crates/tonalang` (`tonalang`) & `crates/tona-video` (`tona-video`)**: Tona compiler, formatter (`tona-fmt`), offline renderer (`tona-render`), stem analyzer (`tona-measure`), opt-in test runner (`tona_test`, `--features dev-tools`), opt-in `axum` server (`tona-server`), and GPU compute video renderer.
- **`crates/tonband-wasm` (`tonband-wasm`) & `src/sdk/`**: Dual Node.js + Browser WebAssembly SDK published to npm as `tonband` (with `tonband/worklet` and `tonband/wasm`).
- **`crates/tonarack`, `crates/vut`, `crates/vut-core`, `crates/vut-derive`, `crates/vut-audio`, `crates/tonarack-common`, `crates/tonarack-vut`**: Bevy visual modular synthesizer (desktop, WebGL2 browser, and VST3/CLAP plugin) and cross-platform declarative UI toolkit.
- **`crates/tonband-{plugin,clap,au}-host` & `crates/tonband-daemon-common`**: Out-of-process shared-memory plugin host daemons for VST3, CLAP, and macOS AudioUnit plugins.
- **`crates/tona-compiler`**: Ahead-of-time Cranelift object and C99 fallback DSP graph compiler.
- **`crates/tona-studio-{protocol,core,native,wasm}` & `crates/tona-project-store`**: Studio wire protocol, `no_std` state reducer, WAL/snapshot/CAS project store, native C-ABI FFI host, and browser Web Worker bindings.
- **`tona/` & `src/worker/`**: Collaborative Flutter DAW frontend and TypeScript Web Worker / `AudioWorklet` runtime scripts.
