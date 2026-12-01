# Tona Live Touch Studio & Collaborative Server TODO (`TODO_TONALANG.md`)

**Design Document**: [`docs/design/tona_flutter_live_studio_and_collab_server.md`](../design/tona_flutter_live_studio_and_collab_server.md)
**Execution Protocol**: `LOOP.md`

---

## Global Quality & Architecture Gates

1. **Strict `< 1200` Line File Ceiling**: Every `.rs` and `.dart` file MUST be strictly `< 1200` lines with zero grandfathered exceptions.
2. **Rust Single Source of Truth**: All parsing, AST span extraction, surgical code mutations, music theory, DSP module metadata (`ModuleRegistry`), audio rendering, live scope/spectrum/meter telemetry, collaborative `#<hash>` sessions, and `agy-bridge` + `md-tmpl` + `#[llm_tool]` agent execution live in `crates/tonalang` & `crates/audio_engine`.
3. **Strong Types & Zero Magic Literals**: Enhanced enums, sealed classes, exhaustive switches, and centralized constants in Rust and Dart.
4. **Zero Mocks & Zero Silent Fallbacks**: All tests and UI actions execute against the real Rust compiler, real `AudioRuntime`, real `ModuleRegistry`, and real HTTP/WebSocket collaborative server.

---

## Track Group 1: Direct-AST Surgical Span Lens & Code Mutator (`crates/tonalang/src/lens/`)

- [x] **VS.1.1: `TonaDocumentLens` & In-Code Touchable Value Span Extractor (`crates/tonalang/src/lens/mod.rs` & `values.rs`)** (validated)
  - **Specification**:
    - Parse `.tona` source into `TonaDocumentLens` containing:
      - `semantic_tokens: Vec<SemanticToken>`
      - `diagnostics: Vec<Diagnostic>`
      - `in_code_values: Vec<InCodeValueLens>` where each item captures exact byte span (`ByteSpan { start_byte, end_byte, line, column }`), token kind (`NumberUnit`, `SymbolTag`, `NoteChord`), raw text, numeric value, unit (`hz`, `khz`, `ms`, `s`, `bars`, `beats`, `db`), owner node/instrument ID, parameter name, and canonical range (`min`, `max`, `step`, `default_value`, `allowed_tags`) queried from `ModuleRegistry`.
    - Implement `apply_value_scrub(source: &str, start_byte: usize, end_byte: usize, new_value: f64, unit: Option<&str>) -> Result<SurgicalEditResult, String>` that formats the replacement literal with clean precision and preserves all surrounding code and comments.
    - Implement `apply_tag_selection(source: &str, start_byte: usize, end_byte: usize, new_tag: &str) -> Result<SurgicalEditResult, String>`.
  - **Required Verification Tests**:
    - `test_lens_extracts_in_code_numeric_and_tag_spans_with_module_metadata`: Verify `bpm: 138`, `cutoff: 420.hz`, `resonance: 0.75`, `waveform: #saw`, and `scale: #dorian` produce exact byte spans and `ModuleRegistry` bounds, and `apply_value_scrub` updates `420.hz` to `840.hz` while preserving comments and re-compiling with 0 errors.

- [x] **VS.1.2: Bi-Directional Piano Roll, Velocity & Probability Surgical Mutator (`crates/tonalang/src/lens/piano_roll.rs`)** (validated)
  - **Specification**:
    - Extract all melodic sequence calls (`.play([...])`, `.melody([...])`, `.notes([...])`, `.riff([...])`, `.arp([...])`, `.chords([...])`, `.stab([...])`) into `Vec<MelodicSequenceLens>`.
    - Each `MelodicSequenceLens` contains `instrument_id`, `method_name`, `section_name`, `step_duration_beats`, `array_span: ByteSpan`, and `steps: Vec<PianoRollStep>` (`step_index`, `is_rest`, `pitches: Vec<PianoRollPitch>`, `velocity: f32`, `duration_steps: f32`, `probability: f32`).
    - Implement surgical mutations:
      - `update_piano_roll_step(source: &str, seq_index: usize, step_index: usize, note_names: Vec<String>, velocity: f32, duration_steps: f32, probability: f32) -> Result<SurgicalEditResult, String>`
      - `append_piano_roll_step(source: &str, seq_index: usize, note_name: &str, velocity: f32) -> Result<SurgicalEditResult, String>`
      - `transpose_melodic_sequence(source: &str, seq_index: usize, semitones: i32) -> Result<SurgicalEditResult, String>`
  - **Required Verification Tests**:
    - `test_piano_roll_lens_extract_and_surgical_velocity_note_edit`: Parse a multi-track script, edit step pitches, velocities (`@0.92`), durations (`*2`), and probabilities (`?0.65`), and verify the resulting `.tona` code compiles and schedules matching `EVENT_NOTE_ON` velocities and durations in `CompiledGraph`.

