# M40: 100% Optimal End-to-End DAW Closure

Normative engineering specification closing every P0 end-to-end defect, P1 functional/DSP/UX limitation, and P2 caching/memory/scaling/visual-craft finding identified by the post-`M39.11` live Chromium dogfood and full-stack code audit. All implementation enforces Rust Single Source of Truth (`SPEC.md` §19.1), zero lint suppressions, zero `RegExp` or bare `dynamic` in `tona/lib/`, zero real-time heap allocations, strictly `< 1,199` lines per file, and mandatory mounted-app + real Chromium Playwright + rendered-PCM verification under `LOOP.md`.

---

## M40.1 — Zero-Copy Binary Sample Pipeline, Durable Web CAS & Named-Blob Persistence, ETag WASM Caching, Self-Hosted Single SW, Real OS File DnD, & AI Co-Producer Wire Fix

1. **WHATWG-Compliant HTML5 OS File Drag-and-Drop (`tona/lib/src/core/bridge/web_os_file_drop_web.dart`)**:
   - Treat `DataTransfer.types` as standard JS `JSArray<JSString>` (indexing via standard array access / `.toDart`, never `DOMStringList.item()`), call `preventDefault()` safely on matching audio/MIDI drags before reading payloads, and place single or multi-stem `.wav`/`.flac`/`.ogg`/`.mp3` files onto `(track, beat)` with zero uncaught exceptions.
2. **Canonical Single-Key AI Co-Producer Wire DTO & Friendly Setup Guidance (`tona/lib/src/core/bridge/tona_studio_collab_tracks_part.dart`, `crates/tonalang/src/bin/tona_server_handlers/requests.rs`)**:
   - Emit only canonical `'code'` and `'session_id'` keys (never sending duplicate `'source'`/`'session_hash'` alongside `#[serde(alias)]` fields), support client-configured/BYOK endpoint + model streaming cleanly, and render clear inline endpoint-configuration guidance (never raw `HTTP 400` or cryptic error banners) when unconfigured.
3. **Full Web Persistence Across Recording, Bounce, Comp, Freeze, `jj` VCS, & User-Global Device Presets (`src/worker/tona_studio_worker.ts`, `crates/tona-studio-wasm/src/{opfs_store,samples_sync,jj_vcs_bridge,worker/{commands_ext,export_ext},bridge_events/surgical_commands/device_and_style}.rs`)**:
   - On `take_recording_stopped` (including auto-punch loop rollovers), immediately `postMessage` updated `DocumentUpdated`/arrangement metadata to Flutter and save the scoped project IDB snapshot (`saveIdbSnapshot`).
   - Persist every generated WAV asset (`bounce_in_place`, `render_comp_takes`, `freeze_track`, audio `consolidate`, `create_empty_lane_clip`) through binary OPFS/IDB CAS (`persistBinaryCasBlob`) and verify audible playback after full browser reload.
   - Back `OpfsStore::save_named_blob` / `read_named_blob` with durable IndexedDB/OPFS persistence (hydrated on worker boot) so local `jj` history (commits/branches/tags/op-log) and user-global device presets survive reloads and appending a new preset after reload preserves all prior presets.
4. **Zero-Copy Binary Audio Transfers & Deduplicated WASM/PCM Memory (`tona/lib/src/core/bridge/{studio_bridge_web*,tona_studio_controller_export_part,tona_studio_collab_sample_cas_part}.dart`, `src/worker/{tonband,tona_rust_worklet,tona_studio_worker}.ts`, `crates/tonband-wasm/src/lib.rs`)**:
   - Eliminate `uint8.toList()` and `Array.from(wavBytes)` JSON integer arrays; pass raw binary `Uint8Array`/`Float32Array` buffers across Dart <-> Studio Worker <-> AudioWorklet and CAS hydration.
   - Deduplicate `WasmAudioRuntime` registered sample buffers by content hash (`Arc<Vec<f32>>` shared across path aliases), avoid duplicate `tonband_wasm` instantiation on `window` when `AudioWorklet` is active, send a single HTTP upload for collab sample blobs, drop duplicate `audio_bytes`+`flac_bytes` clones in `export_ext.rs`, and bound peak Stems ZIP WASM memory.
