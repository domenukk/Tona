# Changelog

All notable changes to this repository are documented in this file.

## [Unreleased]

### Audio Engine & Plugin Hosting (`tonband`, `tonarack`, `tonband-*-host`)

- **Unified first-party CLAP hosting & export (`clap-sys 0.5`):** Removed vendored `third_party/bevy_tasks` and `crates/clack-host-node` (`28` total crates: `25` workspace + `3` host daemons, `14` publishable, zero `[patch.crates-io]` or `git =` dependencies), unifying `tonband-clap-host`, `dummy_clap`, and `tonarack::clap_plugin/` directly onto `tonband` + `clap-sys 0.5` with full C-ABI safety invariant documentation.
- **Cross-architecture & `wide 1.8` SIMD portability:** Upgraded `wide` to `1.8` (`from_array` across all SIMD kernels, dropping `safe_arch`), fixed Windows `vst3` COM C++ enum width portability (`Vst3EnumExt`), fixed 32-bit Linux (`arm-unknown-linux-gnueabihf`) `rlim_t` / `SYS_pidfd_open` widths in `rt_os.rs` and `watchdog.rs`, and decoupled `aot_test_runner` from host `alsa-sys` (`default-features = false`).

### Tona Language, Studio Runtime, & Tondaw (`tonalang`, `tona-studio-*`, `tonband-wasm`, `tona/`)

- **1:1 `.tona` <-> Tondaw folder-bus track grouping (`TrackGroupLens`):** Added `TrackGroupLens { bus_id, members, is_scoped_kit }` projecting single- and multi-line `bus = Bus(a, b, ...)` folder buses (preserving keyword arguments such as `gain:`) and scoped `kit { }` blocks onto `TonaDocumentLens.track_groups`, paired with `tona_fmt`-canonical AST mutators for grouping, ungrouping, member removal, cascaded empty-bus dissolution, batch track color/delete, `unmute_all_tracks_in_source`, and `< #base` section variations (`create_section_variation_in_source`) across Native FFI and `WasmStudioWorker`.
- **4-engine hierarchical folder solo/mute & cross-view fold sync:** Unified folder-bus solo/mute audibility, ghost-solo cleanup, 0-arg return-bus solo-safety, and upstream solo-feeder routing across `tonband-wasm`, `tonalang` FFI, `tona-studio-native` (`worker/audio_sync/`), and Flutter (`isTrackEffectivelyAudible`), with transitive nested-folder collapse across Arrangement, Mix Console, Live Scene Launcher, Session Matrix, and Mobile Mixer.
- **Horizontal timeline scrolling & 2D pan ergonomics:** Added `TimelineHorizontalScrollbar`, made `TonaHorizontalWheelShelf` pass vertical-dominant trackpad swipes (`|dy| > |dx|`) to ancestor vertical scrollables without horizontal wobble, and added `Send Prompt` button semantics in the AI Co-Producer drawer.

### Tooling, Audio QA, & CI/Release Workflows (`scripts/`, `.github/workflows/`)

- **`scipy`-free pure-NumPy DSP & digital-artifact gates:** Implemented bilinear Butterworth `butter_sos`, 256-sample block-state-space `sosfilt`, Kaiser polyphase `resample_poly_up`, `medfilt_1d`, `find_peaks_1d`, and `moving_average_same` in `scripts/audio_signal.py` (with optional `scipy.signal` fast path) so `analyze_audio.py` digital-artifact detectors and the full `pytest scripts/` suite run with `numpy` alone.
- **Cross-platform CI & release hardening:** Unified all four WASM builds (`build:wasm`, `build:wasm:fast`, `build:wasm:embed`, `build:wasm:embed:pack`) onto cross-platform TypeScript `scripts/build_wasm.ts` (Windows `cmd.exe`, macOS, and Linux), hardened Windows user-path leak scanners and npm Sigstore `--provenance` checks, included `favicon.ico` in `tona-web-synth.tar.gz`, and restricted `pages.yml` deployments to `main`.

## [0.2.0] - 2026-12-11

Workspace release `0.2.0` (`tonband`, `tonalang`, `tona-*`, `tonarack-common`, and `tonband` npm SDK) alongside **`vut` family `0.3.0`** (`vut-core`, `vut-derive`, `vut`, `vut-audio`).

