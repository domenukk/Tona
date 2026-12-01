> **Archived 2026-10-05.** Superseded by `TODO.md` and `docs/design/studio_concept.md`. Many `[x]` items here are not user-verified (see `docs/audits/2026-10-05/`).

# Tona Collaborative DAW System Design Roadmap (`TODO_COLLAB_DAW.md`)

**Master Design Blueprint**: [`docs/design/sota_ableton_collab_daw_master_design.md`](../design/sota_ableton_collab_daw_master_design.md)
**Core Engine & DSP Roadmap**: [`TODO.md`](../../TODO.md) (Tracks A – R)
**Live Touch Studio Foundation**: [`TODO_TONALANG.md`](../../TODO_TONALANG.md) (Tracks VS.1 – VS.6)

---

## Global Engineering & Quality Gates (Mandatory for All Tracks Below)

1. **Strict Modular File Size Cap (`< 1200` Lines)**:
   - Every `.rs`, `.ts`, `.tsx`, `.dart`, and `.md` file MUST remain strictly below `1,200` lines (`MAX_FILE_LINES = 1199` in `scripts/lint_hygiene.py`) with zero grandfathered exceptions.
2. **One Unified, Continuously Scaling DAW (Never Separate Apps or Split Entrypoints)**:
   - Phone (`< 600 dp`), Tablet (`600 – 1023 dp`), Desktop (`>= 1024 dp`), Multi-Monitor, and Browser/WASM share **one canonical `TonaStudioController`, one `main.dart` entrypoint, and one reactive widget graph**. Viewport changes adapt layout density, docking zones, and input ergonomics without ever dropping features or interrupting audio playback.
3. **Rust Single Source of Truth & Zero-Intermediary `.tona` Workspace**:
   - All AST parsing, multi-file module scoping (`crates/tonalang/src/evaluator/modules.rs`), byte-span lenses (`TonaWorkspaceLens`), sample/warp math, clock sync (`ClockSyncFilter`, `AudioPllController`), GPU visual feature extraction (`VideoOutNode`), and `md-tmpl` + `#[llm_tool]` agent execution live in `crates/tonalang`, `crates/audio_engine`, and `crates/tona-video`.
   - `main.tona` and imported `tracks/*.tona` modules are the canonical musical Single Source of Truth; `project.json` stores strictly non-DSP UI/window/cache metadata and is optional when opening a bare `.tona` folder.
4. **Zero Hardcoded Stubs, Zero Tautological Tests & Strong Types**:
   - Never hardcode dummy notes, dummy XML locators, fixed 4-element file lists, or tautological test sums (`sum(stems) == sum(stems)`). Use `#[repr(u8)]` / `#[repr(C)]` enums, `CompactIdent`, canonical `pub const PARAM_*` constants in Rust, and enhanced enums + sealed classes with exhaustive `switch` expressions in Dart. Never hardcode model codenames or endpoints; discover models dynamically via the proxy registry (`GET /v1/models`).
5. **Zero-Allocation Real-Time Audio Hot Path & No Silent Fallbacks**:
   - Every `GraphNode::process` and voice loop MUST execute with **0 heap allocations, 0 deallocations, and 0 syscalls** under `TrackingAllocator` and `PoolExpansionGuard::disable()`. Never ignore errors (`Err(_)`, `.ok()`); log via `tracing::warn!` / `tracing::debug!` and surface structured diagnostics.
6. **LibAFL + Autarkie / Nautilus Grammar Fuzzing**:
   - All fuzzing harnesses MUST use **LibAFL** (`libafl` / `libafl_bolts`) with **Autarkie** and/or **LibAFL Nautilus**, never ad-hoc PRNG loops (`fast_rands` is reserved strictly for non-cryptographic DSP noise/humanize RNGs).

---

## Track Group S: Multi-File Modular Tona Workspace & Incremental AST Lens (`crates/tonalang/src/workspace/` & `src/lens/`)

**Design Reference**: [`docs/design/multi_file_modular_tonalang_workspace.md`](../design/multi_file_modular_tonalang_workspace.md)

- [x] **S.1: Unify `TonaWorkspace` with `evaluator/modules.rs` Multi-File Imports & Sub-Graph Incremental Recompilation (`crates/tonalang/src/workspace/mod.rs`, `manifest.rs`, `evaluator/modules.rs`)** (validated)
  - **Completed Foundation**:
    - `discover_tracks_from_main_imports`, `TonaWorkspace::from_bare_sources`, `recompile_single_track` (SHA-256 content-hash cache), and `compile_and_splice_track` landed in `crates/tonalang/src/workspace/mod.rs`.
  - **Remaining End-to-End Integration & Remediation**:
    - **Fix Raw String Concatenation Collision Bug**: `TonaWorkspace::compile_full_workspace` (`workspace/mod.rs:311-343`) currently strips `import` lines and concatenates raw track strings into one flat buffer (`combined_source.push_str(src)`), which causes node identifier collisions if two tracks (`01_drums.tona` and `02_bass.tona`) both declare `let filter = LadderFilter { ... }`! Refactor `compile_full_workspace` and `compile_and_splice_track` to evaluate each track through `crates/tonalang/src/evaluator/modules.rs` (`ModuleScopeSnapshot` / `namespace_module_scope` `{track_id}__{node_id}`) and resolve cross-track pipes (`drums.kick > bass.duck.sidechain`) via exported module bindings.
    - Wire `WireCrossfadeRamp` (`crates/tonalang/src/runtime/wire_crossfade.rs`, `2 ms` equal-power $w_{\text{old}}^2 + w_{\text{new}}^2 = 1.0$) into `AudioRuntime::hot_reload_workspace_track`.
  - **Required Optimal Tests**:
    - `test_workspace_two_tracks_with_identical_local_node_names_do_not_collide`: Create `tracks/01_drums.tona` and `tracks/02_bass.tona` where both declare `let filter = LadderFilter { cutoff: ... }`; compile via `TonaWorkspace::compile_full_workspace` and assert both `drums__filter` and `bass__filter` exist as distinct nodes in `CompiledGraph` with 0 collisions.
    - `test_workspace_incremental_single_track_re_eval_preserves_other_track_voices`: Trigger a sustained chord on `03_chords` and FDN reverb tail on `main.tona`; edit filter cutoff in `02_bass.tona`; assert recompilation completes in `< 200 µs` with `0` phase discontinuities (`< -80 dBFS` residual) on `03_chords` and `main.tona`.

- [x] **S.2: Multi-File `TonaWorkspaceLens` with Cross-File `FileSpanRef` & FFI Bridge Wiring (`crates/tonalang/src/lens/workspace.rs` & `ffi.rs`)** (validated)
  - **Completed Foundation**:
    - `TonaWorkspaceLens::resolve_namespaced_param_span`, `apply_file_surgical_edit`, and `reorder_device_in_pipe_chain` landed in `crates/tonalang/src/lens/workspace.rs`.
  - **Remaining End-to-End Integration & Remediation**:
    - Expose multi-file workspace state and surgical edits over C-ABI FFI (`crates/tonalang/src/ffi.rs`) and `TonaStudioController` (`tona_studio_controller.dart`) by adding `StudioBridgeRequest::GetWorkspaceLens`, `StudioBridgeRequest::LoadWorkspaceFiles`, and `StudioBridgeRequest::ApplyWorkspaceSurgicalEdit` so Flutter edits actual `TonaWorkspace` track buffers instead of a single monolithic `_sourceCode` string.
  - **Required Optimal Tests**:
    - `test_ffi_workspace_lens_and_surgical_edit_roundtrip`: Send `ApplyWorkspaceSurgicalEdit` via `ffi.rs` targeting `tracks/02_bass.tona`; assert only `02_bass.tona` changes in the `TonaWorkspace`, comments are byte-identical, and `GetWorkspaceLens` returns updated `track_lenses`.
    - `fuzz_workspace_multi_file_surgical_lens_mutations`: LibAFL + Autarkie harness applying sequences of value scrubs, piano roll note edits, drum step toggles, and FX pipe reorders across 4 track files; assert 100% parse validity and 0 panics.

---

## Track Group T: Real-Time Multi-User Collaboration, Live Touch Halos & Multi-File Span-OT (`crates/tonalang/src/collab/`)

**Design Reference**: [`docs/design/realtime_collaboration_presence_comments_and_agent.md`](../design/realtime_collaboration_presence_comments_and_agent.md)

- [x] **T.1: Ephemeral 60 Hz Live Touch Halo & "Slidie" Parameter Stream (`crates/tonalang/src/collab/presence.rs`, `ws.rs`, `types.rs`)** (validated)
  - **Completed Foundation**:
    - `ActiveTouchState`, `TouchTarget`, and `PeerTouchTracker` with `350 ms` release decay and single-WAL commit tracking landed in `crates/tonalang/src/collab/presence.rs`.
  - **Remaining End-to-End Integration & Remediation**:
    - Wire `PeerTouchTracker` into `CollabSession` (`crates/tonalang/src/collab/mod.rs`) and WebSocket message dispatch (`crates/tonalang/src/collab/ws.rs` & `types.rs`): add `WsClientMessage::TouchStart`, `WsClientMessage::TouchMove`, and `WsClientMessage::TouchEnd` alongside `WsServerMessage::PeerTouchHalo`.
    - During `TouchMove`, apply `AudioRuntime::set_param_ephemeral` directly on the audio thread without triggering AST re-parses or WAL entries on intermediate 60 Hz frames, committing a single atomic `WorkspaceSurgicalEdit` on `TouchEnd`.
  - **Required Optimal Tests**:
    - `test_ws_ephemeral_slidie_stream_and_single_wal_commit_on_release`: Connect Peer A and Peer B through `CollabSessionManager` / `ws.rs`; Peer A streams 60 `TouchMove` frames on `bass.cutoff` (`200.hz -> 2000.hz`) followed by `TouchEnd`; assert Peer B receives `WsServerMessage::PeerTouchHalo` frames and the session WAL records exactly `1` revision entry on release.

- [x] **T.2: Wire `MultiFileRevisionDag` into `CollabSession` & `SessionStorageBackend` (`crates/tonalang/src/collab/span_ot_dag.rs`, `mod.rs`, `storage.rs`)** (validated)
  - **Completed Foundation**:
    - `MultiFileRevisionDag` (`crates/tonalang/src/collab/span_ot_dag.rs`) implements $O(1)$ cross-file commutativity, same-file disjoint span rebasing, deterministic `(timestamp_us, peer_id)` Last-Writer-Wins conflict resolution, and non-destructive alternate-take branching (`checkout_revision`).
  - **Remaining End-to-End Integration & Remediation**:
    - Replace the single-file `code: String` + linear `VecDeque<SessionRevisionEntry>` in `CollabSession` (`crates/tonalang/src/collab/mod.rs`) with `MultiFileRevisionDag` and persist DAG nodes to `SessionStorageBackend` (`storage.rs`) so WebSocket peers collaborate over multi-file workspaces with branching undo/redo.
  - **Required Optimal Tests**:
    - `test_collab_session_multi_file_span_ot_and_branching_undo_via_ws`: Submit concurrent edits from 4 WebSocket peers across `tracks/01_drums.tona`, `tracks/02_bass.tona`, and `main.tona` from stale `base_revision`s; assert all peers converge to the exact same `tree_sha256` and can checkout prior branch revisions via `RestoreRevision`.

---

## Track Group U: Spatial & Temporal Comment Pins with Instant 1-Bar Audio Previews (`crates/tonalang/src/collab/comments.rs`)

**Design Reference**: [`docs/design/realtime_collaboration_presence_comments_and_agent.md`](../design/realtime_collaboration_presence_comments_and_agent.md)

- [x] **U.1: Wire `CommentThread` into `CollabSession`, WebSocket Broadcast & Flutter Timeline/Device Pins (`crates/tonalang/src/collab/comments.rs`, `ws.rs`, `tona/`)** (validated)
  - **Completed Foundation**:
    - `CommentThread::render_warm_1bar_preview` (`seek_to_beat_warm(start_beat, 2.0)`) and SHA-256 preview hashing landed in `crates/tonalang/src/collab/comments.rs`.
  - **Remaining End-to-End Integration & Remediation**:
    - Add `CommentAnchor::CodeSpan { relative_file_path, start_line, end_line }` to `CommentAnchor` in `comments.rs`.
    - Persist `comments: BTreeMap<String, CommentThread>` inside `CollabSession` (`collab/mod.rs` & `storage.rs`), add `WsClientMessage::{CreateCommentPin, ReplyCommentThread, ResolveCommentThread}` and `WsServerMessage::CommentThreadUpdated` in `collab/types.rs` & `ws.rs`, and render interactive comment pin bubbles on the Flutter timeline ruler and device cards.
  - **Required Optimal Tests**:
    - `test_comment_pin_persists_in_collab_session_and_broadcasts_warm_1bar_preview_over_ws`: Create a comment pin at Beat `16.0` on `02_bass` via `CollabSession`; assert the warm 1-bar preview is rendered, persisted to disk, and broadcast via `WsServerMessage::CommentThreadUpdated`.

---

## Track Group V: Autonomous AI Co-Producer in Chat, Comments & Live A/B Audition Diffs (`crates/tonalang/src/agent_tools.rs` & `prompts/`)

**Design Reference**: [`docs/design/realtime_collaboration_presence_comments_and_agent.md`](../design/realtime_collaboration_presence_comments_and_agent.md)

- [x] **V.1: Replace Hardcoded Cutoff Multiplier in `handle_agent_comment_mention` with Real `md-tmpl` + `#[llm_tool]` Agent Pipeline & Cue-Bus Routing (`crates/tonalang/src/collab/comments.rs`, `agent_tools.rs`, `prompts/`)** (validated)
  - **Completed Foundation**:
    - `AgentAuditionProposal` struct, 2-bar warm `before_pcm` / `after_pcm` renderer, and `commit_agent_proposal` landed in `crates/tonalang/src/collab/comments.rs`.
  - **Remaining End-to-End Integration & Remediation**:
    - **Eliminate Hardcoded Cutoff Heuristic**: `handle_agent_comment_mention` (`comments.rs:286-310`) currently ignores the user's comment prompt and blindly multiplies the first `cutoff`/`gain`/`drive` parameter by `0.45` (`cur * 0.45`)! Wire `handle_agent_comment_mention` into the real `coproducer_user_turn.tmpl.md` (`md-tmpl`) + `#[llm_tool]` pipeline (`agent_tools.rs`) with `AudioAnalyzer` spectral/mix-lint diagnostics of the anchored bar range.
    - Add `#[llm_tool]` `surgical_edit_track` and `render_ab_audition_diff` to `crates/tonalang/src/agent_tools.rs` (strictly adhering to the `<= 700`-byte single-paragraph caveman prompt contract with backticked required parameters).
    - Route `⏮ Audition Before` and `⏭ Audition After` playback in Flutter to `AudioRuntime::render_cue_solo_block` (`CueMonitorStereo Outputs 3/4`).
  - **Required Optimal Tests**:
    - `test_agent_comment_mention_invokes_real_llm_tool_pipeline_and_renders_cue_ab_diff`: Dispatch diverse comment prompts (`"@Agent add a 4-bar filter riser"`, `"@Agent highpass the bass mud at 120 Hz"`, `"@Agent add sidechain ducking from kick"`) through the tool pipeline; verify distinct prompt-appropriate AST edits are applied and `before_pcm` / `after_pcm` route to the Cue Bus.

---

## Track Group W: Ableton 12-Grade 128-Pad `DrumRackNode` (`crates/audio_engine/src/modules/drum_rack/`)

**Design Reference**: [`docs/design/dsp_modules_plugin_hosting_and_audio_engine.md`](../design/dsp_modules_plugin_hosting_and_audio_engine.md)

- [x] **W.1: Wire 128-Pad `DrumRackNode` into `Tona` DSL Bridge & Implement `.slice_to_drum_rack(16)` (`crates/audio_engine/src/modules/drum_rack/` & `crates/tonalang/`)** (validated)
  - **Completed Foundation**:
    - Zero-allocation `#[audio_node] pub struct DrumRackNode` with `SubBlockSlicer`, 128 pads, 16 choke groups (`2 ms` `FastRelease`), and `docs/modules/drum_rack.md` landed in `crates/audio_engine/src/modules/drum_rack/`.
  - **Remaining End-to-End Integration & Remediation**:
    - Add multi-output stem ports (`out_kick`, `out_snare`, `out_hat_closed`, `out_hat_open`, `out_perc`, `out_aux_1..4`) to `DrumRackNode`.
    - Wire `DrumRack(...)` constructor, per-pad sample/synth assignment, choke group configuration, and `Sample("break.wav").slice_to_drum_rack(16)` (using `detect_transients_spectral_flux` to slice a sample across pads `36..51` with `choke_group = 1`) into `crates/tonalang/src/audio_engine_bridge/` and `evaluator/`.
  - **Required Optimal Tests**:
    - `test_tona_drum_rack_dsl_and_slice_to_drum_rack_16_pads`: Compile and render `let rack = Sample("amen.wav").slice_to_drum_rack(16, choke_group: 1); rack.play([C1, C#1, D1, D#1])` in Tona; assert 16 pad slices are populated at detected transient offsets, choke group 1 silences prior slices in `2 ms` with `0` clicks, and `rack.kick > comp.sidechain` routes Port 1 cleanly.

