# Changelog

All notable changes to this repository are documented in this file.

## [0.1.0] - 2026-12-02

Initial `0.1.0` workspace release (`MIT OR Apache-2.0`).

### Audio Engine (`tonband`, `tonband-macros`)

- Modular audio, MIDI, and control-rate DSP node graph (`EmbeddedModularGraph`, `OfflineRenderContext`, `AudioThreadPool`) with off-thread topology compilation (`BackgroundPlanBuilder`), deadline-bounded parallel DAG execution, feedback loop delay buffers, automatic plugin delay compensation (PDC), and bypassed pure-FX fast paths.
- Pre-allocated buffer pools, per-node scratch buffers, wait-free `TripleBuffer` telemetry, real-time callback overbudget tracking (`ProcessWatchdog`), and cached parameter/automation dispatch (`CachedAutomationDispatch`) for zero steady-state heap allocations on the audio callback.
- Real-time hardware, MIDI, transport, and disk streaming subsystems: unified `HwDriver` abstraction (CPAL, optional direct ALSA and JACK) with full-duplex `RealtimeAudioDriver` and MTDM loopback latency calibration; MPE v1.1 per-note expression, `MidiClockSync`, and soft-takeover `MidiLearnState`; piecewise `TempoMap`, Read/Touch/Latch/Write `AutomationRecorder`, and bar-quantized `SceneSwitch`; plus single-open `REX2`/`WAVE`/`RSLI` slice marker parsing, seekable `SharedDiskStreamPool`, constant-memory streaming FLAC/Ogg writers, and single-pass multi-stem offline bounce.
- Target support across `std` desktop/mobile (CPAL, optional ALSA and JACK), `no_std` + `alloc` (`thumbv7em-none-eabihf`, `thumbv8m.main-none-eabihf`), SIMD (`wide`), Cranelift JIT chains (`jit`), and WebAssembly (`wasm32-unknown-unknown`).
- 158 built-in DSP modules including polyphonic, FM, wavetable, granular, vocal, and modal synthesizers, opt-in cross-platform `flm-audio` (`0.2.0`) `PocketTTS` & `AudioSpeechDecoder` RVQ neural speech/singing synthesis (`flm`, `flm-gpu-wgpu`, `flm-gpu-vulkan`), multi-zone samplers with WSOLA/STFT time-warp, ZDF/Ladder/Sallen-Key/Diode filters with HIIR oversampling, FDN and spring reverbs, magnetic tape modeling, delays, dynamics, modulation matrices, ITU-R BS.1770-4 loudness and 4x true-peak processors, and external signal sinks (`VideoOut`, `OscOut`, `DmxOut`, `ShmOut`, `NetDsp`).
- Permissive VST3 COM plugin hosting (`tonband --features vst3` and `tonband-plugin-host`) built on crates.io `vst3 = "0.3"` (`MIT OR Apache-2.0`, zero git or GPL dependencies) with crash-isolated out-of-process plugin discovery (`scan_plugin_out_of_process`), plus self-contained module reference docs (`crates/tonband/docs/modules/*.md`).
- `#[audio_node]` and `#[derive(ParamEnum)]` procedural macros (`tonband-macros`) emitting `::tonband` traits, port tables, typed parameter enums, and SIMD helpers.

### Tona & GPU Video (`tonalang`, `tona-video`)

- `Tona` (`.tona`) lexer, parser, evaluator, embedded `stdlib/` instrument/drum/FX library, and structured compiler diagnostics (`tonalang::compile`), packaged with self-contained font (`assets/fonts/`) and shader (`shaders/`) assets.
- Canonical source formatter (`tona-fmt`, `format_script`, `tona_fmt_fix`), context-aware completion engine, and byte-exact surgical AST workspace lens (`tonalang::lens`).
- Real-time and offline `AudioRuntime` with bar-quantized hot-reload, smooth section morphing, live performance `macro` control, click-free warm seek, sidechain ducking, zero-touch custom module registration (`register_custom_module`), inline external `.vst3`/`.clap`/`.au` FX chains, and 60 FPS scope/spectrum/loudness telemetry.
- `tona-render` CLI supporting pure-Rust 24-bit/16-bit/32-bit-float `.wav`, 24-bit/16-bit lossless `.flac`, and `.ogg` output by default (plus opt-in `.mp3` via `--features mp3`), two-pass `--target-lufs` loudness normalization, single-pass `--stems` / `--solo` / `--export-instruments` / `--export-melody` exports, constant-memory streaming beat-window chapter rendering and `--video` GPU export, `--analyze` / `--analyze-json` (including 4-device playback translation) / `--listen` diagnostics, and `--compare-reference` (`--auto-align` / `--reference-offset` / `--compare-json`) bar-aligned stem/chroma/octave-MAE diffing; accompanied by `tona-measure` (`--analyze-audio`, `--reference`, `--tokens`) and opt-in `tona_test` (`--features dev-tools`).
- Opt-in `tona-server` (`--features server`, built on upstream `axum`, `hyper`, and `tokio`, with optional in-process `flm-agy-bridge` `0.2.0` agent runtime via `--features flm-agent`) single-port HTTP + WebSocket `#<hash>` collaborative studio server defaulting to `127.0.0.1`, enforcing `--auth-token` on non-loopback binds, Origin/CORS allowlists, role-based track locks, Span-OT rebasing, and AI Co-Producer tool dispatch.
- `tona-video` 4-stage `wgsl-tmpl` / `gpu-compute` (`0.2.0`, Vulkan and WebGPU) audio-reactive shader renderer with 18 built-in scenes, custom user Tona shaders, constant-RAM RAII `.mp4` audio spooling (`Mp4AudioSpool`) with pure-Rust `oxideav-aac` fallback, and `.mp4` / `.y4m` / `.gif` / `.png` export.