- [x] **VS.1.3: Bi-Directional Percussion Step Matrix & Euclidean Mutator (`crates/tonalang/src/lens/drums.rs`)** (validated)
  - **Specification**:
    - Extract all percussion/step patterns (`.step([...])`, `.four()`, `.four_on_floor()`, `.backbeat()`, `.offbeat()`, `.euclid(hits, steps)`) into `Vec<DrumPatternLens>` with 16- or 32-step `Vec<DrumStepCell>` (`state: DrumStepState`, `velocity: f32`, `subdivision: u8`, `probability: f32`) and `call_span: ByteSpan`.
    - Implement surgical mutations:
      - `set_drum_step_cell(source: &str, pattern_index: usize, step_index: usize, state: DrumStepState, velocity: f32) -> Result<SurgicalEditResult, String>` (converts macro calls like `.four()` to explicit `.step([...])` when individual steps are customized, or updates `.step([...])` in place with `x`, `X`, `.`, `@vel`).
      - `set_drum_euclidean(source: &str, pattern_index: usize, hits: usize, steps: usize) -> Result<SurgicalEditResult, String>`.
  - **Required Verification Tests**:
    - `test_drum_pattern_lens_step_toggle_velocity_and_euclidean_rewrite`: Toggle hits, accents, ghost notes, and Euclidean parameters and verify surgical source rewrites compile cleanly.

- [x] **VS.1.4: Live Arrangement Section Lens, Reordering & On-the-Fly FX Chain Mutator (`crates/tonalang/src/lens/arrangement_and_fx.rs`)** (validated)
  - **Specification**:
    - Extract all `section "Name" (...) { ... }`, `at(...) { ... }`, and `loop(...) { ... }` blocks into `Vec<SectionLens>` with `name`, `start_beat`, `duration_beats`, `active_instruments`, and `statement_span: ByteSpan`.
    - Extract all instrument declarations and signal routing chains (`lead > chorus > delay > out`) into `Vec<InstrumentRoutingLens>` with `instrument_id`, `module_type`, `effects: Vec<ChainedEffectLens>`, and `pipe_span: Option<ByteSpan>`.
    - Implement surgical mutations:
      - `reorder_sections(source: &str, from_idx: usize, to_idx: usize) -> Result<SurgicalEditResult, String>`
      - `resize_section_beats(source: &str, section_idx: usize, new_duration_beats: f64) -> Result<SurgicalEditResult, String>`
      - `duplicate_section(source: &str, section_idx: usize, new_name: &str) -> Result<SurgicalEditResult, String>`
      - `insert_effect_into_chain(source: &str, instrument_id: &str, effect_module: &str) -> Result<SurgicalEditResult, String>`
      - `remove_effect_from_chain(source: &str, instrument_id: &str, effect_id: &str) -> Result<SurgicalEditResult, String>`
      - `spawn_instrument_in_script(source: &str, var_name: &str, module_type: &str) -> Result<SurgicalEditResult, String>`
      - `bake_punch_in_fx(source: &str, target_id: &str, fx_method: &str, args_code: &str, section_idx: Option<usize>) -> Result<SurgicalEditResult, String>`
    - Implement context-aware touch autocomplete (`get_touch_completions(source: &str, cursor_byte: usize) -> Vec<CompletionItem>`) and full module catalog (`get_module_library_catalog() -> Vec<ModuleCatalogEntry>`).
  - **Required Verification Tests**:
    - `test_arrangement_reorder_resize_duplicate_and_live_fx_chain_insertion`: Verify section reordering, resizing, duplication, spawning instruments, and inserting/removing FX hops produce valid, compilable `.tona` code with updated `CompiledGraph` connections.

---

## Track Group 2: Live AudioRuntime Seeking, Momentary Punch-In FX & Telemetry (`crates/tonalang/src/runtime/`)