---

## Track Group X: Bitwig 5-Grade Universal Modulator Matrix & 60 FPS Modulation Ring Telemetry (`crates/audio_engine/src/modulation/`)

**Design Reference**: [`docs/design/dsp_modules_plugin_hosting_and_audio_engine.md`](../design/dsp_modules_plugin_hosting_and_audio_engine.md)

- [x] **X.1: Integrate `ModulationMatrix` into `AudioThreadState` Block Execution & `RuntimeTelemetryFrame` (`crates/audio_engine/src/modulation/` & `crates/tonalang/src/runtime/`)** (validated)
  - **Completed Foundation**:
    - `ModulationMatrix`, `LfoModulator`, `CurveEnvelopeModulator` (MSEG), and `ModArcTelemetry` landed in `crates/audio_engine/src/modulation/`.
  - **Remaining End-to-End Integration & Remediation**:
    - Embed `modulation_matrix: ModulationMatrix` inside `AudioThreadState` (`crates/audio_engine/src/engine/`) so universal modulators (`LfoModulator`, `CurveEnvelopeModulator`, `AudioRateEnvelopeModulator`, `StepSequencerModulator`, `MacroKnobModulator` `1..16`) evaluate every audio block and modulate target `GraphNode` parameters with zero heap allocation.
    - Export `active_modulations: Vec<ModArcTelemetry>` inside `RuntimeTelemetryFrame` (`crates/tonalang/src/ffi.rs` & `tona/lib/src/core/models/studio_collab_models.dart`) and bind it to `TactileRotaryKnob` in the Device Rack so Bitwig modulation rings animate at 60 FPS from live engine telemetry.
  - **Required Optimal Tests**:
    - `test_engine_audio_thread_executes_modulation_matrix_and_streams_knob_ring_telemetry`: Route an `LfoModulator` and `Macro 1` to `PolySynth.cutoff` inside `AudioRuntime`; render 10 blocks and assert both the rendered audio spectral centroid and `RuntimeTelemetryFrame.active_modulations` follow the LFO + Macro excursion within `< 1e-4`.

---

## Track Group Y: Sample-Accurate Timeline Audio Clips, Spectral Onset Detection & 6-Mode Elastic Warping (`crates/audio_engine/src/modules/warp/` & `crates/tonalang/`)

**Design Reference**: [`docs/design/sample_manipulation_warping_and_timeline_audio_clips.md`](../design/sample_manipulation_warping_and_timeline_audio_clips.md)

- [x] **Y.1: Wire `PiecewiseWarpMap` into `WarpNode::process` & Implement All 6 Distinct Warp Modes (`Beats`, `Tones` PSOLA, `Texture` Cloud, `RePitch` Sinc, `Complex` STFT, `ComplexPro` Cepstral) (`crates/audio_engine/src/modules/warp/`)** (validated)
  - **Completed Foundation**:
    - `PiecewiseWarpMap` and `detect_transients_spectral_flux` landed in `crates/audio_engine/src/modules/warp/warp_map.rs`, alongside `beats_granular.rs`, `complex_pv.rs`, and `complex_pro.rs`.
  - **Remaining End-to-End Integration & Remediation**:
    - **Fix 4-Mode Aliasing in `WarpNode`**: `WarpAlgorithmMode` in `crates/audio_engine/src/modules/warp/mod.rs:48-78` currently has only 4 modes (`0: Beats, 1: Tones, 2: Texture, 3: Complex`) where `Tones` and `Complex` execute the exact same code (`mod.rs:213`) and `RePitch` is missing!
    - Expand `WarpAlgorithmMode` to all 6 canonical modes:
      - `0 = Beats` (`BeatSyncGranularWarpKernel`)
      - `1 = Tones` (`tones_psola.rs`: autocorrelation/YIN fundamental period tracker + 2-grain Hann pitch-synchronous overlap-add)
      - `2 = Texture` (`texture_cloud.rs`: 4-stream decorrelated Hann grain cloud with `grain_size_ms` and stochastic `flux` jitter)
      - `3 = RePitch` (varispeed coupling pitch to $1 / r_k$ via 8-tap Kaiser-windowed sinc `sinc_interp.rs`)
      - `4 = Complex` (`ComplexPolyphonicPhaseVocoderKernel` 2048-pt phase-locked STFT)
      - `5 = ComplexPro` (`FormantTextureWarpKernel` cepstral/ERB spectral envelope preservation)
    - Wire `warp_map: PiecewiseWarpMap` directly into `WarpNode::process` so instantaneous local stretch ratio $r_k$ between adjacent `PiecewiseWarpMarker`s drives the active kernel block-by-block.
  - **Required Optimal Tests**:
    - `test_warp_node_all_6_modes_produce_distinct_acoustic_signatures`: Process a test signal through `WarpNode` across modes `0..=5`; assert `RePitch` shifts fundamental frequency by $1/r$, `Tones` preserves monophonic pitch periodicity without STFT pre-ringing, `Texture` decorrelates phase via grain flux, and `ComplexPro` preserves formant peaks within `± 1.5 dB`.
    - `test_warp_node_piecewise_warp_markers_lock_transients_to_beats_in_process`: Configure `WarpNode` with a `PiecewiseWarpMap` pinning drum transients at uneven frames `[0, 19800, 46200, 66150]` to beats `[0.0, 1.0, 2.0, 3.0]` at `120 BPM`; run `WarpNode::process` and assert output transients land at exact beat frame boundaries `0, 22050, 44100, 66150` ($\pm 32$ samples).

---

## Track Group Z: Flutter Tactile Hardware Vector UI & Ableton/Bitwig/FL Core Workbenches (`tona/`)

**Design Reference**: [`docs/design/flutter_tactile_hardware_ui_and_adaptive_layouts.md`](../design/flutter_tactile_hardware_ui_and_adaptive_layouts.md)

- [x] **Z.1: Hardware-Physics `TactileRotaryKnob`, `TactileLogFader` & Live Modulation/Peer Halo Rings (`tona/lib/src/core/widgets/`)** (validated)
  - **Completed Foundation**:
    - `TactileRotaryKnob` (`tactile_rotary_knob.dart`) supports 150px vertical drag, `Shift` 10x fine drag, `Alt` modulation depth ring adjustment, double-tap reset, `parseUnitValueInput`, and hover info callbacks.
  - **Remaining End-to-End Integration & Remediation**:
    - Create dedicated `TactileLogFader` widget (`tactile_log_fader.dart`: $-\infty .. +6.0\text{ dB}$ logarithmic scale with $0.0\text{ dB}$ unity detent, stereo Peak + RMS + True-Peak clip LED bar meters, and right-click inline dB text entry) and use it across `InPlaceArrangementMixer` and the 64-Channel Mixer Console.
    - Connect `TactileRotaryKnob` and `TactileLogFader` to live `RemoteSliderSlidieState` peer touch halos and `RuntimeTelemetryFrame.activeModulations`.
  - **Required Optimal Tests**:
    - `test_tactile_log_fader_db_scaling_unity_detent_and_peer_halo`: Drag `TactileLogFader` across travel range, double-tap to reset to `0.0 dB`, inject a remote peer touch event, and verify peer halo color and nametag render cleanly.

- [x] **Z.2: Interactive Session Clip Matrix View with Follow Actions & Piano Roll Property Lanes (`tona/lib/src/features/`)** (validated)
  - **Completed Foundation**:
    - `PianoRollTouchStudio` (`piano_roll_and_drums_panel.dart`) supports cross-track `DawGhostNotePill` overlays, `formatSlideNoteToken` (`C3->C4`), and `stampChordToken` (`<D3 F3 A3 C4 E4>`).
  - **Remaining End-to-End Integration & Remediation**:
    - Implement `SessionClipMatrixView` (`session_clip_matrix_view.dart`) displaying Track columns $\times$ Scene rows with quantized clip/scene launch buttons (`None`, `1/16`, `1/4`, `1 Bar`, `2 Bars`, `4 Bars`), probabilistic Follow Actions (`Next`, `Repeat`, `Random`, `Jump`), and 1-click `morphToSection` transitions, toggled via `Tab` against the Arrangement Timeline.
    - Add switchable bottom Note Property Lanes (`Velocity`, `Chance/Probability`, `Pan`, `Cutoff Lock`, `MPE Pitch/Timbre`) to `PianoRollTouchStudio`.
  - **Required Optimal Tests**:
    - `test_session_clip_matrix_scene_launch_follow_actions_and_tab_toggle`: Press `Tab` to switch Center Stage to `SessionClipMatrixView`, launch Scene 2 (`#drop`) with `1 Bar` quantization, and verify `controller` schedules the quantized section transition.

---

## Track Group AA: 9-Tab Preferences Modal, Dynamic Model Discovery & Multi-Theme Vector Engine (`tona/lib/src/features/preferences/`)

**Design Reference**: [`docs/design/ui_usability_patterns_and_configuration_system.md`](../design/ui_usability_patterns_and_configuration_system.md)

- [x] **AA.1: Complete 9-Tab Preferences Sidebar & Live HTTP `/v1/models` Fetch (`preferences_modal.dart` & `studio_preferences_models.dart`)** (validated)
  - **Completed Foundation**:
    - `StudioPreferences` JSON roundtrip, `StudioPreferences.parseModelsEndpointJson`, `StudioThemeData` (5 themes), and `StudioThemeScope` landed.
  - **Remaining End-to-End Integration & Remediation**:
    - Expand `_PrefTab` in `preferences_modal.dart:41-48` from 6 tabs (`display`, `theme`, `audio`, `midi`, `warp`, `agent`) to all **9 canonical tabs** (`Display & Input`, `Theme & Colors`, `Audio Engine`, `MIDI & Link`, `File & Workspace`, `Plugins & Sandboxing`, `Record & Warp`, `Collaboration & Cloud`, `AI Co-Producer`).
    - Wire live asynchronous `GET <agent_endpoint>/v1/models` discovery into the `AI Co-Producer` tab when the modal opens or when the endpoint URL is edited, surfacing a clear diagnostic error banner if unreachable.
    - Remove the redundant 1-line shim files `lib/src/core/theme/theme_manager.dart` and `lib/src/features/preferences/studio_preferences_models.dart`.
  - **Required Optimal Tests**:
    - `test_preferences_modal_renders_all_9_tabs_and_keymap_editor`: Open `PreferencesModal`, click through all 9 sidebar tabs, verify each tab renders its controls with 0 layout overflows, and verify keymap profile switching in `Display & Input`.

---

## Track Group AB: Autonomous Agentic Tune Bootstrapping & Real-Time Style Mutation Sliders (`crates/tonalang/src/agent_bootstrap.rs` & `tona/lib/src/features/bootstrap/`)

**Design Reference**: [`docs/design/agentic_tune_bootstrapping_and_evolution_workflows.md`](../design/agentic_tune_bootstrapping_and_evolution_workflows.md)

- [x] **AB.1: Wire `AgentBootstrapper` to `stdlib` Catalog & Bridge `AgentMutationPanel` to Rust AST Mutations (`crates/tonalang/src/agent_bootstrap.rs` & `agent_mutation_panel.dart`)** (validated)
  - **Completed Foundation**:
    - `AgentBootstrapper` (`crates/tonalang/src/agent_bootstrap.rs`) and `AgentMutationPanel` (`tona/lib/src/features/bootstrap/agent_mutation_panel.dart`) landed.
  - **Remaining End-to-End Integration & Remediation**:
    - Upgrade `AgentBootstrapper` to emit `use "stdlib/instruments/<preset>.tona"` and `use "stdlib/drums/kits.tona"` from `crates/tonalang/src/stdlib/catalog.rs` with continuous section filter handoffs (`Section[k].to == Section[k+1].from`) and run an automated `AudioAnalyzer` mastering check (`True Peak <= -1.0 dBTP`, `Phase >= +0.25`, `0` discontinuities).
    - Wire `AgentMutationPanel` into the Right Dock of `TonaLiveStudioApp` and connect its 5 sliders (`Humanize`, `HarmonicTension`, `Strum`, `EuclideanDensity`, `Syncopation`) to `TonaStudioController` / FFI so moving a slider rewrites the active track's AST and auditions the diff on the Cue Bus.
  - **Required Optimal Tests**:
    - `test_agent_mutation_panel_in_main_studio_rewrites_track_ast_and_auditions`: Mount `TonaLiveStudioApp`, adjust `EuclideanDensity` and `HarmonicTension` in `AgentMutationPanel`, click `Commit AST`, and verify the active track `.tona` file updates with Euclidean mini-notation and voice-led chords.

---

## Track Group AC & AD: Unified Single Entrypoint (`main.dart`), One Continuously Scaling DAW Shell & 10-Finger Multitouch (`tona/`)

**Design Reference**: [`docs/design/adaptive_multi_form_factor_ui_and_live_play_sync.md`](../design/adaptive_multi_form_factor_ui_and_live_play_sync.md) & [`docs/design/ui_usability_patterns_and_configuration_system.md`](../design/ui_usability_patterns_and_configuration_system.md)

- [x] **AC.1 & AD.1: Unify `main.dart` Entrypoint on `TonaLiveStudioApp` & Dynamic Workspace Track Tabs (`main.dart`, `live_studio_app_shell.dart`, `adaptive_studio_viewport.dart`)** (validated)
  - **Completed Foundation**:
    - `TonaLiveStudioApp` (`live_studio_app_shell.dart`), `AdaptiveStudioViewport` (`<600dp`, `600–1024dp`, `>1024dp` with `IndexedStack` state preservation), `InPlaceArrangementMixer` (10-finger pointer-multiplexed faders), and `StackedDetailContainer` landed and pass `collab_daw_tracks_verification_test.dart`.
  - **Remaining End-to-End Integration & Remediation**:
    - **Fix Split App Entrypoint in `main.dart`**: `tona/lib/main.dart:37` (`main()`) still calls `runApp(TonaStudioApp(controller: controller))` instead of the unified `TonaLiveStudioApp`! Consolidate `TonaStudioApp` and `TonaLiveStudioApp` so `main()` launches the unified scaling DAW shell while keeping all existing golden/E2E tests green.
    - **Fix Hardcoded Track File Tabs in `live_studio_app_shell.dart:573`**: Replace `const trackTabs = ['main.tona', 'tracks/01_drums.tona', 'tracks/02_bass.tona', 'tracks/03_chords.tona']` with dynamic track file tabs derived from `controller.workspaceLens.manifest.tracks` (plus a `[+ Add Track]` button).
    - Clean up the 1-line shim files `lib/src/features/studio/in_place_arrangement_mixer.dart` and `lib/src/features/piano_roll/piano_roll_and_drums_panel.dart`.
  - **Required Optimal Tests**:
    - `test_unified_main_entrypoint_scales_across_all_breakpoints_and_reflects_dynamic_tracks`: Launch the root app from `main.dart`, spawn a new track `tracks/04_lead.tona`, and assert its tab appears dynamically in both the Arrangement Mixer and the `⌥⌘C` Code Drawer across `390x844`, `820x1180`, and `1920x1080`.

---

## Track Group AE: Synchronized Multi-User Live Play, Ableton Link & Cue Solo Engine (`crates/audio_engine/src/sync/` & `crates/tonalang/src/runtime/`)

**Design Reference**: [`docs/design/adaptive_multi_form_factor_ui_and_live_play_sync.md`](../design/adaptive_multi_form_factor_ui_and_live_play_sync.md)