### Genre-Aware Mastering & Delivery Targets (`tonalang 0.2.0`, `scripts/`)

- **Genre-aware Studio Grade gate:** `DeliveryTarget` gained a shared genre alias table (`GENRE_SYNONYMS`: `techno`/`dnb`/`synthwave` → `club`, `house` → `deep_house`, `dub` → `dub_techno`, `vaporwave`/`chiptune`/`chillhop`/`tape` → `lofi`, `hip_hop` → `boom_bap`, `cinematic`/`soundscape`/`drone` → `ambient`, `pop`/`citypop`/`jazz`/`rock` → `streaming`), `parse_label`, and a typed `TonalThresholds` table (`DeliveryTarget::tonal_thresholds()`), replacing stringly target plumbing in `analysis::tonal`. `AudioAnalysisReport` now records `delivery_target`, and the verdict line prints `(target: CLUB)`.
- **`mastering:` directive:** accepts every canonical target and genre alias as the song's analysis gate profile; a delivery target implies a `MasterBus` character preset only when the song declares no explicit `master = MasterBus(preset: ...)` (explicit presets previously were silently overridden). `#warm`/`#dynamic`/`#transparent` select a character without changing the gate.
- **`tona-render --target <TARGET>`:** one-run override of the gate profile for `--analyze` and `--compare-reference`, rejecting unknown labels loudly.
- **Python parity:** `scripts/audio_signal.py` gained `DELIVERY_TARGET_SYNONYMS` + `parse_delivery_target()`; `scripts/analyze_audio.py --target` and `device_translation.evaluate_device_translation` accept the same aliases; `scripts/test_delivery_target_synonyms.py` asserts the Python table equals the Rust source of truth.

### Audio Engine (`tonband 0.2.0`, `tonband-macros 0.2.0`)

- **Pure-Rust Neural Amp Modeler (`NeuralAmp`, 159th built-in module):** Added zero-RT-allocation `.nam` v0.5.0–v0.7.0 amp modeling (WaveNet, LSTM, `A2` planar, slimmable layers, 1×/2×/4× HIIR oversampling, mono/dual-mono, and live `NamLoadedMessage` hot-swapping) with golden parity against `NeuralAmpModelerCore` (`113.9–999.0 dB` SNR) and full integration across `tonalang`, `tona-studio-wasm`, `tonarack`, and Tondaw.

- **Opt-in `wasm` feature (breaking on `wasm32`):** Gated `tonband::wasm_api` (`WasmAudioEngine`) behind opt-in `feature = "wasm"` (enabled automatically in `tonband-wasm` for full JS/Node SDK parity), eliminating 44+ leaked `wasmaudioengine_*` exports in embedded Rust/Bevy WASM builds (`0` leaked exports) so `wasm-ld`/`wasm-opt` can dead-code eliminate unused `ModuleRegistry` modules.
- **Compact single-threaded embedded voices:** Added `BufferPoolProfile::{StudioDefault, EmbeddedVoice}` (`32 × 4 KiB` stereo audio / `16` MIDI / `16` data-value slots, capped at `64` in `ensure_warm` — `~250 KiB` vs `~150 MiB` desktop / `~18 MiB` `wasm32`), `AudioThreadState::new_embedded_single_threaded` (`0` internal OS worker threads, `parallel_enabled = false`), and `OfflineRenderContext::new_embedded`.
- **Direct parameter write SSoT:** Added `AudioThreadState::set_node_parameter_direct` preserving bypass-smoothing, active-node recomputation, and PDC latency compensation without command-queue marshaling or `NodeId` hash lookups.
- **Cross-platform hosting & stem streaming:** Switched macOS `ShmRingBuffer` to standalone POSIX `shm_open` (`MmapShMemProvider`), fixed macOS watchdog and Windows `ShmRingBuffer::open` `< 20`-byte NUL guard, implemented CoreAudio parameter discovery in `tonband-au-host`, pruned unreachable isolated-stem nodes, streamed fallback stems, and eliminated redundant SHA-256/interleave overhead on WAV export.
- **100% zero-GPL/LGPL workspace dependency closure (breaking feature renames):**
  - Replaced `rusty_link` (`GPL-2.0-or-later`) + `cmake` with Tona's first-party, zero-`unsafe`, pure-Rust UDP LAN peer clock & transport sync engine (`tonband::sync::lan_udp`, `MIT OR Apache-2.0`) and `tona-server` LAN sync bridge.
  - Replaced `mp3lame-encoder` / `mp3lame-sys` (`LGPL-3.0`) with pure-Rust `rusty_mp3` `1.2.5` (`Apache-2.0`, zero C/FFI, zero runtime deps, zero `unsafe` in `Mp3Writer` and `BroadcasterNode`); renamed `tonband` feature `mp3-lame` → `mp3`.
  - Replaced `rusb` / `libusb1-sys` (`LGPL-2.1-or-later` `libusb-1.0`) with pure-Rust `nusb` `0.2.9` (`Apache-2.0 OR MIT`) in `tonband::io::hid_cdj`, removing `libusb-1.0-0-dev` from CI runners.
  - Replaced vendored `third_party/vst3-sys` (`GPL-3.0-only`) and `third_party/nih_plug` with a first-party pure-Rust VST3 COM factory/processor/controller/view exporter (`tonarack::vst3_plugin`, feature `vst3-export`, built on permissive `vst3 = "0.3"` under `MIT OR Apache-2.0`).