5. **ETag WASM Caching, Single Self-Hosted Service Worker, & Clean `build/web/` (`crates/tonalang/src/bin/tona_server_handlers/static_and_auth.rs`, `src/worker/sw.ts`, `tona/web/index.html`)**:
   - Serve `.wasm` assets with strong content `ETag` + `Cache-Control: no-cache` so warm reloads return `304 Not Modified` (`0` wire body bytes, preserving V8 compiled WASM cache) while invalidating instantly on rebuild.
   - Unify asset URLs across `index.html`, `tonband.ts`, and `sw.ts` (zero duplicate cold fetches), precache `main.dart.wasm` + `main.dart.mjs` (removing unused CanvasKit/JS precache entries), prevent competing Flutter SW registration, build with `--no-web-resources-cdn` for 100% offline/airgapped boot, and reject stray non-release files/symlinks in `tona/build/web/`.

---

## M40.2 — True Audio Consolidate Mixdown, Dual-Voice Equal-Power Crossfades, Pre-Allocated Piecewise `WarpNode` & Cepstral `#complex_pro`, Offline Phase/Pre-Fader Parity, Lossless Full-Song Freeze, Baseline-Safe Undo, & Exact Multi-Edit OT

1. **Post-Fade Audio Consolidate (`Cmd/Ctrl+J`)**: Render a sample-accurate stereo WAV across `[min_start, max_end)` when consolidating 2+ audio (or mixed/pattern) clips, register it in CAS, replace the selected rows with one consolidated audio clip, and eliminate duplicate `consolidate_selection` + `consolidate_clips` dispatches.
2. **Simultaneous Dual-Voice Equal-Power Audio Crossfades**: Support overlapping same-track audio clip crossfade zones mixing outgoing `A(t)·g_out(u)` + incoming `B(t)·g_in(u)` (equal-power `cos`/`sin`, linear, and S-curve tension) with zero dip through silence across offline render and live/seeked Web/native playback.
3. **Zero-Alloc Pre-Allocated `WarpNode` Piecewise Markers & Cepstral `#complex_pro`**: Pre-allocate time-stretch FFT/scratch state outside the RT audio callback (`0` allocations on first warped note under `ThreadLocalTrackingAllocator`), wire piecewise `WarpMarker` maps and log-spectral cepstral envelope formant preservation (`#complex_pro`) onto `Audio()` clips.
4. **Universal Polarity (`invert_phase`) & Pre-Fader Send DSP Parity**: Apply track phase inversion and pre-fader send taps inside shared `tonalang` graph evaluation so live Web, native `cpal`, offline WAV/FLAC/Stems export, Freeze, and Bounce produce identical output.
5. **Full-Song 32-Bit Freeze/Unfreeze**: Derive freeze duration from actual `song {}` end beat plus tail (covering repeated sections), render 32-bit float at session sample rate across both UI and worker protocol paths, leave `.tona` untouched on render failure, and release frozen CAS blobs on `Unfreeze`.
6. **Baseline-Safe Undo & Exact Multi-Edit Collab OT**: Stop `undo` cleanly at the initial project baseline snapshot (never wiping to `0 tracks`), verify `edit.op_id == remote.op_id` on OT local-echo retirement, and apply cumulative byte-length deltas when rebasing 2+ queued unacknowledged local edits.

---

## M40.3 — Mounted Timeline Take-Comping, Transient Warp Markers & Crossfade Handles, Complete Touch/Latch/Write Automation, & Sample Browser/Upload UX