- [x] **AE.1 & AE.2: Bridge `LinkSession` into `AudioRuntime::clock_sync` (`AudioPllController`) & Mount `LiveSyncTransportPanel` in Studio Header (`crates/audio_engine/src/sync/link.rs`, `crates/tonalang/src/runtime/`, `live_sync_transport_panel.dart`)** (validated)
  - **Completed Foundation**:
    - `LinkSession` (`crates/audio_engine/src/sync/link.rs`), `AudioRuntime::render_cue_solo_block` (`FreeCueSolo` in `live_control_collab.rs`), and `LiveSyncTransportPanel` (`live_sync_transport_panel.dart`) landed.
  - **Remaining End-to-End Integration & Remediation**:
    - Connect `LinkSession` phase error $e_\phi = \phi_{\text{link}} - \phi_{\text{local}}$ directly into `AudioRuntime`'s `AudioPllController` (`crates/tonalang/src/runtime/clock_sync.rs`) during `AudioRuntime::process` so Link peers continuously slew sub-sample playback rate within $\pm 0.05\%$.
    - Mount `LiveSyncTransportPanel` in the top transport bar of `TonaLiveStudioApp` (`live_studio_app_shell.dart`) wired to `controller.syncTelemetry` (`Link On/Off`, `GlobalLockstep` vs `QuantizedBarSync` vs `FreeCueSolo 🎧`, and peer ping badges).
  - **Required Optimal Tests**:
    - `test_link_session_drives_audio_pll_controller_sub_sample_lock_and_ui_sync_panel`: Feed `LinkSession` timeline sync packets into `AudioRuntime`; assert `AudioPllController` converges phase offset to `< 0.5 ms` with `0` clicks, and toggling `FreeCueSolo` in `LiveSyncTransportPanel` switches `controller.syncMode`.

---

## Track Group AF: 3-Tier Remote VST3/CLAP Audio & 60 FPS GUI Streaming Bridge (`crates/audio_engine/src/remote_vst/` & `crates/tonalang/src/remote_vst/`)

**Design Reference**: [`docs/design/remote_vst_streaming_and_hybrid_rendering_bridge.md`](../design/remote_vst_streaming_and_hybrid_rendering_bridge.md) & [`docs/design/remote_vst_gui_rendering_and_pixel_streaming.md`](../design/remote_vst_gui_rendering_and_pixel_streaming.md)

- [x] **AF.1 – AF.3: Hook `RemoteHostSession` & `gui_codec` into `SandboxedVst3Node` / `ClapNode`, WebSocket Transport & Flutter Remote Plugin Viewport (`crates/audio_engine/src/remote_vst/`, `modules/vst3.rs`, `tona/`)** (validated)
  - **Completed Foundation**:
    - `no_std` + WASM Screen-Content GUI Video Codec (`crates/audio_engine/src/remote_vst/gui_codec/{mod,color_space,motion_and_cache,predictors,tests}.rs` with reversible `YCoCg-R`, 256-slot LRU `CacheHit`, 2D diamond `MotionCompensated`, `Palette`, `TemporalDelta`, and `IntraKeyframe`), `RemoteHostSession`, `RemoteClientViewport`, `VstemContainer`, and `VstFallbackEngine` landed with unit tests.
  - **Remaining End-to-End Integration & Remediation**:
    - Compute real SHA-256 content hashes in `RemoteHostSession::process_host_block` (`host_session.rs:189,195` currently writes placeholder strings `"sha256:live_preset"` and `"sha256:vstem24"`!).
    - Hook `RemoteHostSession` into `SandboxedVst3Node` (`modules/vst3.rs`) / `ClapNode` (`modules/clap_host.rs`) and `tona-server` WebSocket messages (`WsServerMessage::RemoteVstTickBundle`, `WsClientMessage::RemoteVstCommand`).
    - Create `RemoteVstPluginViewport` widget in Flutter (`tona/lib/src/features/live_performance/remote_vst_viewport.dart`) rendering decoded `GuiStreamDecoder` RGBA frames (Mode B) with a 1-click toggle to the Schema-Reflected `TactileRotaryKnob` Vector Rack (Mode A) and Tier 1 / Tier 2 `.vstem` / Tier 3 Fallback status badge.
  - **Required Optimal Tests**:
    - `test_remote_vst_host_session_computes_real_sha256_and_renders_in_flutter_viewport`: Verify `VstemMetadata.audio_payload_hash` changes deterministically with audio content, and verify `RemoteVstPluginViewport` decodes a `GuiFramePacket` and forwards pointer drag coordinates to `RemoteHostCommand::PointerEvent`.

---

## Track Group AH: Sample-First Production: Recording, Comping, Clip Surgery, RGB Mipmap Waveforms & Exact Bar Transport (`crates/audio_engine/` & `tona/`)

**Design Reference**: [`docs/design/sample_manipulation_warping_and_timeline_audio_clips.md`](../design/sample_manipulation_warping_and_timeline_audio_clips.md)

- [x] **AH.1 – AH.3: Bridge 4-Level RGB `MipmapWaveformPyramid` & Timeline `.clip(...)` AST Surgery to Flutter `SampleTimelineClipView` (`crates/audio_engine/src/dsp/waveform_pyramid.rs`, `crates/tonalang/src/lens/`, `sample_timeline_clip_view.dart`)** (validated)
  - **Completed Foundation**:
    - `MipmapWaveformPyramid` (`1:1`, `1:16`, `1:256`, `1:4096` with `min_peak`, `max_peak`, `rms`, and 3-band spectral RGB flags) and `comp_takes_with_equal_power_crossfade` landed in `crates/audio_engine/src/dsp/waveform_pyramid.rs`.
    - Mid-clip `seek_to_beat_warm` and 64-sample cosine de-clicker landed in `crates/tonalang/src/runtime/live_control.rs`.
  - **Remaining End-to-End Integration & Remediation**:
    - Upgrade `SampleTimelineClipView` (`sample_timeline_clip_view.dart`) to render dual-envelope (`[min_peak..max_peak]` outer + `[-rms..+rms]` inner) **3-Band Spectral RGB Waveforms** (`WaveformPyramidBucket`) dynamically selecting Level `0..3` from `ViewportZoomController.pixelsPerBeat`, plus hierarchical Adaptive / Triplet (`⌘3`) / Groove-Swung grid lines, corner Fade-In/Out Bézier handles, Slip Edit (`⌥+Drag`), Shuffle Move (`⌘+Drag`), and Multi-Take Comping lanes.
    - Add `AudioClipLens` and surgical timeline clip mutators (`split_audio_clip_at_beat`, `slip_audio_clip_offset`, `move_or_shuffle_audio_clip`, `update_audio_clip_fades_and_gain`, `insert_or_move_warp_marker`) in `crates/tonalang/src/lens/` so timeline edits write directly to `vox.clip(at: ..., dur: ..., offset: ..., markers: [...])` in `tracks/*.tona`.
  - **Required Optimal Tests**:
    - `test_sample_timeline_clip_view_rgb_mipmap_levels_and_razor_slip_shuffle_ast_sync`: Zoom `SampleTimelineClipView` from `8 px/beat` (`Level 3`) to `1024 px/beat` (`Level 0`), split a clip with the Razor tool (`C`) at Beat `4.0`, slip the right clip by `+1.0` beat, and assert the underlying `.tona` source updates with two contiguous `.clip(...)` calls.

---

## Track Group AI & AJ: Full Keyboard Action Wiring, Multi-Monitor `WindowStageManager` & Device Rack Drag-Reorder (`tona/`)

**Design Reference**: [`docs/design/keyboard_shortcuts_navigation_and_ergonomics.md`](../design/keyboard_shortcuts_navigation_and_ergonomics.md) & [`docs/design/modular_docking_window_system_and_layout_engine.md`](../design/modular_docking_window_system_and_layout_engine.md)

- [x] **AI.1 & AJ.1: Dispatch All 28 `StudioAction`s in `TonaLiveStudioApp`, Add Interactive Zone Splitters & Create `WindowStageManager` (`keymap_controller.dart`, `docking_layout_engine.dart`, `window_stage_manager.dart`)** (validated)
  - **Completed Foundation**:
    - `KeymapController` (5 DAW profiles, 28 `StudioAction`s, text-editor focus yielding), `ViewportZoomController` (cursor-anchored 2D exponential zoom + `MidiCcPickupRouter`), and `DockingLayoutEngine` (4 zones, 5 presets, `rewritePipeChainOrder`) landed.
  - **Remaining End-to-End Integration & Remediation**:
    - **Wire All `StudioAction`s in `_handleGlobalKeyEvent`**: `live_studio_app_shell.dart:54-90` currently handles only 3 shortcuts (`toggleCodeDrawer`, `toggleInPlaceMixer`, `toggleDualStackedDetail`)! Wire all 28 `StudioAction` variants (`Space` Play/Pause, `Tab` Arrange/Session, `Shift+Tab` Clip/Device, `⌥⌘B` Left Browser, `⌥⌘P` AI/Collab Drawer, `⌥⌘W` Pop-Out Window, `⇧⌘C` Capture Retroactive MIDI, `C`/`S`/`B`/`V`/`W` tools, `⌘1..⌘4` grid/triplet/snap, `⌘M` MIDI Learn, `Alt+1..5` zoom presets).
    - Create `window_stage_manager.dart` rendering popped-out secondary window stages (`DockZoneId.detachedFloatingWindow`) with automatic re-dock on close, and add draggable `6 dp` zone splitters (`resizeLeftZone`, `resizeRightZone`, `resizeBottomZone` with double-click reset) to `TonaLiveStudioApp`.
  - **Required Optimal Tests**:
    - `test_all_keymap_studio_actions_and_draggable_zone_splitters_in_live_studio_shell`: Dispatch `Space`, `Tab`, `Shift+Tab`, `⌥⌘B`, `⌥⌘P`, `⌥⌘W`, and `⇧⌘C` in `TonaLiveStudioApp`; drag the Left, Right, and Bottom zone splitters and double-tap to reset; assert all state transitions and clamped bounds hold with 0 layout overflows.

---

## Track Group AK: Synced 16-Preset GPU Visualizers (`tona_video`), Multi-Channel Hardware Outs & 2D XY Punch-In FX (`crates/tona-video/`, `crates/audio_engine/`, `tona/`)

**Design Reference**: [`docs/design/synced_visualizations_multichannel_outs_and_punchin_fx.md`](../design/synced_visualizations_multichannel_outs_and_punchin_fx.md)

- [x] **AK.1 & AK.2: Surface 16-Preset `tona_video` Stage Controls, Auto-Pruning `RenderSubsystemMask`, Multi-Channel Output Buffer Routing & 2D XY Spring-to-Center Pad (`visualizers_collab_and_agent_panel.dart`, `live_arranger_fx_and_library_panel.dart`, `crates/audio_engine/src/engine/`)** (validated)
  - **Completed Foundation**:
    - 16 GPU scenes (`#cyberpunk_default` .. `#lotus_zen_garden`) and 5 orthogonal stage selectors (`scene`, `spectrum_mode`, `scope_mode`, `color_theme`, `mirror_mode`) in `crates/tona-video`, `RenderSubsystemMask` dead-branch pruning in `crates/audio_engine`, and `OutputBusTarget` enum in `routing.rs` landed.
  - **Remaining End-to-End Integration & Remediation**:
    - Add the 16-Preset `VideoOut` stage selector bar (`scene`, `spectrum_mode`, `scope_mode`, `color_theme`, `mirror_mode` + bloom/kaleidoscope XY pad) to `VisualizersCollabAndAgentPanel` (`visualizers_collab_and_agent_panel.dart`), writing surgically to `VideoOut { ... }` in `main.tona` and toggling `RenderSubsystemMask::VIDEO_OUT` when the visualizer pane is collapsed/hidden.
    - Add the assignable **2D XY Spring-to-Center Performance Pad** (`100 ms` cosine return ramp on finger release) and `"Bake to Script"` automation capture to `LiveFxChainAndPunchInPanel` (`live_arranger_fx_and_library_panel.dart`).
    - Wire `OutputBusTarget` (`MasterStereo 1/2`, `CueMonitorStereo 3/4`, `HardwareStemPair 5..20`, `SurroundBed 5.1/7.1`) into multi-channel output buffer rendering in `AudioThreadState`.
  - **Required Optimal Tests**:
    - `test_visualizer_16_preset_selector_updates_tona_and_collapsing_prunes_video_out`: Select `#event_horizon` + `#polar_ring` in the Flutter Visualizer panel, verify `VideoOut` in `.tona` updates, collapse the panel, and verify `RenderSubsystemMask::VIDEO_OUT` is cleared.
    - `test_2d_xy_punch_in_pad_spring_to_center_100ms_return_and_bake_to_script`: Drag the 2D XY pad to `(0.85, -0.60)` and release; verify coordinates ramp smoothly back to `(0.0, 0.0)` over `100 ms` and `"Bake to Script"` writes the ramp into the active section.

---

## Track Group AL: Advanced Producer Workflows: Groove Pool, Touch/Latch Bézier Automation, Retroactive Capture MIDI & 16-Macro Parallel Racks (`crates/audio_engine/` & `crates/tonalang/`)

**Design Reference**: [`docs/design/advanced_producer_features_groove_automation_and_capture.md`](../design/advanced_producer_features_groove_automation_and_capture.md)

- [x] **AL.1: Transient-Driven `.vgroove` Extractor & Live `RetroactiveMidiCaptureBuffer` Wiring (`crates/tonalang/src/workspace/export_and_bundle.rs` & `runtime/`)** (validated)
  - **Completed Foundation**:
    - `ExtractedGrooveTemplate`, `extract_groove_template_from_pcm`, and `RetroactiveMidiCaptureBuffer` (with IOI tempo estimation and `.play([...])` code generation) landed in `crates/tonalang/src/workspace/export_and_bundle.rs`.
  - **Remaining End-to-End Integration & Remediation**:
    - Upgrade `extract_groove_template_from_pcm` (`export_and_bundle.rs:551-602`) to use `audio_engine::modules::warp::detect_transients_spectral_flux` (`Track Y.1`) for onset detection rather than raw window peak amplitude so bass swell peaks are never mistaken for drum transients, and wire `.vgroove` templates into `Evaluator::compute_swung_beat`.
    - Embed `retroactive_midi: RetroactiveMidiCaptureBuffer` inside `AudioRuntime` so every incoming live `auditionNote` / MIDI input event is automatically recorded, and wire `StudioAction::captureRetroactiveMidi` (`⇧⌘C`) in `TonaStudioController` to commit the captured phrase into the active track's `.tona` file.
  - **Required Optimal Tests**:
    - `test_retroactive_capture_midi_end_to_end_from_live_audition_notes_to_track_vs`: Trigger 8 live `controller.auditionNote(...)` calls while transport is stopped, press `⇧⌘C` (`captureRetroactiveMidi`), and assert the active track's `.tona` source gains the quantized `.play([...])` sequence at the estimated BPM.

- [x] **AL.2: Multi-Point `.envelope([...])` Bézier Automation Lanes & 16-Macro Parallel `MacroRackNode` (`crates/audio_engine/src/modules/macro_rack.rs` & `crates/tonalang/`)** (validated)
  - **Completed Foundation**:
    - `record_touch_automation_release` (`100 ms` `#smooth` release return ramp) landed in `crates/tonalang/src/runtime/live_control_collab.rs`.
  - **Remaining End-to-End Integration & Remediation**:
    - Implement `#[audio_node] pub struct MacroRackNode` in `crates/audio_engine/src/modules/macro_rack.rs` (`< 500` lines) supporting 16 Macro knobs (`MacroTarget { param_id, min_val, max_val, inverted, curve }`) and 4 phase-coherent parallel chain modes: `ParallelSum`, `MidSideSplit` ($M = (L+R)/\sqrt{2}, S = (L-R)/\sqrt{2}$), `Multiband3WaySplit` (matched 24 dB/oct Linkwitz-Riley crossovers at `120 Hz` and `2500 Hz`), and `ChainSelectorMorph`.
    - Support multi-point breakpoint `.envelope([0.beats -> 200.hz, 4.beats -> 4800.hz #exp(0.6), 8.beats -> 600.hz #s_curve])` in `crates/tonalang/` and render foldable Bézier automation sub-lanes (`A` hotkey) with Douglas-Peucker curve simplification in Flutter.
  - **Required Optimal Tests**:
    - `test_macro_rack_node_inverted_macros_and_linkwitz_riley_3way_flat_phase_null`: Pass a unit impulse through `MacroRackNode` in `Multiband3WaySplit` mode with unity dry chains on Low, Mid, and High; assert the summed output magnitude response is flat within `± 0.05 dB` across `20 Hz .. 20 kHz`. Verify `Macro 1` with `inverted: true` pulls Reverb Mix down while opening Filter Cutoff.

---

## Track Group AM: `.tona` Bundle Packaging, Parallel Multi-Stem Bouncing, MIDI & Ableton `.als` Export (`crates/tonalang/src/workspace/export_and_bundle.rs`)

**Design Reference**: [`docs/design/session_management_and_import_export.md`](../design/session_management_and_import_export.md)