### Web & Node.js SDK (`tonband-wasm`, `tonband` on npm)

- Unscoped dual Node.js (`>= 20`) and browser `AudioWorklet` WebAssembly package (`tonband`, `examples/web_embedding/pkg`) with conditional `exports` (`.`, `./worklet`, `./node`, `./browser`, `./wasm` / `tonband/wasm`, `./tonband_wasm_bg.wasm`) and DOM-free Node TypeScript declarations (`tonband_wasm.node.d.mts`).
- `"tonband/worklet"` submodule (`src/sdk/worklet.ts`) providing `installWorkletPolyfills`, `buildWorkletPolyfillDataUrl`, zero-allocation `PlanarRenderView`, `encodeWavPcm16`, `encodeWavFloat32`, `interleaveStereo`, and `BINARY_TELEMETRY_F32_LEN = 768` telemetry offset constants.
- `WasmModularGraph` and `WasmAudioRuntime` bindings with off-worklet precompilation (`compile_script_graph_json`, `load_compiled_graph`, `load_compiled_graph_quantized`), `render_planar_in_place`, `render_interleaved_block`, `max_planar_frames`, dynamic song introspection (`list_tracks_json`, `list_sections_json`, `list_macros_json`), zero-allocation macro control (`set_macro_value`, `get_macro_value`), live scene launching and morphing (`launch_scene`, `morph_to_section`), 768-float zero-allocation binary telemetry, editor autocomplete (`get_tona_script_completions_json`), source validation/formatting/scrubbing, and one-call offline WAV16 and lossless FLAC exporters (`render_tona_script_offline_wav16_wasm`, `render_tona_script_offline_flac_wasm`).
- Runnable Node.js and browser examples (`examples/node_embedding/{audio_engine_node,tona_node,adaptive_game_music}.mjs` and `examples/web_embedding/{audio_engine_worklet,tona_live_embed}/`).

### Tona & Studio Crates (`tona/`, `tona-studio-*`, `tona-project-store`)

- Collaborative Flutter DAW (`tona/`) running on Web (`AudioWorklet` + Web Worker + OPFS via `tona-studio-wasm`) and native desktop/mobile (`dart:ffi` + CPAL via `tona-studio-native`), synchronizing arrangement clips, live session launcher, mixer, device rack, piano roll, 16-pad drum rack, sample warp/comping, and `.tona` code.
- Shared `no_std` + `alloc` wire protocol and Dart generator (`tona-studio-protocol`), state reducer and AST sync engine (`tona-studio-core`), and CRC32 write-ahead log + snapshot + SHA-256 sample CAS store (`tona-project-store`).

### VUT Cross-Platform UI Toolkit (`vut`, `vut-core`, `vut-derive`, `vut-audio` — `0.2.0`)

- `#![no_std]` + `alloc`, `#![forbid(unsafe_code)]` core (`vut-core 0.2.0`) providing 3-tier design tokens, 13 WCAG-audited light/dark presets, `.theme.ron` / `.theme.json` / W3C DTCG `.tokens.json` codecs, W3C SVG/SMIL/Lottie & 4-lane SIMD path morphing, 16 analytical 2D SDF `ShapeContour` silhouettes, `GradientFillSpec` & `GlassOpacityRamp`, 4-lane SIMD springs & `OpacityEnvelope`, `RouteStack` / `MultiTabStacks` / `SplitBreakpointState`, foldable `DisplayFold` solvers, and `AccessKit` projection.
- Bevy `0.20` declarative UI runtime (`vut 0.2.0`, `vut-derive 0.2.0`) with `vut!` DSL, unified `Bg` colors/gradients/ramps/GPU shaders, multi-camera Dual-Kawase frosted/liquid glass, `Svg` / `AnimatedVectorView`, `Navigator` & `SplitNavigator` with `HeroTag` FLIP and edge-swipe back, draggable `SubWindow` & `DockArea`, zero-layout-churn 3D game HUD widgets, `SizeGroupId`, `MarkdownView` (`md-tmpl`), and `0 Hz` `VutAppThrottler`.
- Optional audio/DAW widget suite (`vut-audio 0.2.0`) with `PianoRoll`, `ArrangementTimeline`, `MixerPanel`, `SpectrumAnalyzer`, `AutomationCurve`, `ModularGrid`, and pure-Rust `VideoPlayer`.

### TonaRack Modular Synthesizer, Packaging, & CI

- `tonarack` Bevy desktop and WebGL2 browser modular synthesizer (`tonarack_bin`, `simulator`, `profile_audio`), 43 built-in patches, and VST3/CLAP plugin export, built on `tonarack-common`, `vut-core`, `vut`, `vut-audio`, `vut-derive`, and `tonarack-vut`.
- Out-of-process binary shared-memory v2 plugin host daemons (`tonband-plugin-host`, `tonband-clap-host`, `tonband-au-host`, `tonband-daemon-common`) and in-process CLAP adapter (`clack-host-node`).
- Ahead-of-time DSP graph compiler (`tona-compiler`) emitting native Cranelift object files with a C99 fallback for 32-bit ARM and Cortex-M targets.
- Automated 14-crate `.crate` verification (`scripts/verify_release_packages.py`, `just check-release`), 6-job GitHub Actions CI matrix (`.github/workflows/rust.yml`: Linux build/test/ARM/packaging, rustdoc/doctests, TypeScript/Vitest, Chromium Playwright web-embedding E2E, Flutter DAW, and macOS/Windows `cross-os-check`), automated tag/dry-run release workflow (`.github/workflows/release.yml`), security disclosure policy (`SECURITY.md`), and third-party license catalog (`THIRD_PARTY_NOTICES.md`).