1. **Mounted Timeline Comping, Warp Markers & Crossfade Handles**: Render expandable per-track take lanes (highlight take slices + 1-click Commit Comp -> `render_comp_takes` + CAS persist), draggable per-clip warp markers, and draggable clip-boundary crossfade handles directly in `CenterArrangementTimeline`, eliminating unmounted duplicate widgets.
2. **True `Read` / `Touch` / `Latch` / `Write` Automation + Synced Ruler**: Wire `recordLiveAutomationSample` across all Device Rack knobs, Macro knobs, EQ handles, and MIDI-learned CCs; implement distinct `Touch` (release returns to underlying lane), `Latch` (holds touched value until transport stop and flushes on stop), and `Write` (overwrites played span); add a synced bar/beat ruler to `AutomationLanesView`.
3. **Sample Browser, Upload, `Ctrl+D` & Multi-Line AST Macros**: Fix built-in sample URLs (zero double `/samples/assets/samples/` 404s, real decoded waveforms), fix `+ Import Audio Sample` picker trigger, route `Audio -> Upload` onto a selected empty `Audio()` track (or auto-scroll + sync `SamplerChopStudioPanel`), hydrate CAS peaks on reload with zero spurious 404s, fix live `Ctrl+D` clip duplication, and derive single- and multi-line `macro` blocks from Rust `TonaDocumentLens`.

---

## M40.4 — Schema-Valid Ableton Live 12 `.als`, Deterministic Real-Shader Web Video & Full-Duration GIF, Non-Destructive Multi-Track `.mid` Import, & First-Class Export Studio + `Cmd+K`

1. **Valid Ableton Live 12 `.als`**: Emit strictly unique monotonic `Id` attributes, required Live 12 tracks/master/prehear/returns/scenes/sends schema, accurate `song {}` clip start/end positions, `<SampleRef><FileRef>` + warp markers on audio clips, mapped instruments/FX, and automation envelopes.
2. **Full-Duration Shader Video & Animated GIF**: Render the user's actual `.tona` shader / `tona-video` scene across the full song duration (zero 120s cap, zero hardcoded 16-bar substitute) via offline WebCodecs WebM/MP4 muxing with deterministic shader fallback, and render full-duration multi-second GIFs whose frame count and timing match reported metadata.
3. **High-Fidelity Non-Destructive `.mid` Import**: Support appending MIDI tracks into the active project (or opening as new project), preserving `FF 58` meter, `FF 59` key, `FF 51` tempo map, CC64 sustain pedal durations, pitch-bend/CC1 envelopes, GM Channel 10 drum kit mapping, fractional beat/triplet timing, and multi-bar sections.
4. **First-Class Export Studio & `Cmd+K`**: Expose `Export` directly on the Desktop Top Bar, `More ▾`, `Projects`, and `Cmd+K` Command Palette; unify export controls into one clean borderless modal; guarantee reliable browser download for WAV, FLAC, Stems ZIP, MIDI, `.als`, Video, GIF, and `.tona`.

---

## M40.5 — Atomic Off-Grid Polyphonic Piano Roll + CC Curves, Full Parametric EQ & Complete Mix Metering, Rust-Driven Live Session Recording, & QWERTY/Project/Share Fixes

1. **Atomic Piano Roll & Expressive Tools**: Commit note move/transpose in a single Rust mutation (1 undo step), support free off-grid drag (`nudge:`), add continuous Pitch-Bend / CC1 / CC64 / Expression lanes, and wire Rust-SSOT `Humanize`, `Strum`, and `Legato`.
2. **Interactive Parametric EQ & Complete Mix/Transport Metering**: Support multi-band filter shapes (HPF, Low Shelf, Bell, Notch, High Shelf, LPF) and adjustable `Q`, strictly scope per-track post-EQ RTA to its owning track, display Mix Console dB ticks + peak-hold dB + live phase correlation + compressor GR, stream real `AudioWorklet` render-load `CPU %`, and decay momentary/short-term LUFS on stop/pause.
3. **Rust-Driven Live Session Matrix & Clean Musical States**: Drive Web Live Session recording from `WasmAudioRuntime::set_session_recording_armed` + `recorded_spans` (capturing autonomous follow actions), support per-cell follow actions, highlight active playing slots, differentiate empty stop slots from populated clips, remove double intent/event dispatch, dim inactive-section Drum Matrix rows, and hide internal `Audio()` engine ports.
4. **QWERTY `note_off`, Project Title Reload & Share Session**: Route computer-MIDI key-up directly to audio `note_off` (`0` bridge error banners), hydrate active project title on startup without `Title · Title` duplication, and preserve title + clean WS handshake on `Share Session`.