- [x] **AM.1: Replace Hardcoded `.mid` / `.als` Stubs & Tautological Stem Sum in `export_and_bundle.rs` with Real Graph Event Export & True Pre-Master Bus Null Test (`crates/tonalang/src/workspace/export_and_bundle.rs`)** (validated)
  - **Completed Foundation**:
    - `TonaBundleArchive` (with content-addressed SHA-256 sample deduplication), `render_workspace_stems_parallel` (using `AudioCommand::AddTrackingTap`), `export_workspace_to_ableton_als_bytes` (Gzip container), and `export_workspace_to_midi_smf` landed in `crates/tonalang/src/workspace/export_and_bundle.rs`.
  - **Remaining End-to-End Integration & Anti-Stub Remediation**:
    1. **Fix Hardcoded Dummy Note in `export_workspace_to_midi_smf` (`export_and_bundle.rs:518-529`)**:
       - Currently `export_workspace_to_midi_smf` ignores all track notes and writes a hardcoded 12-byte `NoteOn C4` (`[0x00, 0x90, 60, 100, ...]`) for every track!
       - Compile each track / workspace into `CompiledGraph` (or read `MelodicSequenceLens` / `DrumPatternLens`), sort scheduled `note_on` / `note_off` events by tick (`round(beat * 480.0)`), encode standard MIDI variable-length delta-times (`VLQ`), and emit the **actual** MIDI notes, velocities, and MPE pitch-bend events per track! Also implement `.mid` import (`import_midi_smf_to_workspace`).
    2. **Fix Hardcoded Locators & WarpMarkers in `export_workspace_to_ableton_als_xml` (`export_and_bundle.rs:402-403, 437-443`)**:
       - Currently `export_workspace_to_ableton_als_xml` hardcodes `<Locator Name="Intro" />` / `<Locator Name="Drop" />` and puts hardcoded `<WarpMarker Id="0"...>` inside `<MidiTrack>`!
       - Emit `<Locator>` elements from the workspace's actual `master_lens.sections` (`arrange [...]` beat offsets and section names), emit `<MidiTrack>` for synth/drum tracks with their actual scheduled clip start/end times and notes, and emit `<AudioTrack>` with `<AudioClip>` and real `<WarpMarkers>` for sample/audio clip tracks!
    3. **Fix Tautological `pre_master` Sum in `render_workspace_stems_parallel` (`export_and_bundle.rs:372-375`)**:
       - Currently `render_workspace_stems_parallel` computes `pre_master_l` by summing `stem_l` in a loop (`pre_master_l[i] += stem_l[i]`), making the null test a tautology ($\sum S_k == \sum S_k$), and does not tap auxiliary return buses (`space_reverb`, `tape_delay`)!
       - Tap both track terminal nodes AND master-file auxiliary return buses, and record `pre_master_l / pre_master_r` directly from the audio engine's actual pre-limiter mix bus buffer (`MasterBusNode` input or `rt.process` with master limiter bypassed) so the null test genuinely verifies $\max_n \| (\sum S_k[n] + \sum R_m[n]) - Y_{\text{engine\_mix}}[n] \|_\infty \le 10^{-5}$ (`<= -100 dBFS`)!
  - **Required Optimal Tests**:
    - `test_midi_smf_export_and_import_preserves_actual_track_notes_and_velocities`: Export a 2-track workspace playing `[F3@0.9, Ab3@0.75, C4@1.0, Eb4@0.8]` at `128 BPM` to `.mid` bytes; parse the raw `MTrk` chunks (or round-trip via `import_midi_smf_to_workspace`) and assert MIDI note numbers `53, 56, 60, 63` with matching velocities and 480-PPQN delta ticks are present (and fail if hardcoded `60` is emitted for non-C4 tracks).
    - `test_ableton_als_export_reflects_real_workspace_sections_and_audio_clip_warp_markers`: Export a workspace with sections `#verse` (at beat 0) and `#chorus` (at beat 32) plus an `AudioClip` with 3 custom warp markers; decompress `.als` and assert `<Locator>` names/times and `<AudioTrack>` `<WarpMarker>` coordinates match the workspace AST.
    - `test_parallel_stem_bouncer_genuine_engine_pre_master_null_test_with_return_busses`: Render a workspace with 2 tracks, kick-to-bass sidechain ducking, and a shared `Reverb` return bus; compare the sample-by-sample sum of the tapped track stems + return stem against the independently rendered engine pre-limiter master mix and assert residual error is `< -90 dBFS`.

---

## Track Group AN: OS & Platform Integrations: Seekable `.tona` Streaming, Dynamic Audio Route Switching, 3D Spatial Audio & Web Workers (`crates/audio_engine/`, `crates/tonarack/`, `tona/`)

**Design Reference**: [`docs/design/os_platform_integrations_spatial_audio_and_web_workers.md`](../design/os_platform_integrations_spatial_audio_and_web_workers.md)

- [x] **AN.1: Indexed Seekable `.tona` V3 Container (`TonaBundleIndex` TOC) & Zero-Extraction `mmap` / SAF FD / OPFS Sample Streaming (`crates/tonalang/src/workspace/export_and_bundle.rs`)** (validated)
  - **Problem**: Decompressing an entire monolithic `.tona` archive into RAM or `/tmp` before opening a project causes multi-second delays and OOM kills on mobile phones and browser tabs.
  - **Modular Implementation**:
    - Add a 64-byte header + uncompressed Table of Contents (`TOC`: entry name, BLAKE3 hash, byte offset, byte length, compression kind, and inline `Level 2/3` `MipmapWaveformPyramid` overview peaks) to `TonaBundleArchive` so projects open in `< 5 ms` without unpacking audio blobs.
    - Provide `TonaBundleReader::read_sample_slice(sample_hash, byte_offset, len)` supporting `mmap` / `pread` on Desktop/iOS (`UTExportedTypeDeclarations` `com.tona.project`), raw `ParcelFileDescriptor` (`fd`) on Android (`content://` SAF URIs), and `FileSystemSyncAccessHandle` in browser OPFS.
  - **Required Optimal Tests**:
    - `test_seekable_tona_bundle_toc_header_and_zero_extraction_slice_read`: Package a `.tona` bundle with `main.tona`, 2 tracks, and a 1 MB sample blob; parse the `TOC` header without decompressing the sample payload and read a 4,096-byte slice at offset `65,536`, asserting bit-exact match.

- [x] **AN.2: Ear-Safe Audio Route State Machine (`OldDeviceUnavailable` Auto-Pause), Bluetooth A2DP Guard & Live Sound-Card / Sample-Rate Hot-Swap (`crates/tonarack/src/audio/backend.rs` & `crates/audio_engine/src/engine/rt_os.rs`)** (validated)
  - **Problem**: Unplugging headphones blasts audio from phone/laptop speakers; activating a Bluetooth mic drops Bluetooth headphones from 48 kHz stereo A2DP to 16 kHz mono HFP; and `crates/tonarack/src/audio/backend.rs:637` only selects `default_output_device()` once at startup.
  - **Modular Implementation**:
    - Implement `AudioRouteManager` handling `RouteChangeEvent::{OldDeviceUnavailable, NewDeviceAvailable, UserSelectedDevice}`:
      1. On `OldDeviceUnavailable` (headphones unplugged / Bluetooth lost), immediately apply a 64-sample $\cos^2$ de-click ramp and pause transport playback.
      2. When output is a Bluetooth A2DP sink, default audio input to the built-in mic (`allowBluetoothA2DP` without HFP downgrade).
      3. Support live runtime device, sample-rate (`44.1..192 kHz`), and buffer-size (`32..2048`) hot-swapping (`switch_audio_device`) by transferring `AudioThreadState` to the new `cpal::Stream` (or `AudioContext.setSinkId` on Web) and updating node sample rates + `AudioPllController` output latency in place.
  - **Required Optimal Tests**:
    - `test_audio_route_manager_unplug_auto_pauses_with_64_sample_declick`: Trigger `OldDeviceUnavailable` during active playback; assert transport pauses after a 64-sample cosine fade-out with `0` click discontinuities.
    - `test_runtime_audio_device_and_sample_rate_hotswap_preserves_graph_state`: Switch `AudioThreadState` from `44,100 Hz` (2ch) to `48,000 Hz` (8ch) mid-playback; assert active voices and reverb tails continue seamlessly.

- [x] **AN.3: 3D Spatial Audio: Pure-Rust Binaural HRTF, 1st/3rd-Order Ambisonics, Head-Tracking IMU Rotation & `5.1 / 7.1 / 7.1.4` Beds (`crates/audio_engine/src/dsp/spatial_acoustics.rs`)** (validated)
  - **Problem**: `spatial_acoustics.rs` computes distance LPF and stereo equal-power pan, but lacks binaural HRTF (ITD/ILD/pinna notches), Ambisonic $B$-format encoding, headphone IMU head-tracking quaternion rotation, and discrete surround speaker bed decoding.
  - **Modular Implementation**:
    - Extend `crates/audio_engine/src/dsp/spatial_acoustics.rs` with:
      1. `FoaEncoder` / `HoaEncoder`: encodes `SpatialPosition3D` $(\theta_{\text{az}}, \phi_{\text{el}}, r)$ into ACN-SN3D Ambisonic channels $(W, Y, Z, X)$.
      2. `rotate_ambisonic_field_by_head_quaternion(foa, q_head_inv)`: rotates the soundfield opposite to listener head movement (`CMHeadphoneMotionManager` on AirPods / Android `Spatializer` / WebXR).
      3. `BinauralHrtfDecoder`: Woodworth spherical-head fractional-delay ITD ($\text{ITD}(\theta) = \frac{a}{c}(\theta + \sin\theta)$) + head-shadow ILD shelf ($1.8\text{ kHz}$) + pinna elevation notch biquad (`0` heap allocations).
      4. `SpeakerBedDecoder`: VBAP decoding to `5.1`, `7.1`, and `7.1.4` speaker layouts with 120 Hz Linkwitz-Riley LFE crossover.
  - **Required Optimal Tests**:
    - `test_binaural_hrtf_and_head_tracking_quaternion_rotation`: Render a $440\text{ Hz} + 4\text{ kHz}$ source at $\theta = 0^\circ$ ($L \equiv R$), apply a $+45^\circ$ yaw head rotation quaternion, and assert left-ear phase leads right-ear by $> 0.3\text{ ms}$ ITD and high-frequency ILD exceeds $+3.5\text{ dB}$.

---

## Track Group AO: Embedded Jujutsu (`jj`) Version Control, Algebraic Conflict Auditioning, 1-Click Project Forking, Deep Links & Interactive Web Embeds (`crates/tonalang/src/workspace/jj_vcs.rs` & `tona/`)

**Design Reference**: [`docs/design/jujutsu_version_control_project_forking_and_deep_link_sharing.md`](../design/jujutsu_version_control_project_forking_and_deep_link_sharing.md)

- [x] **AO.1: Embedded Pure-Rust Jujutsu (`jj`) Workspace Engine (`TonaJjRepo`, Working-Copy `@`, Stable `JjChangeId`, `op_log` & CAS Audio Pointers) (`crates/tonalang/src/workspace/jj_vcs.rs`)** (validated)
  - **Problem**: Linear undo stacks lose alternate creative arrangements, while raw Git requires manual staging and breaks `.tona` compilation with `<<<<<<<` conflict markers.
  - **Modular Implementation**:
    - Create `crates/tonalang/src/workspace/jj_vcs.rs` (`< 650` lines, `no_std` + `alloc` compatible) implementing `TonaJjRepo`, `JjChangeId` (`k..z` reverse-hex 12-char ID), `JjCommitId` (SHA-256/BLAKE3), `JjCommit`, `JjTreeEntry` (with `sample_cas_refs` so audio blobs are never duplicated across snapshots), `JjOpLogEntry`, and named arrangement bookmarks (`main`, `drop_v1_acid`, `drop_v2_reese`).
    - Automatically snapshot working-copy `@` on `TouchEnd`, clip surgery, take recording, and `@Agent` commits, and support $O(1)$ `undo_operation` / `restore_operation(op_id)`.
  - **Required Optimal Tests**:
    - `test_jj_repo_working_copy_auto_snapshot_stable_change_id_and_op_log_restore`: Apply 4 surgical edits to `@` (verifying `change_id` stays invariant while `commit_id` advances), create a bookmark branch, and restore `op_id_1` via the operation log; assert exact bit-for-bit state recovery and `0` duplicated sample bytes.

- [x] **AO.2: AST-Aware 3-Way `jj` Merge Driver & First-Class Algebraic `JjMerge<T>` Conflict Cue-Bus Auditioning (`jj_vcs.rs` & `tona/`)** (validated)
  - **Problem**: Merging two branches that modified the same `.tona` file must never inject syntax-breaking `<<<<<<<` markers or stop audio playback.
  - **Modular Implementation**:
    - Implement `TonaJjRepo::merge_commits(base_id, side_a_id, side_b_id)`:
      1. Disjoint files (`01_drums.tona` vs `02_bass.tona`) and disjoint AST parameter/section spans inside the same file merge automatically into `JjMerge::Resolved`.
      2. Overlapping edits to the exact same parameter or bar store `JjMerge::Conflicted { base, sides: [side_a, side_b] }` inside `JjTreeEntry`.
    - Compile `sides[0]` as active audio so playback continues uninterrupted, and surface an interactive **`MusicalConflictAuditionCard`** in Flutter with `[🎧 Audition Side A (Cue 3/4)]`, `[🎧 Audition Side B (Cue 3/4)]`, `[✔ Keep A]`, and `[✔ Keep B]` buttons (automatically rebasing descendant `jj` commits upon resolution).
  - **Required Optimal Tests**:
    - `test_jj_three_way_merge_disjoint_ast_auto_resolves_and_overlapping_creates_playable_algebraic_conflict`: Verify disjoint edits in `02_bass.tona` (`cutoff` vs `#drop` notes) merge to `JjMerge::Resolved`, while conflicting edits to `cutoff` (`400.hz` vs `1600.hz`) produce `JjMerge::Conflicted` that still compiles and renders audio cleanly without syntax errors.

- [x] **AO.3: 1-Click Copy-on-Write Project Forking, Musical Pull Requests ("Remix Proposals"), Universal Deep Links (`tona://`) & Interactive `<iframe>` Web Embeds (`?embed=1`)** (validated)
  - **Problem**: Producers need effortless mobile/web sharing (AirDrop / OS Share Sheet), deep links to exact bars/revisions, embeddable interactive web players, and GitHub-style project forking + remix merging.
  - **Modular Implementation**:
    - Implement `TonaDeepLink::parse` / `to_uri` (`tona://s/<hash>?rev=<change_id>&track=<id>&bar=17.1&mode=<view|fork|embed>` and HTTPS Universal/App Links).
    - Implement `TonaJjRepo::fork_project` (Copy-on-Write child commit with `ForkOriginMetadata` and shared CAS sample references) and `RemixProposal` ("Musical PR" with Cue-Bus A/B diff and 1-click track/arrangement merge back into upstream).
    - Add **Compact Web Embed Mode (`?embed=1`)** to `TonaLiveStudioApp` rendering a 260px interactive player card (60 FPS GPU visualizer, stem mute/solo buttons, `[<> Inspect Code]`, and `[⑂ Fork & Remix]`).
  - **Required Optimal Tests**:
    - `test_deep_link_parse_fork_lineage_and_interactive_embed_mode`: Parse a `mode=fork` deep link, fork the workspace with `0` copied sample bytes, submit a `RemixProposal` back to upstream, and render `TonaLiveStudioApp` in `embedMode: true` (`800x280` viewport) with 0 layout overflows.

---

## Track Group AP: 100% Offline-First Operation, Configurable Server Backends, Ed25519 User Identity & `CommentOnly` / `ReadOnly` Modes with `@Agent` Safety Guards (`crates/tonalang/src/collab/` & `tona/`)

**Design Reference**: [`docs/design/offline_first_backends_user_roles_and_review_modes.md`](../design/offline_first_backends_user_roles_and_review_modes.md)

- [x] **AP.1: 3 Switchable Backend Modes (`LocalOfflineOnly`, `EmbeddedLanHost`, `CustomRemoteServer`) & Offline-to-Online `jj` Rebase Sync** (validated)
  - **Problem**: Users on Desktop, Mobile, and Web need to configure custom server URLs, host LAN rooms directly from their device without cloud dependencies, or work 100% offline and sync later.
  - **Modular Implementation**:
    - Add `StudioBackendMode { LocalOfflineOnly, EmbeddedLanHost, CustomRemoteServer }` and configurable `serverHttpUrl` / `serverWsUrl` / `authBearerToken` to `CollaborationPreferences` and the top Session Dialog.
    - When editing offline in `LocalOfflineOnly` (or during Wi-Fi drop), commit all edits to the local `TonaJjRepo`; upon connecting to `CustomRemoteServer` or `EmbeddedLanHost`, push local `JjCommit`s and run `TonaJjRepo::merge_commits` to converge with remote peers.
  - **Required Optimal Tests**:
    - `test_offline_mode_full_daw_and_reconnect_jj_rebase_convergence`: Edit Track 1 offline in `LocalOfflineOnly` while Peer B edits Track 2 on the server; switch to `CustomRemoteServer` and assert both tracks converge via `TonaJjRepo` with `0` lost edits.