### Tona Language & Embedded Runtime (`tonalang 0.2.0`, `tona-compiler 0.2.0`, `tona-video 0.2.0`)

- **Embedded game-engine runtime optimizations (`AudioRuntime` & `embed`):**
  - Added `AudioRuntime::{new_embedded, from_graph, from_graph_embedded, set_embedded_fast_mode}` with single-context cold `load_graph` reuse (**13.6× faster** cold voice instantiation: `9.54 ms → 0.70 ms`, `0` OS threads/voice) and skipped `nodes`/`sorted_events` clones when no voice phrases exist.
  - Added `LiveParamHandle` (`resolve_live_param`, `set_live_param`, `update_parameters_live_batch`) supporting direct nodes, dotted inline FX chains (`"surf_low.lpf"`, `"cutoff"`), companion filters, `ModMapNode` centers, BPM, stale `graph_epoch` / non-finite guards, and automatic fallback for automated parameters (**84.9× faster**: `1,546 ns → 18.2 ns`, strictly `0` heap allocations, bit-exact parity).
  - Added zero-copy direct interleaved stereo rendering (`render_interleaved_into`, `render_script`, `render_seamless_loop`) when studio telemetry (`enable_scope`, `enable_spectrum`, `enable_render_timing`), metronome, crossfade, and punch-in FX are inactive, halving peak RAM in `render_script`.
  - Cached `(ptr, len, graph_epoch)` `sorted_events` flags (invalidated on all mutation sites) to eliminate per-256-frame event scans, added opt-in `AudioRuntime::set_automation_control_frames` for embedded game engines, and eliminated `HashMap`/string clones during `seek_to_beat_warm` while preserving `enable_scope`.
- **Host requirement resolution & frozen stems (`SPEC.md` §21 / `ML.107`):** Added unified `MissingPolicy` (`error` default, `ignore` pure silence via `MissingPluginPlaceholderNode`, `replace` best-effort fallback, `--strict` live-only), `compile_with_missing_policy`, `compile_with_virtual_files`, dependency-scoped AST stem invalidation (`compute_track_dependency_digest`), `freeze_tracks_into_tree`, seekable frozen-stem playback (`PARAM_SAMPLE` + `CC 103`), and `vocal_models` download/lock registry.
- **`docs.rs` & packaging fixes:** Fixed `[package.metadata.docs.rs]` for `tona-compiler` and `tonalang` (`14/14` publishable crates pass `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps`).

### VUT Cross-Platform UI Toolkit (`vut`, `vut-core`, `vut-derive`, `vut-audio` — `0.3.0`)