- [x] **VS.2.1: Live Playhead Section Jumping, Seeking & Momentary Punch-In FX (`crates/tonalang/src/runtime/live_control.rs`)** (validated)
  - **Specification**:
    - Add `seek_to_beat(&mut self, target_beat: f64)` and `jump_to_section(&mut self, section_name: &str, quantized_beats: f64) -> Result<f64, String>` on `AudioRuntime` so live performers can jump around the song immediately or on the next bar boundary, resetting `next_event_idx` cleanly and sending all-notes-off to active voices.
    - Add `PunchInFxKind` enum (`Stutter16`, `Stutter32`, `TapeStop`, `SpinUp`, `DjFilterLp`, `DjFilterHp`, `SpaceWash`, `Freeze`, `BitCrush`, `RhythmicGate`, `SubDrop`) and `trigger_momentary_punch_in(&mut self, fx: PunchInFxKind, active: bool, intensity: f32)` on `AudioRuntime` that modulates active master/instrument parameters in real time while held and restores `locked_param_baselines` when released.
    - Add `capture_telemetry_frame(&self, last_left: &[f32], last_right: &[f32]) -> RuntimeTelemetryFrame` returning `current_beat`, `bpm`, `is_running`, `loop_length_beats`, `active_section`, `peak_l`, `peak_r`, `rms_l`, `rms_r`, `phase_correlation`, 128-point downsampled `scope_samples`, and 64-bin `spectrum_bins`.
  - **Required Verification Tests**:
    - `test_runtime_live_seek_section_jump_and_momentary_punch_in_fx`: Load a multi-section graph into `AudioRuntime`, jump between sections, engage and release momentary punch-in FX, and verify non-zero audio output, parameter restoration, and populated `RuntimeTelemetryFrame` scope/spectrum data.

---

## Track Group 3: `md-tmpl` + `#[llm_tool]` + `agy-bridge` Co-Producer Agent (`crates/tonalang/prompts/` & `src/agent_tools.rs`)

- [x] **VS.3.1: Strongly-Typed `md-tmpl` Prompt Templates & Expanded `#[llm_tool]` Suite (`crates/tonalang/prompts/` & `crates/tonalang/src/agent_tools.rs`)** (validated)
  - **Specification**:
    - Add `md-tmpl = "0.10"` and `typed-builder = "0.20"` (if needed by generated `md-tmpl` structs) to `crates/tonalang/Cargo.toml`.
    - Create `crates/tonalang/prompts/coproducer_system.tmpl.md` and `crates/tonalang/prompts/coproducer_user_turn.tmpl.md` using `types:` enums (`AgentTaskMode = enum(Compose, SoundDesign, MixMaster, Arrange, FixErrors)`), `untrusted str` sanitization on `current_code` and `user_request`, and diagnostic list iteration (`> {% for d in diagnostics %}`).
    - Add `surgical_edit_param` (`#[llm_tool]`) to `crates/tonalang/src/agent_tools.rs` alongside `search_dsp_modules`, `inspect_studio_graph`, `get_scale_notes`, `lint_mix_topology`, `compile_tonalang`, and `submit_composition`.
    - Enforce the strict tool prompt contract across all 7 tools: caveman-style single-paragraph description (`<= 700` bytes, no `\n`), every required schema parameter enclosed in backticks.
  - **Required Verification Tests**:
    - `test_md_tmpl_coproducer_templates_and_llm_tool_prompt_contracts`: Verify `coproducer_system` and `coproducer_user_turn` render cleanly across all `AgentTaskMode` variants, neutralize injected control tokens via `untrusted str`, and assert all 7 `#[llm_tool]` specs in `create_tonalang_tool_registry()` pass the 4 tool prompt contract invariants.

---

## Track Group 4: Collaborative `#<hash>` Sessions, WebSockets & Cloud/Disk Persistence (`crates/tonalang/src/collab/` & `src/bin/tona_server.rs`)

- [x] **VS.4.1: Hash-Addressed Session Manager, Span-Rebasing OT & Cloud/Disk Storage (`crates/tonalang/src/collab/`)** (validated)
  - **Specification**:
    - Create `crates/tonalang/src/collab/mod.rs`, `types.rs`, `storage.rs`, and `ws.rs`.
    - Implement `CollabSessionManager` managing concurrent sessions keyed by `session_hash: String` (URL-safe hash, e.g. `#s=8f4a2c1e9b03`).
    - Support concurrent surgical edits with automatic byte-span rebasing when `base_revision < current_revision` and spans are disjoint, full SHA-256 revision history (`SessionRevisionEntry`), peer cursor/section presence (`PeerPresence`), and shared live `AudioRuntime` + telemetry.
    - Implement `SessionStorageBackend` with atomic local disk persistence (`<dir>/sessions/<hash>.json`, `<dir>/sessions/<hash>.wal.jsonl`, and content-addressed `<dir>/snapshots/<sha256>.tona`) plus configurable Cloud Storage HTTP sync (`CloudStorageConfig`).
    - Expose RFC 6455 WebSocket server (`tungstenite`) and HTTP REST endpoints (`/api/sessions`, `/api/sessions/<hash>`, `/api/sessions/<hash>/edit`, `/api/sessions/<hash>/snapshots`, `/api/tona/lens`, `/api/tona/catalog`, `/ws/session/<hash>`) in `tona-server`.
  - **Required Verification Tests**:
    - `test_collab_session_concurrent_surgical_edits_wal_persistence_and_websocket_sync`: Spawn a live collaborative server with WebSocket support on an ephemeral port, connect two concurrent WebSocket peers to the same `#<hash>` session, perform concurrent surgical value and piano-roll edits, verify span-rebased convergence, verify peer cursor broadcasts, and verify disk/cloud snapshot round-trip persistence.