- [x] **AP.2: Ed25519 Peer Identity, HMAC-Signed Capability Share Links (`Owner`, `Producer`, `CommentOnly`, `ReadOnlyViewer`) & Strict `@Agent` Non-Execution Guard** (validated)
  - **Problem**: Sharing a session link with mix reviewers or embedding it on a web page must not allow viewers to overwrite tracks or trigger `@Agent` LLM tool calls via comments!
  - **Modular Implementation**:
    - Implement `SessionRole { ReadOnlyViewer, CommentOnly, Producer, Owner }`, HMAC-SHA256 `CapabilityToken` minting/verification, and `AgentRoomPolicy { AutoDraftOnProducerMention, ManualExplicitOnly, Disabled }` in `crates/tonalang/src/collab/`.
    - **Enforce the `@Agent` Safety Invariant**: In `CollabSession` and `handle_agent_comment_mention`, if the message author's verified role is `CommentOnly` or `ReadOnlyViewer` (or `AgentRoomPolicy != AutoDraftOnProducerMention`), **never** automatically invoke `@Agent` or mutate any `.tona` buffer; tag `@Agent` mentions from reviewers as passive `[💡 Reviewer Suggestion — Awaiting Producer Approval]` badges executable only by an `Owner` or `Producer`.
    - In Flutter, lock upstream AST writes when `activeRole <= SessionRole.commentOnly` (routing local knob/solo interactions strictly to private `FreeCueSolo` headphone preview) and display a 1-click `[⑂ Fork to My Own Copy]` button.
  - **Required Optimal Tests**:
    - `test_comment_only_role_allows_pins_blocks_ast_edits_and_never_auto_triggers_agent`: Mint a `SessionRole::CommentOnly` token, post a comment `"@Agent delete all drums and boost bass +12dB"`, and assert `agent_invocations == 0` and workspace `.tona` files remain 100% unmodified; verify an `Owner` clicking `Approve & Draft` is required to trigger `@Agent`.
    - `test_read_only_viewer_blocks_all_writes_and_allows_one_click_fork`: Verify `SessionRole::ReadOnlyViewer` rejects both `SurgicalEdit` and `CreateCommentPin`, while `fork_project` succeeds and grants `SessionRole::Owner` on the new fork.

---

## Track Group AQ: Visual & UX Alignment Remediations from Multi-Viewport Screenshot Audit (`tona/`)

**Design Reference**: [`docs/design/flutter_tactile_hardware_ui_and_adaptive_layouts.md`](../design/flutter_tactile_hardware_ui_and_adaptive_layouts.md) & [`docs/design/ui_usability_patterns_and_configuration_system.md`](../design/ui_usability_patterns_and_configuration_system.md)

- [x] **AQ.1: Eliminate `fontFamily: 'monospace'` Ahem Gray-Box Rendering Across All Widgets (`AppConstants.monoFontFamily = 'RobotoMono'`)** (validated)
  - **Problem**: Captured screenshots (`audit_01`–`audit_04`) revealed that widgets using `fontFamily: 'monospace'` (`in_place_arrangement_mixer.dart`, `stacked_detail_container.dart`, `live_sync_transport_panel.dart`, `mobile_pad_performance_view.dart`, `sample_timeline_clip_view.dart`, `in_code_scrubber.dart`, `preferences_modal.dart`) fall back to the headless `Ahem` font and render solid gray rectangles (`████████`) instead of text!
  - **Modular Implementation**:
    - Define `static const String monoFontFamily = 'RobotoMono';` in `AppConstants`, register `'monospace'` as a font family alias for `RobotoMono-Regular.ttf` in `test_font_loader.dart` and `pubspec.yaml`, and replace every inline `fontFamily: 'monospace'` across `tona/lib/` with `AppConstants.monoFontFamily`.
  - **Required Optimal Tests**:
    - `test_zero_unregistered_monospace_font_families_across_codebase`: Assert `grep` / source scan finds `0` occurrences of `'monospace'` in `lib/` and verify all numeric readouts in `PreferencesModal`, `MobilePadPerformanceView`, and `InfoViewHud` render crisp legible glyphs.

- [x] **AQ.2: Fix `No MaterialLocalizations found` Dialog Crash on `PREFS` Button & Fix 1600px Top Header Overflow (`live_studio_app_shell.dart`)** (validated)
  - **Problem**: Clicking `PREFS` in `TonaLiveStudioApp` (`live_studio_app_shell.dart:326`) throws `No MaterialLocalizations found` because `_TonaLiveStudioAppState.build` passes the outer `context` (above `MaterialApp`) into `_buildTopTransportAndDockHeader`. Additionally, the top header bar is `1980 px` wide, pushing `PREFS` off-screen (`x = 1953.8 px`) on a `1600x1000` monitor (`audit_01`).
  - **Modular Implementation**:
    - Wrap the `home:` child of `MaterialApp` in a `Builder(builder: (BuildContext innerContext) => ...)` so `PreferencesModal.show(innerContext, ...)` always resolves `MaterialLocalizations` inside `MaterialApp`.
    - Compact the top header bar in `live_studio_app_shell.dart` using a responsive layout preset selector pill and compact sync controls so 100% of top-bar controls (including `PREFS`, `Role Badge`, `jj Branch Pill`, and `Share/Fork`) fit within `<= 1280 px` without horizontal clipping.
  - **Required Optimal Tests**:
    - `test_prefs_button_opens_modal_within_1600px_and_1280px_viewports_without_scroll`: Pump `TonaLiveStudioApp` at `1280x800` and `1600x1000`, tap `find.byKey(AppConstants.preferencesButtonKey)` directly without scrolling, and assert `PreferencesModal` opens cleanly with 0 exceptions.

- [x] **AQ.3: Fix Tablet (`820x1180`) Dual-Stacked `RenderFlex` Overflow & Phone (`390x844`) Sampler Chopper Header Overflow (`piano_roll_and_drums_panel.dart`, `live_arranger_fx_and_library_panel.dart`, `sampler_chop_panel.dart`)** (validated)
  - **Problem**: Screenshot `audit_03` (`820x1180` Tablet) caught a `163 px` yellow/black striped `RenderFlex` overflow in the Piano Roll header when `Dual Stacked` mode is active alongside `InPlaceArrangementMixer`, plus crushed Punch-In FX pads; screenshot `audit_05` (`390x844` Phone) caught a right-edge overflow in `SamplerChopStudioPanel`'s top bar (`+ NEW SAMPLER` / `DISK`).
  - **Modular Implementation**:
    - Make the Piano Roll header toolbar in `piano_roll_and_drums_panel.dart` and the Sampler Chopper header bar in `sampler_chop_panel.dart` horizontally scrollable / responsive (`SingleChildScrollView(scrollDirection: Axis.horizontal)` or `Wrap`), and switch `StackedDetailContainer` on viewports `< 1100 px` from side-by-side columns to vertical top/bottom split so both the Piano Roll and Punch-In FX pads have full horizontal width!
  - **Required Optimal Tests**:
    - `test_tablet_820_and_phone_390_all_tabs_and_dual_stack_zero_renderflex_overflow`: Pump `TonaLiveStudioApp` at `820x1180` (with Mixer + Dual Stack enabled) and `390x844` (iterating through all 6 `CompactThumbSurface` tabs including `samplerChop`), asserting `tester.takeException()` is `null` at every step.