- **Contour-aware `FocusRingVisual`:** Added exhaustive `const fn ShapeContour::focus_ring_radius_px` (`vut-core`) and wired `vut::focus::sync_focus_ring` to hide `FocusRingVisual` on non-box silhouettes (`SlantedParallelogram`, `SteppedDecoZiggurat`, `ChevronBanner`, etc.) and match exact `BorderRadius` on pills, rounded rects, and circles with zero idle churn.
- **Ergonomics, GPU focus ring, & size reductions (breaking):** Boxed `SurfaceSkin::StylizedContour` (`Box<StylizedSurfaceSpec>`, `~216 B` smaller `ThemeSpec`/`ComponentTokens`, identical serde wire format), moved focus-ring positioning onto GPU `UiTransform::translation`, added `:focus-visible` pointer/touch ergonomics, `RangeSlider`, `VirtualList` improvements, and zero-warning `wasm32-unknown-unknown` Clippy across all VUT crates.

### Tondaw Studio, TonaRack, Web Bundles & CI (`tona/`, `tonarack`, `tona-studio-*`)

- Completed `tonadaw → tondaw` rebrand and media asset renames, CSP-strict web boot, `MissingCapabilityBanner` interactive capability prompt, portable TonaRack ZIP patch bundles, TonaRack pan/zoom HUD, single-pass in-place WASM stems ZIP deduplication, examples catalog builder (`scripts/build_examples_catalog.py`), and `scripts/publish_crates.py` reftable-safe tiered release tooling.
- **TonaRack & VUT input polish:** Added frame-0 mouse-drag keyboard glissando, improved VUT `TextInput` (`extract_keyboard_input_text`, `Pickable::IGNORE` on text/placeholder children, instant cursor blink reset, auto-focused library search), and default `Output` node spawning on new/cleared TonaRack graphs.
- **Tondaw UX, icons, starter groove, examples & docs:** Added multi-pointer slide-to-play glissando on both piano roll and live keyboard strips, global `Ctrl+B`/`Cmd+B` browser toggling, single-click project title switcher (preserving double-click rename), distinct bespoke `TonaIcon` icons in Command Palette, crisp SVG-derived multi-size PNG-in-ICO desktop and web icons for both Tondaw and TonaRack (plus refreshed macOS `AppIcon.appiconset` PNGs and `serve_wasm.py` / static-site favicon wiring), an upgraded 4-bar chord-progression `Starter Groove`, new `examples/sunlit_boulevard_nudisco.tona`, Studio Grade mix polish across flagged examples, `docs/getting_started_tune.md`, streamlined root `README.md`, dual-stack IPv6 + subpath `<base href>` rewriting in `scripts/serve_wasm.py`, and `scipy`-free `numpy` Welch/true-peak fallbacks across `scripts/{audio_signal,tonal_balance,device_translation,analyze_audio,listen_critic_sxs}.py`.

## [0.1.0] - 2026-12-02

Initial `0.1.0` workspace release (`MIT OR Apache-2.0`).

### Audio Engine (`tonband`, `tonband-macros`)