---

## Track Group 5: Rust C-ABI / FRB Native FFI Bridge (`crates/tonalang/src/ffi.rs`)

- [x] **VS.5.1: Thread-Safe C-ABI FFI Surface for Native Flutter (`crates/tonalang/src/ffi.rs`)** (validated)
  - **Specification**:
    - Create `crates/tonalang/src/ffi.rs` exporting clean, panic-safe `#[unsafe(no_mangle)] pub extern "C" fn` endpoints backed by an in-process `TonaNativeStudioInstance` (holding `AudioRuntime`, `CollabSessionManager`, current `.tona` source, and `TonaDocumentLens`):
      - `tona_studio_create(sample_rate: f32, storage_dir_ptr: *const c_char) -> *mut TonaNativeStudioInstance`
      - `tona_studio_destroy(handle: *mut TonaNativeStudioInstance)`
      - `tona_studio_execute_command_json(handle: *mut TonaNativeStudioInstance, request_json: *const c_char) -> *mut c_char`
      - `tona_studio_free_string(ptr: *mut c_char)`
    - Support strongly-typed tagged `StudioBridgeRequest` / `StudioBridgeResponse` commands in `crates/tonalang/src/ffi.rs` so both Native FFI (`tona_studio_execute_command_json`) and HTTP/WebSocket share the **exact same Rust handler and DTO types** (100% parity between Native and Web!).
  - **Required Verification Tests**:
    - `test_ffi_c_abi_roundtrip_lens_surgical_edit_audio_render_and_collab`: Call the C-ABI functions directly in a Rust integration test, verifying studio creation, lens inspection, surgical value/piano-roll/drum/FX mutations, audio block stepping with live scope/spectrum telemetry, and memory deallocation.

---

## Track Group 6: Flutter Live Touch Studio Application (`tona/`)

- [x] **VS.6.1: Flutter Project Scaffolding, Strongly-Typed Domain Models & Dual FFI/WebSocket Bridge (`tona/lib/src/core/`)** (validated)
  - **Specification**:
    - Create `tona/` with `pubspec.yaml` (`ffi`, `http`, `web_socket_channel`, `crypto`, `collection`, `meta`).
    - Implement `lib/src/core/constants/app_constants.dart` (calm studio color palette, layout constants, typography, touch target minimums, FFI library search paths).
    - Implement strongly-typed domain models (`lib/src/core/models/studio_models.dart`) with enhanced enums (`SemanticTokenKind`, `InCodeTokenKind`, `DrumStepState`, `StudioWorkbenchTab`, `PunchInFxKind`, `AgentTaskMode`) and sealed classes (`StudioBridgeEvent`).
    - Implement `lib/src/core/bridge/tona_rust_bridge.dart` loading `libtonalang.so` via `dart:ffi` on native platforms and connecting via WebSockets (`ws://<host>:<port>/ws/session/<hash>`) + HTTP for multiplayer/browser sessions.

- [x] **VS.6.2: Syntax-Highlighted Code Editor, In-Code Touch Value Ribbon & Touch Autocomplete (`tona/lib/src/features/editor/`)** (validated)
  - **Specification**:
    - Implement `TonaSyntaxTextController` coloring every token via Rust's `SemanticToken` stream (`keyword`, `note`, `chord`, `tag`, `number`, `string`, `operator`, `type`, `variable`) with inline diagnostic indicators and peer cursor badges.
    - Implement `InCodeValueTouchRibbon`: touch-friendly scrub sliders, rotary/linear drag controls, `-10% / -1 / +1 / +10%` step buttons, and `#tag` selector pills for every `InCodeValueLens` on the active line or pinned list, dispatching live parameter updates + surgical code edits.
    - Implement `TouchAutocompleteBar`: horizontal 1-tap completion strip powered by Rust's `get_touch_completions`.