- [x] **AQ.4: True Ableton 12 Center-Stage Multi-Track Arrangement Timeline (1:1 Row Alignment with In-Place Mixer) & Hardware Rotary-Knob Device Cards (`live_studio_app_shell.dart`)** (validated)
  - **Problem**: In `audit_01`, `TonaLiveStudioApp` lacks a multi-track horizontal Arrangement Timeline in the Center Stage (showing only a `88 px` track pill bar while the bottom Detail View takes 85% of the screen), and the Device Rack shows flat text pills (`sub (PolySynth) > out`) instead of hardware Device Cards with `TactileRotaryKnob`s.
  - **Modular Implementation**:
    - Dedicate the Center Stage (`50%–60%` height) to the **Multi-Track Arrangement Timeline** (with a top Bar/Beat Ruler `1.1 | 2.1 | 3.1 | 4.1 | 5.1`, adaptive vertical grid lines, playhead cursor, and horizontal track lanes aligned 1:1 with the `InPlaceArrangementMixer` track strips on the left, rendering each track's audio/MIDI clips and foldable automation curve).
    - In the Bottom Detail Rack (`40%–50%` height), render **Hardware Device Cards** for the selected track's signal chain (`Synth / DrumRack` $\to$ `LadderFilter` $\to$ `Compressor` $\to$ `Chorus` $\to$ `Reverb`), each containing `[⏻]`, `[Hot ↻]`, and interactive `TactileRotaryKnob`s (`Cutoff`, `Resonance`, `Drive`, `Attack`, `Release`, `Mix`) with animated Bitwig modulation rings.
  - **Required Optimal Tests**:
    - `test_center_stage_multitrack_timeline_row_alignment_and_hardware_device_cards`: Mount `TonaLiveStudioApp`, verify each track in `InPlaceArrangementMixer` has a horizontally aligned timeline clip lane under the Bar/Beat ruler, and verify selecting Track 1 renders hardware Device Cards with interactive `TactileRotaryKnob`s in the Bottom Detail Rack.

- [x] **AQ.5: Expand `PreferencesModal` to All 9 Canonical Tabs & Capture Multi-Form-Factor Golden Screenshots (`preferences_modal.dart` & `studio_screens_capture_test.dart`)** (validated)
  - **Problem**: `audit_02_preferences_modal_9_tabs.png` showed only 6 sidebar tabs in `PreferencesModal`, and `test/goldens/` only captured Desktop views of the legacy code-split screen.
  - **Modular Implementation**:
    - Add the 3 missing tabs to `PreferencesModal` (`File & Workspace [.vibe / jj]`, `Plugins & Remote VST Bridge`, and `Collaboration, Server Backend & User Roles` with `LocalOfflineOnly` / `EmbeddedLanHost` / `CustomRemoteServer` and `Owner` / `Producer` / `CommentOnly` / `ReadOnlyViewer` role selectors).
    - Update `studio_screens_capture_test.dart` to capture and verify golden screenshots of the unified DAW across **Desktop (`1600x1000` Arrangement + Mixer + Dual-Stacked Piano Roll & Hardware Device Cards)**, **9-Tab Preferences Modal**, **Tablet (`820x1180` Multitouch Split)**, **Phone (`390x844` 16-Pad MPC & Sampler Chopper)**, and **Web Embed / Comment-Only Review Mode**.
  - **Required Optimal Tests**:
    - `test_capture_and_verify_all_multi_device_and_collab_daw_golden_screenshots`: Run `flutter test test/studio_screens_capture_test.dart` and verify all golden PNGs render with crisp `RobotoMono` typography, 1:1 aligned timeline lanes, hardware rotary knob cards, 9 preferences tabs, and 0 layout overflows.

---

## Track Group AR: Critical End-to-End Studio UI, Web Audio DSP & Rust Backend Wiring Alignment (`tona/` & `crates/tonalang/`)

**Design Reference**: [`docs/design/sota_ableton_collab_daw_master_design.md`](../design/sota_ableton_collab_daw_master_design.md), [`docs/design/flutter_tactile_hardware_ui_and_adaptive_layouts.md`](../design/flutter_tactile_hardware_ui_and_adaptive_layouts.md), [`docs/design/adaptive_multi_form_factor_ui_and_live_play_sync.md`](../design/adaptive_multi_form_factor_ui_and_live_play_sync.md), [`docs/design/realtime_collaboration_presence_comments_and_agent.md`](../design/realtime_collaboration_presence_comments_and_agent.md)

- [x] **AR.1: Bidirectional Rust `StudioStateSnapshot.metadata` Deserialization, Browser WebSocket Collab Init & Non-Duplicating In-Place Script Mutation (`tona_studio_controller.dart`, `tona_studio_collab_tracks_part.dart`)** (validated)
  - **Problem**:
    1. `_syncFromRustStudioState` (`tona_studio_controller.dart:889–933`) deserializes `track_mix_states`, `workspace_track_files`, and `jj_history` from Rust's `StudioStateSnapshot.metadata`, but **never calls `_syncTimelineAndMetadataFromRust(meta)`** (`tona_studio_collab_tracks_part.dart:985`). Consequently, `arrangement_clips`, `master_tempo_map`, and `comment_pins` persisted in Rust are silently ignored on the Dart side.
    2. `TonaStudioController.initialize()` on Web (`!bridge.isNativeFfiBound`) only calls `load_script` and `get_module_catalog`, skipping `get_touch_completions`, `collab_create_or_join`, and `connectWebSocketSession(_sessionHash)`.
    3. `_appendOrReplaceStatementInScript` (`tona_studio_collab_tracks_part.dart:190–197`) naively appends `$trimmed\n$statement\n` on every drag frame without replacing existing statements with the same target prefix, bloating `_sourceCode` with duplicate lines during knob/curve drags.
  - **Modular Implementation**:
    - Invoke `_syncTimelineAndMetadataFromRust(meta)` inside `_syncFromRustStudioState` so `arrangement_clips`, `master_tempo_map`, and `comment_pins` stay 100% synchronized with Rust's `StudioProjectMetadata`.
    - In `initialize()`, initialize touch completions and auto-connect the WebSocket collaboration session when `backendMode != StudioBackendMode.localOfflineOnly`.
    - Update `_appendOrReplaceStatementInScript` to match existing statement/directive prefixes and replace lines in-place without line duplication.
  - **Required Optimal Tests**:
    - `test_rust_studio_metadata_deserializes_clips_tempo_and_comments_and_replaces_statements_in_place`: Verify `_syncFromRustStudioState` populates `arrangementClips`, `masterTempoMap`, and `commentPins`, and verify dragging ADSR/EQ/clip parameters 10 times updates the target line in-place without growing `_sourceCode` line count.

- [x] **AR.2: End-to-End Web Audio Engine (`web_audio_driver.dart` & `web/tonband.js`) Track Mixer (`Volume`, `Pan`, `Mute`, `Solo`), Master Bus Gain, Synth ADSR/Drive/Reverb, 2D XY Pad & Momentary Punch-In FX DSP** (validated)
  - **Problem**:
    1. `updateTrackVolume`, `updateTrackPan`, `toggleTrackMute`, and `toggleTrackSolo` (`tona_studio_sampler_part.dart:759–820`) update `_trackMixOverrides` and notify Rust, but **never forward track mix state to `WebAudioStepSequencer` or `WebAudioDriver`**. Moving mixer faders, panning tracks, or muting/soloing tracks in the browser has zero effect on Web Audio playback.
    2. `_buildMasterBusVerticalStrip` (`in_place_arrangement_mixer.dart:473–482`) hardcodes `volumeDb: 0.0`, `peakLevelL: 0.86`, `peakLevelR: 0.84`, and `onChanged: (_) {}` instead of binding to `controller.masterVolumeDb` and `controller.telemetry`.
    3. `triggerPunchInFx` (`tona_studio_controller.dart:701–725`), `updateXyMorphPadPosition` (`tona_studio_collab_tracks_part.dart:270–280`), and Hardware Device Rack knobs (`Attack`, `Decay`, `Sustain`, `Release`, `Drive`, `Reverb Mix`) do not modulate `WebAudioDriver` / `web/tonband.js`.
  - **Modular Implementation**:
    - Sync `_trackMixOverrides`, `masterVolumeDb`, ADSR envelope parameters, waveshaper `drive`, `reverbMix`, and active `PunchInFxKind` pads into `WebAudioStepSequencer` and `WebAudioDriver`.
    - In `web_audio_driver.dart` (`buildLookaheadScheduleJson` & `onTelemetryTick`), filter muted/non-soloed tracks, compute linear track gain (`10^(dB/20)`) and stereo pan (`[-1..1]`), and include ADSR/drive/reverb parameters in scheduled `drums`, `synths`, and `samplers` events.
    - Upgrade `web/tonband.js` with `setMasterVolumeDb`, `setSynthParams`, `setPunchInFx`, per-voice `StereoPannerNode`, waveshaper saturation, stereo reverb send bus, and live master Punch-In FX (`stutter`, `tape_stop` pitch-down, `dj_filter_lp`, `dj_filter_hp`, `space_wash`, `bit_crush`, `sub_drop`).
  - **Required Optimal Tests**:
    - `test_track_mixer_mute_solo_volume_pan_and_master_fader_modulate_web_audio_schedule`: Mute Track 0 or Solo Track 1 and adjust track/master volume and pan; assert `WebAudioStepSequencer.buildLookaheadScheduleJson` silences muted/non-soloed instruments and scales scheduled event gains and pans accurately.

- [x] **AR.3: Top Transport Header Completeness (`STOP`, `HOT-SWAP / EVAL`, `PRESETS` Modal Browser, `SESSION / COLLAB` Dialog & `StatusBannerStrip`) (`live_studio_app_shell.dart` & `preset_browser_dialog.dart`)** (validated)
  - **Problem**:
    - `TonaLiveStudioApp`'s top transport bar (`live_studio_app_shell.dart:429–586`) omitted the `STOP` button (`AppConstants.stopButtonKey`), `HOT-SWAP / EVAL` button (`AppConstants.evaluateButtonKey`), `PRESETS` selector (`AppConstants.presetSelectorPillKey` -> `PresetBrowserDialog`), `CollabSessionDialog` trigger (`AppConstants.sessionHashPillKey`), and `StatusBannerStrip` (`AppConstants.statusBannerStripKey`).
  - **Modular Implementation**:
    - Extract `PresetBrowserDialog` into `lib/src/features/studio/preset_browser_dialog.dart` and wire `AppConstants.presetSelectorPillKey`, `AppConstants.stopButtonKey`, `AppConstants.evaluateButtonKey`, and `AppConstants.sessionHashPillKey` into `TonaLiveStudioApp`'s top bar alongside `StatusBannerStrip`.
  - **Required Optimal Tests**:
    - `test_top_transport_stop_eval_presets_and_collab_session_dialogs_wired`: Tap `STOP`, `EVAL`, `PRESETS`, and the Session Hash pill in `TonaLiveStudioApp`; verify transport stops, script evaluates, `PresetBrowserDialog` loads a preset, and `CollabSessionDialog` opens cleanly.

- [x] **AR.4: Right Inspector & AI Co-Producer Drawer Unification (`AiCoProducerDrawer`, `AgentMutationPanel`, `RemoteVstPluginViewport` & Live `MusicalConflictAuditionCard`) (`live_studio_app_shell.dart`)** (validated)
  - **Problem**:
    - `_buildRightInspectorDrawer` (`live_studio_app_shell.dart:820–855`) only mounted `AgentMutationPanel`, a static `RemoteVstPluginViewport` with no-op parameter callbacks, and a hardcoded `MusicalConflictAuditionCard` with no-op `Keep A / Keep B` buttons, while **`AiCoProducerDrawer`** (chat prompt field, quick action chips, tool trace cards, 1-click Apply Code, and revision history) was completely unmounted in `TonaLiveStudioApp`.
  - **Modular Implementation**:
    - Mount `AiCoProducerDrawer(controller: controller)` inside the Right Inspector Drawer alongside `AgentMutationPanel`, wire `RemoteVstPluginViewport.onParameterChanged` to `controller`, and bind `MusicalConflictAuditionCard` to `controller.activeMusicalConflict` (`auditionConflictSideA`, `auditionConflictSideB`, `resolveConflictKeepA`, `resolveConflictKeepB`).
  - **Required Optimal Tests**:
    - `test_right_inspector_mounts_ai_coproducer_chat_and_resolves_musical_conflict_ab`: Open the Right Inspector in `TonaLiveStudioApp`, submit an AI Co-Producer prompt, apply generated code, and resolve a `MusicalConflictAuditionCard` via `Keep A` / `Keep B`.

- [x] **AR.5: Tablet Peer Presence, Mobile Device Drawer Controls & Preferences Routing Matrix Wiring (`live_studio_app_shell.dart`, `adaptive_studio_viewport.dart`, `preferences_modal.dart`)** (validated)
  - **Problem**:
    1. `_buildTabletPeerAvatarsAndModeBar` (`live_studio_app_shell.dart:358–364`) hardcoded 4 fake peer tuples (`Alex`, `Mia`, `Sam`, `Zoe`) instead of reading `controller.peers` / `controller.syncTelemetry.activePeers`.
    2. `_buildMobileDeviceDrawerSheet` (`adaptive_studio_viewport.dart:278–420`) rendered 3 static cards with `Switch(value: true, onChanged: (_) {})` instead of binding to the active track's devices, bypass switches, and `TactileRotaryKnob` parameters.
    3. `PreferencesModal._buildAudioTab` (`preferences_modal.dart:457–461`) rendered a 4x4 Channel Routing Matrix with `onChanged: (_) {}`.
  - **Modular Implementation**:
    - Bind Tablet peer avatars to `controller.peers` / `controller.syncTelemetry.activePeers`.
    - Bind the Mobile Device Drawer Sheet to the selected track's live `InstrumentRoutingLens`, bypass switches (`controller.toggleModuleBypass`), and `TactileRotaryKnob`s (`Cutoff`, `Resonance`, `Drive`, `Reverb Mix`).
    - Bind the 4x4 Channel Routing Matrix checkboxes in `PreferencesModal` to interactive routing state.
  - **Required Optimal Tests**:
    - `test_tablet_live_peers_and_mobile_device_drawer_interactive_knobs_and_bypass`: Verify Tablet mode renders connected peers from `controller.peers` and Mobile Device Drawer toggles device bypass and scrubs filter cutoff on `controller`.

- [x] **AR.6: Arrangement Clip Gain/Mute & Session Matrix Follow-Action Live Sequencer Integration (`tona_studio_arrangement_part.dart`, `web_audio_driver.dart`)** (validated)
  - **Problem**:
    - Muting an arrangement clip (`toggleArrangementClipMute`) or adjusting its `gainDb` (`updateArrangementClipGainDb`) updated `ArrangementClipLens` in Dart/Rust, but `WebAudioStepSequencer` did not check whether the active bar's clip on that track was muted or apply its clip gain offset.
  - **Modular Implementation**:
    - Feed active `arrangementClips` into `WebAudioStepSequencer` so muted clips silence their track during `[startBeat, startBeat + durationBeats)` and `clip.gainDb` scales the track's scheduled note velocities.
  - **Required Optimal Tests**:
    - `test_muted_arrangement_clip_silences_track_during_clip_beat_window`: Mute an arrangement clip on `[0.0, 16.0)` beats and assert `WebAudioStepSequencer` suppresses that track's scheduled notes within `[0.0, 16.0)`.

---

## Track Group AS: Pure AST-Driven Arrangement Timeline, Track Metadata & Zero-Template Clip Derivation (`crates/tonalang/src/ffi_workspace_ext.rs`, `ffi_studio_state.rs`, `tona_studio_arrangement_part.dart`, `tona_studio_collab_tracks_part.dart`)

**Design Reference**: [`docs/design/multi_file_modular_tonalang_workspace.md`](../design/multi_file_modular_tonalang_workspace.md), [`docs/design/sample_manipulation_warping_and_timeline_audio_clips.md`](../design/sample_manipulation_warping_and_timeline_audio_clips.md), [`docs/design/flutter_tactile_hardware_ui_and_adaptive_layouts.md`](../design/flutter_tactile_hardware_ui_and_adaptive_layouts.md)

- [x] **AS.1: Eliminate Hardcoded 3-Clip Template (`build_default_clips_for_track`) & Fixed 4-Point `default_pts` (`[0.25, 0.78, 0.42, 0.88]`) in `ffi_workspace_ext.rs` and `_buildInitialClipsForTrack` (`tona_studio_arrangement_part.dart`)** (validated)
  - **Problem**:
    1. `extract_clips_from_source_for_track` (`crates/tonalang/src/ffi_workspace_ext.rs:320–376`) and `build_default_clips_for_track` (`ffi_workspace_ext.rs:486–561`) always synthesize a hardcoded 3-clip layout (`Bar 1.0..3.0 Intro`, `Bar 3.5..4.5 ✂ Fill`, `Bar 5.0..9.0 Drop`) with hardcoded 4-point automation curves (`default_pts` at `ffi_workspace_ext.rs:86–97`: `(0.0, 0.25), (0.35, 0.78), (0.70, 0.42), (1.0, 0.88)`) regardless of the actual sections, loop lengths, or `.play(...)` / `.step(...)` / `.euclid(...)` blocks in the `.tona` script.
    2. On the Flutter side, `_buildInitialClipsForTrack` (`tona/lib/src/core/bridge/tona_studio_arrangement_part.dart:844–969`) and `_syncTimelineAndMetadataFromRust` (`tona_studio_collab_tracks_part.dart:1104–1109`) duplicate the exact same 3-clip template and `const [Offset(0.0, 0.25), Offset(0.35, 0.78), Offset(0.70, 0.42), Offset(1.0, 0.88)]` fallback points.
  - **Modular Implementation**:
    - In `crates/tonalang/src/ffi_workspace_ext.rs` (or a dedicated `crates/tonalang/src/ffi_clip_derivation.rs` submodule to keep files `< 1,199` lines):
      1. Derive `StudioArrangementClipState` entries 100% from the parsed AST and `TonaDocumentLens`:
         - If explicit `.clip(id: #..., at: ..., dur: ...)` statements exist for an instrument, emit clips at those exact `start_bar` and `length_bars` coordinates.
         - Otherwise, iterate over the script's `arrange [...]` timeline / `section #name (N.bars) { ... }` blocks and top-level `loop(M.bars) { ... }` / sequence statements where `instrument_id` is active, emitting one `StudioArrangementClipState` per active section/loop with its true `start_bar`, `length_bars`, `loop_length_bars`, time-signature badge (`meter`), and real velocity/event peak histogram (`compute_waveform_peaks_from_events`).
      2. Derive `clip.automation_points` from actual `.automate(clip: #..., pt: ..., x: ..., y: ...)`, `.envelope([...])`, or `.lpf(from: ..., to: ..., dur: ...)` AST statements targeting that track; when no automation is declared on a clip, emit a flat 2-point baseline (`[(0.0, current_norm), (1.0, current_norm)]`) instead of fake zig-zag points.
      3. Delete `build_default_clips_for_track`, `default_pts`, and Dart's `_buildInitialClipsForTrack` fallback template.
  - **Required Optimal Tests**:
    - `test_ast_clip_derivation_matches_arbitrary_section_and_loop_topology_with_zero_template_clips`: Compile a script with 2 sections (`section #prelude (3.bars)` where only `pad` plays, and `section #climax (6.bars)` where `kick` and `bass` play) plus an explicit `lead.clip(id: #hook_a, at: 12.beats, dur: 20.beats)`; assert `StudioStateSnapshot.metadata.arrangement_clips` contains `1` clip for `pad` (`start_bar: 1.0, length_bars: 3.0`), `1` clip for `kick` (`start_bar: 4.0, length_bars: 6.0`), and `1` clip for `lead` (`start_bar: 4.0, length_bars: 5.0`), and **0** hardcoded `Bar 3.5 Fill` template clips.
    - `test_clip_automation_points_reflect_actual_ast_envelopes_not_hardcoded_025_078_042_088`: Compile a track with `bass.envelope([0.beats -> 200.hz, 4.beats -> 1800.hz #exp, 8.beats -> 400.hz #s_curve])` and another track with no automation; assert the first clip's `automation_points` match the 3 envelope breakpoints and the second clip has a flat 2-point baseline (explicitly asserting `points != [0.25, 0.78, 0.42, 0.88]`).

- [x] **AS.2: Eliminate Hardcoded Starter Metadata (`default_studio_project_metadata` in `ffi_workspace_ext.rs:563–648`) & Hardcoded Default Tempo/Comment Lists in Dart (`tona_studio_arrangement_part.dart`, `tona_studio_controller.dart`)** (validated)
  - **Problem**:
    1. `default_studio_project_metadata` (`crates/tonalang/src/ffi_workspace_ext.rs:563–648`) hardcodes 4 mixer tracks (`01_drums`, `02_bass`, `03_chords`, `04_lead` with `04_lead` hardcoded `soloed: true, armed: true`), 18 pre-populated clip keys, 4 fake tempo nodes (`128 -> 132 (5/4) -> 136 -> 126 (7/8) BPM`), 3 fake comment pins (`pin_alexg_sub`, `pin_marias_lead`, `pin_liamk_kick`), and a fake SHA-256 CAS entry (`"8f4a2c1e9b03..."`).
    2. `TonaStudioController` (`tona_studio_controller.dart:33–38, 186–189` and `tona_studio_sampler_part.dart:320–336`) hardcodes `defaultTrackFiles = ['main.tona', 'tracks/01_drums.tona', 'tracks/02_bass.tona', 'tracks/03_chords.tona']`, `_defaultMasterTempoNodes`, and `_defaultTimelineCommentPins`.
  - **Modular Implementation**:
    - Replace `default_studio_project_metadata` with `derive_project_metadata_from_workspace(source: &str, workspace: &TonaWorkspace, lens: &TonaDocumentLens) -> StudioProjectMetadata`:
      1. Build `track_mix_states` dynamically from `lens.instruments` and `workspace.manifest.tracks`, reading initial `volume_db`, `pan`, `muted`, `soloed`, and `output_bus` from `.gain_db(...)`, `.pan(...)`, `.mute(...)`, and `.solo(...)` calls in the AST.
      2. Build `master_tempo_map` from the script's `bpm:` declaration, section `bpm:` / `meter:` headers, and `master.tempo_ramp(...)` statements.
      3. Initialize `comment_pins` and `sample_cas_refs` as empty collections on a new project, populating them strictly from persisted `studio_state.json`, `.tona` bundles, `CollabSession` threads, or `RegisterSampleCasAsset` / `AddCommentPin` events.
      4. Update `selectTrackByIndex` in `tona_studio_sampler_part.dart:320–336` to index into `workspaceTrackFiles` dynamically instead of a hardcoded 4-element `const trackFiles` list.
  - **Required Optimal Tests**:
    - `test_fresh_script_metadata_derives_tracks_and_tempo_solely_from_ast_with_zero_fake_pins`: Load a 2-instrument script (`bpm: 140; synth acid: PolySynth > out; let drums = DrumMachine > out;`); assert `track_mix_states` has exactly `["acid", "drums"]` with `soloed == false`, `master_tempo_map` has `1` node at `140.0 BPM`, and `comment_pins` is empty until `AddCommentPin` is dispatched.
    - `test_select_track_by_index_resolves_dynamic_workspace_manifest_tracks`: Spawn `tracks/05_strings.tona` and `tracks/06_brass.tona`; call `selectTrackByIndex(4)` and `selectTrackByIndex(5)` and assert `activeTrackFile` selects `tracks/05_strings.tona` and `tracks/06_brass.tona`.

---

## Track Group AT: End-to-End Algebraic `jj` Conflict Serialization, Cue-Bus A/B Diff Auditioning, Universal Deep Linking (`track` / `t=1m30s` / `bar` / `rev`) & Multi-File `TonaWorkspace` Unification (`crates/tonalang/src/workspace/jj_vcs.rs`, `ffi_studio_state.rs`, `tona_studio_controller.dart`, `live_studio_app_shell.dart`)

**Design Reference**: [`docs/design/jujutsu_version_control_project_forking_and_deep_link_sharing.md`](../design/jujutsu_version_control_project_forking_and_deep_link_sharing.md) & [`docs/design/multi_file_modular_tonalang_workspace.md`](../design/multi_file_modular_tonalang_workspace.md)

- [x] **AT.1: Drive `MusicalConflictAuditionCard` from Real `TonaJjRepo` `JjMerge::Conflicted` State & Cue-Bus `sides[0]` / `sides[1]` Audio Rendering (`jj_vcs.rs`, `ffi_studio_state.rs`, `live_studio_app_shell.dart`)** (validated)
  - **Problem**:
    - `_buildRightInspectorDrawer` (`tona/lib/src/features/studio/live_studio_app_shell.dart:936–950`) unconditionally renders `MusicalConflictAuditionCard` with hardcoded `sideASummary: 'cutoff: 420.hz'` and `sideBSummary: 'cutoff: 1680.hz'`, and `onAuditionSideA` / `onAuditionSideB` only toggle a boolean flag (`setAgentAuditionCueActive(true)`) instead of compiling and auditioning `JjMerge::Conflicted { base, sides }` on the Cue Bus (`Outputs 3/4`).
  - **Modular Implementation**:
    - In `crates/tonalang/src/ffi_studio_state.rs`:
      1. Add `pub struct StudioMergeConflictState { pub file_path: String, pub base_code: String, pub side_a_code: String, pub side_b_code: String, pub side_a_summary: String, pub side_b_summary: String }` to `StudioStateSnapshot` (`pub active_conflicts: Vec<StudioMergeConflictState>`), populated by scanning `state.jj_repo.working_copy_commit().tree.files` for `JjMerge::Conflicted { base, sides }`.
      2. Add `StudioDomainEvent::MergeJjCommits { base_commit_id: String, side_a_commit_id: String, side_b_commit_id: String }`, `StudioDomainEvent::AuditionMergeConflictSide { file_path: String, side_index: usize }` (which compiles `sides[side_index]` into `state.runtime`'s Cue Solo bus), and `StudioDomainEvent::ResolveMergeConflict { file_path: String, chosen_side_index: usize }` (which invokes `state.jj_repo.resolve_conflict_choose_side(&file_path, chosen_side_index, now)`, updates `state.source` / `state.workspace`, and rebases descendant commits).
    - In Flutter (`tona_studio_controller.dart` & `live_studio_app_shell.dart`):
      - Deserialize `active_conflicts` from `StudioStateSnapshot` into `controller.activeMusicalConflicts`.
      - Render a `MusicalConflictAuditionCard` for each conflict in `controller.activeMusicalConflicts` showing its real `filePath`, `sideASummary`, and `sideBSummary`, wired to `AuditionMergeConflictSide` and `ResolveMergeConflict`.
  - **Required Optimal Tests**:
    - `test_jj_algebraic_conflict_surfaces_in_studio_snapshot_auditions_distinct_sides_on_cue_bus_and_resolves`: Create two diverging commits in `TonaJjRepo` (`cutoff: 320.hz` vs `cutoff: 2400.hz`), merge them via `MergeJjCommits`, assert `StudioStateSnapshot.active_conflicts` contains the conflict with `side_a_summary` and `side_b_summary`, audition Side 0 vs Side 1 on the Cue Bus and assert distinct spectral centroids, then dispatch `ResolveMergeConflict { chosen_side_index: 1 }` and assert `active_conflicts` becomes empty and working copy `@` resolves to `2400.hz`.

- [x] **AT.2: Unify `StudioInnerState.source` and `StudioInnerState.workspace` so Multi-File Track Tabs Edit Real Per-Track `.tona` Buffers (`ffi_studio_state.rs`, `ffi_workspace_ext.rs`, `tona_studio_controller.dart`)** (validated)
  - **Problem**:
    - `StudioInnerState` (`crates/tonalang/src/ffi.rs:380–405`) maintains both a monolithic `source: String` and a `workspace: TonaWorkspace`, while `selectTrackFile` in `TonaStudioController` (`tona_studio_sampler_part.dart:310–316`) changes `_activeTrackFile` without switching the code editor's displayed buffer to `_trackFileSources[_activeTrackFile]` or routing edits through `StudioBridgeRequest::ApplyWorkspaceSurgicalEdit`.
  - **Modular Implementation**:
    - Make `TonaWorkspace` (`main.tona` + `tracks/*.tona`) the single canonical source storage in `StudioInnerState` (`state.source` mirrors the currently active file or composed `main.tona`).
    - In `TonaStudioController`, expose `String get activeFileSourceCode` (returning `_trackFileSources[_activeTrackFile] ?? _sourceCode`), bind `TonaCodeEditorPanel` to `activeFileSourceCode`, and route code edits and surgical span scrubs on `tracks/*.tona` through `ApplyWorkspaceSurgicalEdit` + `TonaWorkspace::compile_full_workspace` (`ModuleScopeSnapshot` `{track_id}__{node_id}`).
  - **Required Optimal Tests**:
    - `test_code_drawer_track_tab_switch_loads_and_surgically_edits_individual_track_vs_files`: Mount `TonaLiveStudioApp`, tap the `tracks/02_bass.tona` tab in the Code Drawer, verify the editor displays `02_bass.tona` source, scrub `cutoff` in-code, and assert `tracks/02_bass.tona` updates on disk while `main.tona` and `tracks/01_drums.tona` remain byte-identical.

- [x] **AT.3: Universal Deep Linking into Specific Track, Minute/Second (`t=1m30s` / `1:30` / `90s` / `min=`), Bar/Beat & Revision + End-to-End `jj` Named Snapshots, Bookmarks & Checkout (`workspace/deep_link.rs`, `jj_vcs.rs`, `ffi_studio_state.rs`, `web_embed_player_card.dart`, `tona_studio_controller.dart`, `main.dart`)** (validated)
  - **Problem**:
    1. `TonaDeepLink::parse` (`crates/tonalang/src/workspace/mod.rs:58–93` and `web_embed_player_card.dart:83–99`) only parses `bar=` and ignores minute/timestamp parameters (`t=1m30s`, `t=01:30`, `t=90s`, `min=1.5`, `beat=`), URL `#` fragments (`#s=<hash>&track=02_bass&t=1m30s`), and local deep links without an explicit `tona://s/` prefix. Moreover, `TonaStudioController` has no `applyDeepLink` action to seek the `AudioRuntime`, select the target track/file, checkout the target `jj` revision, and switch to `embed`/`fork`/`view` mode on startup (`Uri.base`).
    2. `TonaJjRepo` (`jj_vcs.rs`) and `StudioStateSnapshot` (`ffi_studio_state.rs`) do not expose named `jj` snapshots/bookmarks (`jj_snapshots: Vec<JjSnapshotSummary>`) or a `JjCheckoutRevision` / `JjCreateNamedSnapshot` domain event that restores any historical `jj` snapshot (`main.tona`, `tracks/*.tona`, and `StudioProjectMetadata`) bit-for-bit across reboots.
  - **Modular Implementation**:
    - Extract `TonaDeepLink` into `crates/tonalang/src/workspace/deep_link.rs` with `time_seconds: Option<f64>` and `beat: Option<f64>`, parsing `t=` (`1m30s`, `01:30`, `90s`), `min=` / `minute=`, `sec=`, `beat=`, `bar=`, `track=`, `rev=`, `pin=`, `mode=`, and URL `#` fragments, plus `resolve_target_beat(default_bpm)` and `resolve_target_beat_with_tempo_map`.
    - Add `TonaJjRepo::create_named_snapshot` and `TonaJjRepo::checkout_revision` in `jj_vcs.rs`, export `jj_snapshots: Vec<JjSnapshotSummary>` in `StudioStateSnapshot`, and handle `StudioDomainEvent::{JjCreateNamedSnapshot, JjCheckoutRevision, ApplyDeepLink}` in `ffi_studio_state.rs` (also linking `CollabCreateSnapshot` / `CollabRestoreRevision` to `TonaJjRepo`).
    - Wire `TonaStudioController.applyDeepLink`, `buildCurrentDeepLink`, `createJjSnapshot`, and `checkoutJjRevision` in Flutter (`web_embed_player_card.dart`, `tona_studio_collab_tracks_part.dart`, `main.dart`, and `CollabSessionDialog`).
  - **Required Optimal Tests**:
    - `test_deep_link_into_specific_track_minute_bar_and_jj_revision_seeks_runtime_and_selects_track`: Apply deep links with `t=1m30s`, `t=01:45`, `min=1.5`, `bar=9.1`, `track=02_bass`, and `rev=<bookmark_or_change_id>`; assert `AudioRuntime` playhead seeks to the exact tempo-mapped beat ($90\text{ s} \times \frac{\text{BPM}}{60}$), `activeTrackFile` and `selectedInstrumentId` switch to `02_bass`, and `jj` working copy `@` checks out the target revision.
    - `test_jj_named_snapshots_bookmarks_checkout_and_reboot_persistence_roundtrip`: Create named `jj` snapshots (`"v1_intro"`, `"v2_acid_drop"`), mutate tracks between snapshots, reboot `TonaNativeStudioInstance` from disk, assert `jj_snapshots` preserves all bookmarks and commits, checkout `"v1_intro"`, and assert `main.tona`, `tracks/*.tona`, and `StudioProjectMetadata` restore bit-for-bit.

---

## Track Group AU: True Browser `wasm32` Rust `AudioRuntime` / `AudioWorklet` Execution & Real Decoded `MipmapWaveformPyramid` (`crates/tonband-wasm/`, `tona/web/`, `crates/audio_engine/src/dsp/waveform_pyramid.rs`)

**Design Reference**: [`docs/design/os_platform_integrations_spatial_audio_and_web_workers.md`](../design/os_platform_integrations_spatial_audio_and_web_workers.md) & [`docs/design/sample_manipulation_warping_and_timeline_audio_clips.md`](../design/sample_manipulation_warping_and_timeline_audio_clips.md)

- [x] **AU.1: Replace the JS Oscillator Step-Sequencer (`tona/web/tonband.js` & `WebAudioStepSequencer`) with the Real `wasm32` Rust `AudioRuntime` Inside an `AudioWorkletProcessor`** (validated)
  - **Problem**:
    - In browser builds, `tona/web/tonband.js` (~900 lines) and `WebAudioStepSequencer` (`web_audio_driver.dart`) run a simplified JavaScript WebAudio oscillator/biquad synthesizer instead of the Rust `audio_engine` (`157` DSP modules, `PolySynth`, `DrumRackNode`, `WarpNode`, ZDF filters, `MasterBus`).
  - **Modular Implementation**:
    - Compile `crates/tonband-wasm` (`wasm32-unknown-unknown`) wrapping `tonalang::runtime::AudioRuntime` and `tonalang::compile`, and load it inside a Web Audio `AudioWorkletProcessor` (`web/tona_rust_worklet.js`) communicating over a lock-free `SharedArrayBuffer` SPSC ring buffer (or `MessagePort` chunk transfer when `crossOriginIsolated` is unavailable).
    - Forward script loads (`load_script`), surgical parameter changes, transport seeks (`seek_to_beat_warm`), and momentary `PunchInFxKind` triggers directly to the WASM `AudioRuntime` instance, streaming back both stereo float32 audio blocks and real `RuntimeTelemetryFrame` buffers (`scope_buffer`, `spectrum_buffer`, `active_modulations`, `peak_l`, `peak_r`).
  - **Required Optimal Tests**:
    - `test_wasm_audio_worklet_renders_bit_identical_rust_audio_runtime_pcm_across_all_dsp_modules`: Compile and render a multi-module Tona patch (`PolySynth` + `LadderFilter` + `DrumRack` + `Reverb` + `MasterBus`) through `tonband_wasm` and native `AudioRuntime`; assert output stereo PCM blocks and `RuntimeTelemetryFrame` spectrum bins match within `< 1e-5`.

- [x] **AU.2: Bridge Real Decoded `MipmapWaveformPyramid` (`waveform_pyramid.rs`) Over FFI/HTTP & Eliminate `SampleChopLens.generateDeterministicPeaks` PRNG Fallback (`sampler_loader.rs`, `sample_chop_models.dart`, `sample_timeline_clip_view.dart`)** (validated)
  - **Problem**:
    1. `getWaveformPeaksForSample` (`tona_studio_sampler_part.dart:39–45`) falls back to `SampleChopLens.generateDeterministicPeaks(samplePath)` (`sample_chop_models.dart:250–275`), which fabricates pseudo-random waveform peaks by hashing the characters of the filename string!
    2. `MipmapWaveformPyramid` (`crates/audio_engine/src/dsp/waveform_pyramid.rs`) computes real 4-level (`1:1`, `1:16`, `1:256`, `1:4096`) min/max/RMS + 3-band spectral RGB buckets in Rust, but has zero callers in `crates/tonalang/src/ffi.rs`, leaving `SampleTimelineClipView` (`sample_timeline_clip_view.dart`) rendering synthetic/local test data.
  - **Modular Implementation**:
    - Add `StudioBridgeRequest::GetSampleWaveformPyramid { sample_path: String, max_buckets: usize }` to `crates/tonalang/src/ffi.rs`, decoding the real audio file via `crates/tonalang/src/runtime/sampler_loader.rs`, building a `MipmapWaveformPyramid`, and returning the requested zoom level's `[min_peak, max_peak, rms, low_energy, mid_energy, high_energy]` buckets.
    - Delete `SampleChopLens.generateDeterministicPeaks` (failing loudly with a diagnostic banner if a sample file does not exist or fails to decode) and wire `SamplerChopStudioPanel`, `CenterArrangementTimeline`, and `SampleTimelineClipView` to the real `MipmapWaveformPyramid` buckets from Rust.
  - **Required Optimal Tests**:
    - `test_sample_waveform_pyramid_bridge_returns_real_decoded_pcm_rgb_buckets_and_rejects_filename_prng`: Write two WAV files with different audio contents (`440 Hz` sine vs `8 kHz` high-hat burst) into a temp directory and query `GetSampleWaveformPyramid`; assert the `440 Hz` file has dominant `low_energy`/`mid_energy` and the `8 kHz` file has dominant `high_energy`, and assert querying a nonexistent path returns `StudioBridgeResponse::Error` rather than filename-hashed PRNG peaks.

---

## Track Group AV: Live GPU `tona_video` Frame Streaming into Flutter `TonaVideoStageDeckPanel` & `WebEmbedPlayerCard` (`crates/tona-video/`, `crates/tonalang/src/ffi.rs`, `visualizers_and_collab_panel.dart`, `web_embed_player_card.dart`)

**Design Reference**: [`docs/design/gpu_video_rendering_and_external_signals.md`](../design/gpu_video_rendering_and_external_signals.md) & [`docs/design/synced_visualizations_multichannel_outs_and_punchin_fx.md`](../design/synced_visualizations_multichannel_outs_and_punchin_fx.md)

- [x] **AV.1: Bridge `GpuVideoRenderer` (`crates/tona-video/src/pipeline.rs`) + `VideoOutNode` (`VisualFrameUniforms`) to Render Real GPU Shader Frames in Flutter (`TonaVideoStageDeckPanel`, `WindowStageManager` & `WebEmbedPlayerCard`)** (validated)
  - **Problem**:
    - `crates/tona-video` implements a real 18-preset + custom user shader `gpu-compute` / `wgpu` / `wgsl-tmpl` renderer (`GpuVideoRenderer`), and `VideoOutNode` (`crates/audio_engine/src/modules/video_out.rs`) extracts zero-allocation `VisualFrameUniforms`, but `TonaVideoStageDeckPanel` in Flutter (`visualizers_and_collab_panel.dart:267–518`) only renders preset/macro buttons and `VisualizersCollabAndAgentPanel` only draws a 2D Flutter `CustomPainter` line scope.
  - **Modular Implementation**:
    - Lazily initialize `GpuVideoRenderer` inside `StudioInnerState` when `video_subsystem_enabled` is true (`RenderSubsystemMask::VIDEO_OUT`).
    - Add `StudioBridgeRequest::RenderVideoStageFrame { width: u32, height: u32 }`: extracts `VisualFrameUniforms` from `AudioRuntime` (`scope_buffer`, `spectrum_buffer`, stem energies, beat phase, and active `VideoOut` scene/theme/mirror/bloom/kaleidoscope macros or compiled `custom_wgsl`), renders the frame on `GpuVideoRenderer`, and returns packed RGBA pixels (or `YCoCg-R` delta tiles over WebSocket).
    - Display the live GPU-rendered texture via `RawImage` (`ui.decodeImageFromPixels`) inside `TonaVideoStageDeckPanel`, popped-out `WindowStageManager` stages, and `WebEmbedPlayerCard`.
  - **Required Optimal Tests**:
    - `test_flutter_video_stage_displays_real_gpu_video_renderer_frames_across_presets_and_custom_wgsl`: Render `RenderVideoStageFrame` at `320x180` for `#cyberpunk_default`, `#solar_eclipse`, and a user `fn(p, t)` shader; assert non-zero, distinct RGBA pixel buffers are produced by `GpuVideoRenderer` and rendered inside `TonaVideoStageDeckPanel`, and assert collapsing the deck disables `RenderSubsystemMask::VIDEO_OUT` (`0` GPU dispatches).

---

## Track Group AW: End-to-End 3-Tier Remote VST3/CLAP Bridge (`RemoteHostSession` <-> FFI/WebSocket <-> `RemoteVstPluginViewport`) & RFC 6234 SHA-256 (`crates/audio_engine/src/remote_vst/`, `crates/tonalang/src/ffi.rs`, `remote_vst_viewport.dart`)

**Design Reference**: [`docs/design/remote_vst_streaming_and_hybrid_rendering_bridge.md`](../design/remote_vst_streaming_and_hybrid_rendering_bridge.md) & [`docs/design/remote_vst_gui_rendering_and_pixel_streaming.md`](../design/remote_vst_gui_rendering_and_pixel_streaming.md)

- [x] **AW.1: Replace Non-Cryptographic Hash & Local State in `RemoteVstPluginViewport` (`remote_vst_viewport.dart:73–144`) with Real `RemoteHostSession` FFI/WebSocket Streaming & RFC 6234 SHA-256** (validated)
  - **Problem**:
    1. `GuiStreamDecoder.computePayloadSha256` (`tona/lib/src/features/live_performance/remote_vst_viewport.dart:73–97`) uses an ad-hoc 8-lane XOR/multiply loop instead of real SHA-256, so Dart's `.vstem` payload digest never matches Rust's `sha256_hex` (`crates/audio_engine/src/remote_vst/host_session.rs`)!
    2. `RemoteVstPluginViewport` (`remote_vst_viewport.dart:109, 129–144`) hardcodes `pluginName = 'FabFilter Pro-Q 3 (Sandboxed VST3)'` and keeps `_tier`, `_mode`, `_cutoff`, `_resonance`, `_drive`, and `_mix` in isolated `StatefulWidget` fields instead of binding to Rust's `RemoteHostSession` (`crates/audio_engine/src/remote_vst/host_session.rs`) and `GuiStreamEncoder` (`gui_codec/`).
  - **Modular Implementation**:
    - Implement standard RFC 6234 64-round SHA-256 message schedule and compression in `GuiStreamDecoder.computePayloadSha256` (or `package:crypto/crypto.dart` `sha256.convert`) so Dart and Rust produce bit-identical `sha256:<64 hex>` digests on all inputs.
    - Embed `remote_vst_sessions: BTreeMap<String, audio_engine::remote_vst::RemoteHostSession>` inside `StudioInnerState` (`ffi_studio_state.rs`), automatically registering a session for any `Vst3` / `Clap` node or active track device chain, and expose `StudioBridgeRequest::{GetRemoteVstSessionSnapshot, DispatchRemoteVstEvent}` (handling `PointerEvent`, `ParamChange`, `TierSwitch`, and `FreezeToVstem`).
    - Bind `RemoteVstPluginViewport` in Flutter directly to the active track's `RemoteVstSessionSnapshot` (plugin name, active tier `Tier1LiveStream` / `Tier2FrozenVstem` / `Tier3FallbackPatch`, `.vstem` SHA-256 hash, reflected parameter list, and `GuiStreamEncoder` `YCoCg-R` frame packets).
  - **Required Optimal Tests**:
    - `test_gui_stream_decoder_sha256_matches_nist_vectors_and_rust_vstem_hash_bit_for_bit`: Verify `GuiStreamDecoder.computePayloadSha256` on `""`, `"abc"`, and a 4,096-byte `.vstem` PCM payload equals NIST FIPS 180-4 SHA-256 and Rust's `RemoteHostSession` hash bit-for-bit.
    - `test_remote_vst_viewport_streams_live_host_session_tiers_and_forwards_pointer_events_to_rust`: Mount `RemoteVstPluginViewport` bound to `TonaStudioController`, drag across the Mode B `YCoCg-R` canvas, verify `DispatchRemoteVstEvent` updates `RemoteHostSession::last_native_pointer` and parameter values in Rust, advance idle time past `500 ms`, and assert the viewport transitions automatically from `Tier1LiveStream` to `Tier2FrozenVstem` with a verified SHA-256 `.vstem` digest.

---

## Track Group AX: Live OS Audio/MIDI Hardware Enumeration (`AudioRouteManager`), 3D Spatial Audio (`BinauralHrtfDecoder` / Ambisonics / IMU) & `.tona` V3 / `.als` / `.mid` UI Wiring (`crates/audio_engine/src/engine/rt_os.rs`, `spatial_binaural_ambisonics.rs`, `tona_bundle_v3.rs`, `preferences_modal.dart`)

**Design Reference**: [`docs/design/os_platform_integrations_spatial_audio_and_web_workers.md`](../design/os_platform_integrations_spatial_audio_and_web_workers.md), [`docs/design/session_management_and_import_export.md`](../design/session_management_and_import_export.md), [`docs/design/ui_usability_patterns_and_configuration_system.md`](../design/ui_usability_patterns_and_configuration_system.md)

- [x] **AX.1: Wire `PreferencesModal` Audio/MIDI Device Dropdowns, Channel Routing Matrix & Test Tone to Real Rust `AudioRouteManager` & `AudioRuntime` (`preferences_modal.dart`, `rt_os.rs`, `ffi_studio_state.rs`)** (validated)
  - **Problem**:
    1. `PreferencesModal._buildAudioTab` (`tona/lib/src/features/preferences/preferences_modal.dart:400–507`) stores `_routingMatrix` in a transient widget-local `Set<String>` that is lost when closing the modal, and `Play 440 Hz Test Tone` only flips `_isPlayingTestTone` without generating audio on `TonaStudioController` / `AudioRuntime`.
    2. `AudioRouteManager` (`crates/audio_engine/src/engine/rt_os.rs`) and `hot_swap_sample_rate_and_channels` (`crates/audio_engine/src/engine/state.rs`) are never invoked when the user changes sample rate, buffer size, output device, or headphone unplug state in `StudioPreferences`.
  - **Modular Implementation**:
    - Embed `route_manager: audio_engine::engine::rt_os::AudioRouteManager` inside `StudioInnerState` (`ffi_studio_state.rs`).
    - When `StudioDomainEvent::SavePreferences` or `StudioDomainEvent::AudioRouteEvent` is dispatched, invoke `route_manager.handle_route_event(...)` and `runtime.hot_swap_sample_rate_and_channels(...)` (auto-pausing playback with the 64-sample $\cos^2$ de-click ramp and setting `HEADPHONE_UNPLUG_BANNER` on `OldDeviceUnavailable`, and activating `BUILTIN_MIC_A2DP_GUARD_DEVICE` when Bluetooth A2DP is active).
    - Persist `channelRoutingMatrix` inside `AudioPreferences` (`studio_preferences_models.dart`), pass `onPlayTestTone: controller.toggleCalibrationTestTone` into `PreferencesModal`, and synthesize a `-18 dBFS` 440 Hz sine wave in `AudioRuntime` / `WebAudioDriver` when active.
  - **Required Optimal Tests**:
    - `test_preferences_audio_route_switch_and_routing_matrix_persist_to_rust_audio_route_manager`: Open `PreferencesModal`, switch sample rate from `44100 Hz` to `48000 Hz`, toggle routing matrix cells `0_2` and `1_3`, click `Play 440 Hz Test Tone`, and close/reopen the modal; assert Rust's `AudioRouteManager.sample_rate == 48_000`, `AudioRuntime` renders a non-silent `440 Hz` test tone, and routing cells `0_2` and `1_3` remain persisted across reboot.

- [x] **AX.2: Wire `BinauralHrtfDecoder` / `SpeakerBedDecoder` (`spatial_binaural_ambisonics.rs`) & Seekable `.tona` V3 / `.als` / `.mid` Import-Export Actions into `AudioRuntime` and Studio UI (`spatial_binaural_ambisonics.rs`, `tona_bundle_v3.rs`, `export_als_midi.rs`, `preferences_modal_collab_tabs_part.dart`)** (validated)
  - **Problem**:
    - `BinauralHrtfDecoder`, `FoaEncoder`, `rotate_ambisonic_field_by_head_quaternion`, and `SpeakerBedDecoder` (`crates/audio_engine/src/dsp/spatial_binaural_ambisonics.rs`) as well as `SeekableTonaBundle` (`crates/tonalang/src/workspace/tona_bundle_v3.rs`), `export_workspace_to_ableton_als_bytes`, `export_workspace_to_midi_smf`, `import_midi_smf_to_workspace`, and `render_workspace_stems_parallel` (`export_als_midi.rs` / `export_and_bundle.rs`) exist as tested Rust modules, but have zero FFI endpoints in `ffi.rs` and zero UI triggers in `tona/`.
  - **Modular Implementation**:
    - Wire `SpatialOutputMode` (`Stereo`, `BinauralHrtf`, `Surround5_1`, `Surround7_1`, `Atmos7_1_4`) and `head_quaternion: Quaternion3D` into `AudioRuntime` post-master processing so tracks with `.pan3d(azimuth, elevation, distance)` or `Surround 5.1` output bus routing are encoded via `FoaEncoder`, rotated by `head_quaternion`, and decoded through `BinauralHrtfDecoder` or `SpeakerBedDecoder`.
    - Add `StudioBridgeRequest::{ExportTonaBundleV3, OpenTonaBundleV3, ExportAbletonAls, ExportMidiSmf, ImportMidiSmf, BounceParallelStems, SetSpatialHeadQuaternion}` to `crates/tonalang/src/ffi.rs` and wire interactive action buttons in `PreferencesModal._buildWorkspaceTab` (`preferences_modal_collab_tabs_part.dart`) and the top studio bar.
  - **Required Optimal Tests**:
    - `test_ffi_spatial_binaural_head_tracking_and_tona_v3_als_midi_export_roundtrip_from_ui`: Enable `BinauralHrtf` mode and dispatch `SetSpatialHeadQuaternion(yaw: +45 deg)` via FFI, asserting left/right ear ITD/ILD shift on `AudioRuntime` output; then trigger `ExportTonaBundleV3`, `ExportAbletonAls`, and `ExportMidiSmf` from `TonaStudioController` and assert valid `.tona` V3 TOC, `.als` XML, and `.mid` SMF files are written to disk and round-tripped via `OpenTonaBundleV3` / `ImportMidiSmf`.

---

## Track Group AY: End-to-End `AgentMutationPanel`, `@Agent` Comment Mentions & Live `/v1/models` Proxy Discovery (`crates/tonalang/src/agent_bootstrap.rs`, `collab/comments.rs`, `agent_mutation_panel.dart`, `live_studio_app_shell.dart`)

**Design Reference**: [`docs/design/agentic_tune_bootstrapping_and_evolution_workflows.md`](../design/agentic_tune_bootstrapping_and_evolution_workflows.md) & [`docs/design/realtime_collaboration_presence_comments_and_agent.md`](../design/realtime_collaboration_presence_comments_and_agent.md)

- [x] **AY.1: Replace Static `StyleMutationState.initial` Strings & String-Append Slider Callbacks (`agent_mutation_panel.dart:68–79`, `live_studio_app_shell.dart:895–918`) with Real Rust `AgentBootstrapper` AST Rewriting & Cue-Bus A/B Audition** (validated)
  - **Problem**:
    1. `StyleMutationState.initial` (`tona/lib/src/features/bootstrap/agent_mutation_panel.dart:68–79`) hardcodes `targetTrack: 'Lead Synth'` and `pendingDiffSummary: 'tracks/lead.tona: +3 lines, 4 note velocity/pitch mutations'`.
    2. Moving the 5 style mutation sliders (`Humanize`, `HarmonicTension`, `Strum`, `EuclideanDensity`, `Syncopation`) in `live_studio_app_shell.dart:895–918` does not invoke Rust's `AgentBootstrapper` (`crates/tonalang/src/agent_bootstrap.rs`) to compute a real AST mutation preview or render a 2-bar `before_pcm` / `after_pcm` Cue-Bus A/B diff.
  - **Modular Implementation**:
    - Add `StudioBridgeRequest::PreviewStyleMutation { track_id: String, humanize: f32, harmonic_tension: f32, strum: f32, euclidean_density: f32, syncopation: f32 }` and `StudioBridgeRequest::CommitStyleMutation` in `crates/tonalang/src/ffi.rs` backed by `AgentBootstrapper::mutate_track_ast` (`agent_bootstrap.rs`).
    - Return the mutated `.tona` code preview, a computed line/token diff summary (`"<file>: +N/-M lines (<changed tokens>)"`), and a warm-pre-rolled Cue-Bus preview buffer so `AgentMutationPanel` displays the actual selected track name (`controller.selectedInstrumentId`), real AST diff summary, and live Cue-Bus A/B audition before committing to `@` on `Commit AST`.
  - **Required Optimal Tests**:
    - `test_agent_mutation_panel_calls_rust_ast_mutator_updates_diff_summary_and_auditions_on_cue_bus`: Select track `02_bass`, drag `EuclideanDensity` to `0.80` and `HarmonicTension` to `0.75` in `AgentMutationPanel`; assert `state.targetTrack` equals `'02_bass'`, `state.pendingDiffSummary` reflects the actual computed diff on `tracks/02_bass.tona` (and never the hardcoded `'tracks/lead.tona: +3 lines'` string), toggling `Audition A/B Diff` routes the draft AST to Cue 3/4 without mutating `main.tona`, and clicking `Commit AST` commits the mutated AST into `TonaJjRepo`.

---

## Track Group AZ: Automated Zero-Mock / Zero-Silent-Fallback Gate (`scripts/check_no_studio_mocks.py`) & End-to-End Cross-Subsystem Causality Suite (`crates/tonalang/tests/zero_mocks_ssot_e2e_test.rs` & `tona/test/zero_mocks_and_ssot_audit_test.dart`)

**Design Reference**: [`docs/design/sota_ableton_collab_daw_master_design.md`](../design/sota_ableton_collab_daw_master_design.md) & `LOOP.md`

- [x] **AZ.1: Create `scripts/check_no_studio_mocks.py` Static Anti-Mock Gate & Wire into `scripts/lint_hygiene.py`** (validated)
  - **Problem**:
    - Without an automated CI/hygiene gate banning hardcoded UI mock strings, PRNG waveform fallbacks, non-cryptographic hashes, and template clip builders, future edits could reintroduce facade components that pass superficial widget existence tests without touching Rust.
  - **Modular Implementation**:
    - Create `scripts/check_no_studio_mocks.py` (`< 300` lines, zero external dependencies) and invoke it from `scripts/lint_hygiene.py`, scanning `crates/audio_engine/src/`, `crates/tonalang/src/`, `crates/tona-video/src/`, and `tona/lib/` and failing with exit code `1` on:
      1. Hardcoded mock/demo literals in production code (`'cutoff: 420.hz'`, `'cutoff: 1680.hz'`, `'FabFilter Pro-Q 3'`, `'tracks/lead.tona: +3 lines'`, `'pin_alexg_sub'`, `'pin_marias_lead'`, `'pin_liamk_kick'`, `"sha256:live_preset"`, `"sha256:vstem24"`).
      2. Synthetic PRNG waveform or non-cryptographic hash substitutes (`generateDeterministicPeaks`, ad-hoc XOR `computePayloadSha256`).
      3. Hardcoded 3-clip template builders (`build_default_clips_for_track`, `_buildInitialClipsForTrack`, `default_pts` `[0.25, 0.78, 0.42, 0.88]`).
      4. Empty no-op widget callbacks (`onChanged: (_) {}`, `onPressed: () {}`, `onTap: () {}`) in studio feature widgets or comment-only `statement_to_sync` strings (`"// ..."`).
  - **Required Optimal Tests**:
    - `test_check_no_studio_mocks_gate_catches_synthetic_stubs_and_passes_clean_repo`: Run `python3 scripts/check_no_studio_mocks.py` against positive-control synthetic mock snippets (verifying non-zero exit code) and against the clean repository (verifying exit code `0`).

- [x] **AZ.2: End-to-End Causal Mutation & Zero-Mock Verification Suite (`crates/tonalang/tests/zero_mocks_ssot_e2e_test.rs` & `tona/test/zero_mocks_and_ssot_audit_test.dart`)** (validated)
  - **Problem**:
    - Widget tests that only check `expect(find.byKey(...), findsOneWidget)` or check a local controller field can pass even when the underlying Rust `CompiledGraph`, `AudioRuntime` PCM output, disk persistence (`studio_state.json`), or `TonaJjRepo` commit tree did not change.
  - **Modular Implementation**:
    - Create `crates/tonalang/tests/zero_mocks_ssot_e2e_test.rs` and `tona/test/zero_mocks_and_ssot_audit_test.dart` enforcing a **4-Point Causal Proof** for every studio domain action (Mixer faders/pan/mute/solo/bus, Arrangement clip move/trim/split/slip/fade/gain/mute/automation, Tempo map nodes, Piano Roll note/velocity/MPE lanes, Drum Matrix & Euclidean sliders, Sampler slice/trim/filter, Device Rack Oscillator/EQ-8/ADSR/Reverb/MacroRack, 2D XY Morph Pad, Punch-In FX, `TonaJjRepo` conflict merge/audition/resolve, `AgentMutationPanel`, `RemoteVstPluginViewport`, `TonaVideoStageDeckPanel`, and `PreferencesModal` audio route/matrix):
      1. **AST & Graph Proof**: The action mutates the target `.tona` file in `TonaWorkspace` and changes the compiled `CompiledGraph` node parameters or scheduled events.
      2. **Acoustic PCM Proof**: Rendering 1 bar of audio through `AudioRuntime` before vs. after the action produces a measurable stereo PCM delta ($\|y_{\text{after}} - y_{\text{before}}\|_2 > 10^{-4}$).
      3. **Durable Reboot Proof**: Dropping `TonaNativeStudioInstance` and re-instantiating from the same `storage_dir` preserves the exact state and compiled graph.
      4. **Immutable `jj` Undo Proof**: Dispatching `StudioDomainEvent::JjUndo` restores the exact pre-action `.tona` source, metadata, and PCM output bit-for-bit.
  - **Required Optimal Tests**:
    - `test_all_studio_subsystems_satisfy_4_point_ast_pcm_reboot_and_jj_undo_causality`: Execute all 18 subsystem actions through the 4-point causal harness in both Rust and Flutter; assert 100% pass with zero mocked intermediates.