- Modular audio, MIDI, and control-rate DSP node graph (`EmbeddedModularGraph`, `OfflineRenderContext`, `AudioThreadPool`) with off-thread topology compilation (`BackgroundPlanBuilder`), deadline-bounded parallel DAG execution, feedback loop delay buffers, automatic plugin delay compensation (PDC), and bypassed pure-FX fast paths.
- Pre-allocated buffer pools, per-node scratch buffers, wait-free `TripleBuffer` telemetry, real-time callback overbudget tracking (`ProcessWatchdog`), and cached parameter/automation dispatch (`CachedAutomationDispatch`) for zero steady-state heap allocations on the audio callback.
- Real-time hardware, MIDI, transport, and disk streaming subsystems: unified `HwDriver` abstraction (CPAL, optional direct ALSA and JACK) with full-duplex `RealtimeAudioDriver` and MTDM loopback latency calibration; MPE v1.1 per-note expression, `MidiClockSync`, and soft-takeover `MidiLearnState`; piecewise `TempoMap`, Read/Touch/Latch/Write `AutomationRecorder`, and bar-quantized `SceneSwitch`; plus single-open `REX2`/`WAVE`/`RSLI` slice marker parsing, seekable `SharedDiskStreamPool`, constant-memory streaming FLAC/Ogg writers, and single-pass multi-stem offline bounce.
- Target support across `std` desktop/mobile (CPAL, optional ALSA and JACK), `no_std` + `alloc` (`thumbv7em-none-eabihf`, `thumbv8m.main-none-eabihf`), SIMD (`wide`), Cranelift JIT chains (`jit`), and WebAssembly (`wasm32-unknown-unknown`).
- 158 built-in DSP modules including polyphonic, FM, wavetable, granular, vocal, and modal synthesizers, opt-in cross-platform `flm-audio` (`0.2.2`) `PocketTTS` & `AudioSpeechDecoder` RVQ neural speech/singing synthesis (`flm`, `flm-gpu-wgpu`, `flm-gpu-vulkan`), multi-zone samplers with WSOLA/STFT time-warp, ZDF/Ladder/Sallen-Key/Diode filters with HIIR oversampling, FDN and spring reverbs, magnetic tape modeling, delays, dynamics, modulation matrices, ITU-R BS.1770-4 loudness and 4x true-peak processors, and external signal sinks (`VideoOut`, `OscOut`, `DmxOut`, `ShmOut`, `NetDsp`).
- Permissive VST3 COM plugin hosting (`tonband --features vst3` and `tonband-plugin-host`) built on crates.io `vst3 = "0.3"` (`MIT OR Apache-2.0`, zero git or GPL dependencies) with crash-isolated out-of-process plugin discovery (`scan_plugin_out_of_process`), plus self-contained module reference docs (`crates/tonband/docs/modules/*.md`).
- `#[audio_node]` and `#[derive(ParamEnum)]` procedural macros (`tonband-macros`) emitting `::tonband` traits, port tables, typed parameter enums, and SIMD helpers.

### Tona & GPU Video (`tonalang`, `tona-video`)

- `Tona` (`.tona`) lexer, parser, evaluator, embedded `stdlib/` instrument/drum/FX library, and structured compiler diagnostics (`tonalang::compile`), packaged with self-contained font (`assets/fonts/`) and shader (`shaders/`) assets.
- Canonical source formatter (`tona-fmt`, `format_script`, `tona_fmt_fix`), context-aware completion engine, and byte-exact surgical AST workspace lens (`tonalang::lens`).
- Real-time and offline `AudioRuntime` with bar-quantized hot-reload, smooth section morphing, live performance `macro` control, click-free warm seek, sidechain ducking, zero-touch custom module registration (`register_custom_module`), inline external `.vst3`/`.clap`/`.au` FX chains, and 60 FPS scope/spectrum/loudness telemetry.
- `tona-render` CLI supporting pure-Rust 24-bit/16-bit/32-bit-float `.wav`, 24-bit/16-bit lossless `.flac`, and `.ogg` output by default (plus opt-in `.mp3` via `--features mp3`), two-pass `--target-lufs` loudness normalization, single-pass `--stems` / `--solo` / `--export-instruments` / `--export-melody` exports, constant-memory streaming beat-window chapter rendering and `--video` GPU export, `--analyze` / `--analyze-json` (including 4-device playback translation) / `--listen` diagnostics, and `--compare-reference` (`--auto-align` / `--reference-offset` / `--compare-json`) bar-aligned stem/chroma/octave-MAE diffing; accompanied by `tona-measure` (`--analyze-audio`, `--reference`, `--tokens`) and opt-in `tona_test` (`--features dev-tools`).
- Opt-in `tona-server` (`--features server`, built on upstream `axum`, `hyper`, and `tokio`, with optional in-process `flm-agy-bridge` `0.2.2` agent runtime via `--features flm-agent`) single-port HTTP + WebSocket `#<hash>` collaborative studio server defaulting to `127.0.0.1`, enforcing `--auth-token` on non-loopback binds, Origin/CORS allowlists, role-based track locks, Span-OT rebasing, and AI Co-Producer tool dispatch.
- `tona-video` 4-stage `wgsl-tmpl` / `gpu-compute` (`0.2.2`, Vulkan and WebGPU) audio-reactive shader renderer with 18 built-in scenes, custom user Tona shaders, constant-RAM RAII `.mp4` audio spooling (`Mp4AudioSpool`) with pure-Rust `oxideav-aac` fallback, and `.mp4` / `.y4m` / `.gif` / `.png` export.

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