---

## M40.6 — Soft-Wrap Aligned Code Gutter, Clean PascalCase Autocomplete, Web WASM Plugin Host, Multi-Channel Audio I/O, Real Native MIDI, & Native Desktop Shells

1. **Code Editor & Language Intelligence**: Sync line-number gutter heights 1:1 with soft-wrapped visual lines, strip raw `#`/backticks and internal `FrozenTrack` from autocomplete, emit canonical PascalCase did-you-mean diagnostics (`BassSynth`), scope completion lists, and maximize visible code lines at `1280×720`.
2. **Clean `kIsWeb` Gating & Browser WASM Audio Plugin Loader**: Hide native-only VST3/CLAP browser items and desktop-only preference controls on Web while providing a zero-allocation `WebAssembly.Instance` custom DSP plugin loader inside `AudioWorklet`.
3. **Multi-Channel Audio Input, Bidirectional Native MIDI & Desktop Shells**: Support multi-channel interface input routing (`1/2`, `3/4`, mono `1..N`), wire real bidirectional MIDI input + output feedback in `midi_hardware_service_io.dart` via Rust `midir` FFI, and scaffold native `tona/{linux,macos,windows}/` shells verified with a real `flutter build linux --release` build.

---

## M40.7 — Studio-Wide Borderless Visual Craft, Brand-Free Naming, Zero-Clipping Responsive Layouts, & Ergonomic Hit Targets

1. **Zero Commercial Trademarks & Zero Internal Jargon**: Rename themes/presets to descriptive brand-free names (`Nordic Synth Dark`, `Arcade Synth Dark`, `Studio Daylight`, `Studio Graphite`, `Cyber Synth & Bass Chop`, migrating legacy saved keys), replace internal labels (`low_freq`, `4s/8s`, `.vibe / jj`, `JJ Working Copy`, `Tier 1`, cartoon gears), deduplicate `More ▾` vs. top bar, and deduplicate accessibility labels.
2. **Borderless Surfaces, Monochrome Inactive State & Responsive Perfection**: Strip extraneous borders across Piano Roll, Video Stage, Mix Console, Preferences tabs, and Slot-0 cards; keep unselected icons/tabs/pills strictly monochrome; fix Light-theme stereo meter palette; eliminate every clipped/truncated control across `1440×900`, `1280×720`, and `390×844` (dark & light); ensure ergonomic hit targets (`>= 24 px` desktop compact, `>= 40 px` mobile touch).

---

## M40.8 — O(1) Batched Multi-Clip Lens Mutations & Large-Session Latency Budget

1. **Single-Pass Multi-Clip & Incremental Lens Pipeline**: Eliminate per-clip `extract_document_lens` / `format_script` loops in multi-clip edits, batch multi-clip mutations into one parse + format + compile pass, and enforce `< 25 ms` per-intent latency on a 24-track / 64-bar session in an automated `Gate R`-verified integration test.

---

## M40.9 — Whole-Stack Release Seal (`M37.2` `4/4` + Linux Desktop Bundle), Full Suites, Live E2E, & Independent Live-Browser + Deep-Code Zero-Defect Certification

1. **Full Release Verification & Adversarial Re-Audit**: Rebuild all 53 stripped/gzipped web/WASM/native artifacts (`--profile wasm-release`, `--no-web-resources-cdn`, `m37_2` `4/4` green) plus `flutter build linux --release`, reload live `tona-server`, pass `lint_hygiene.py`, `check_no_studio_mocks.py`, workspace/`wasm32`/ARM Clippy `-D warnings`, `27/27` `rustdoc -D warnings`, Rust + `100%` Flutter + Vitest + comprehensive `e2e/m40_optimal_daw_e2e.spec.ts`, and loop `LOOP.md` Steps 3 & 4 (independent live Chromium screenshot/UX critic + independent end-to-end code/DSP critic) until `0` P0, `0` P1, and `0` P2 defects remain.