- [x] **VS.6.3: Bi-Directional Scale Piano Roll, Velocity Lane & Percussion Matrix (`tona/lib/src/features/sequencer/`)** (validated)
  - **Specification**:
    - Implement `PianoRollTouchStudio`:
      - Sequence selector pill strip (switching between all `.play`/`.melody`/`.notes`/`.chords` calls in the script).
      - Interactive 2D pitch/step canvas (`CustomPainter` + touch gestures) with scale-locked/chromatic toggle, tap to toggle notes, horizontal drag to resize duration, transpose `-12 / -1 / +1 / +12` buttons, and audible note preview via `inject_midi_event`.
      - Synchronized bottom **Velocity & Probability Stalk Editor** where vertical touch drag adjusts per-step velocity (`0.0..1.0`) and probability (`0.0..1.0`), surgically updating the `.tona` code in real time.
    - Implement `DrumMatrixTouchStudio`:
      - 16/32-step touch grid for all drum/percussion patterns in the script (`Off`, `Hit`, `Accent`, `Ghost`, `Roll2`, `Roll4`), per-step vertical drag velocity bars, and interactive Euclidean (`hits`, `steps`) sliders.

- [x] **VS.6.4: Live Section Arranger, On-the-Fly FX Rack, Punch-In FX Pad Strip & 157-Module Library (`tona/lib/src/features/live_performance/`)** (validated)
  - **Specification**:
    - Implement `LiveSectionArrangerPanel`: flat divider timeline of all song sections, 1-tap quantized **Jump to Section** during playback, move up/down reordering, bar duration steppers, and 1-tap section duplication.
    - Implement `LiveFxChainAndPunchInPanel`:
      - Per-instrument routing chain viewer (`synth > filter > chorus > out`) with `+ Add Effect` picker and 1-tap remove/bypass.
      - 10 momentary touch-hold **Punch-In FX Pads** (`Stutter 1/16`, `Stutter 1/32`, `Tape Stop`, `Spin Up`, `DJ Filter LP`, `DJ Filter HP`, `Space Wash`, `Freeze`, `BitCrush`, `Sub Drop`) with intensity slider and `"Bake to Script"` button.
    - Implement `ModuleLibraryBrowserPanel`: searchable catalog of all 157 DSP modules from `ModuleRegistry` with category filters, parameter specs/ranges/units, and 1-tap `"Spawn Instrument"` or `"Insert Effect"`.

- [x] **VS.6.5: 60 FPS Live Engine Visualizations, Collaborative `#<hash>` Bar & AI Co-Producer Drawer (`tona/lib/src/features/visualizers_and_collab/`)** (validated)
  - **Specification**:
    - Implement `LiveTelemetryVisualizerBar` (`CustomPainter` driven by 60 FPS ticker + Rust `RuntimeTelemetryFrame`): real-time Oscilloscope waveform, 64-bin FFT Spectrum Analyzer, Stereo L/R Peak & RMS meters, and beat/bar phase progress indicator.
    - Implement `CollabSessionDialogAndBar`: active `#<session_hash>` badge, peer presence avatars/cursors, join-by-hash input, snapshot creation, and revision history restore list.
    - Implement `AiCoProducerDrawer`: `AgentTaskMode` selector (`Compose`, `Sound Design`, `Mix & Master`, `Arrange`, `Fix Errors`), quick prompt chips, live `#[llm_tool]` trace list, code diff preview, and 1-tap `"Apply Composition"`.

- [x] **VS.6.6: End-to-End Flutter + Rust FFI & WebSocket Verification Suite (`tona/test/`)** (validated)
  - **Specification**:
    - Load real Roboto fonts in widget tests (`loadRealTestFonts()`) and bind directly to the compiled `libtonalang.so` native library.
    - Verify syntax highlighting, in-code value scrubbing mutating `.tona` source, touch autocomplete insertion, piano roll note & velocity editing mutating `.tona` source, drum step & Euclidean editing, live section jumping & reordering, live FX insertion/removal & punch-in FX pads, 157-module library browsing & spawning, 60 FPS oscilloscope/spectrum rendering from real `AudioRuntime` audio samples, collaborative `#<hash>` session sync, and AI Co-Producer drawer interactions.
    - Pass `flutter analyze --no-pub` (0 issues), `flutter test` (100% pass), `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings), `cargo test -p tonalang` (100% pass), and `python3 scripts/lint_hygiene.py` (0 violations).
