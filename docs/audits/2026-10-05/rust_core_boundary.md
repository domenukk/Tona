# Tona audit: Rust core boundary, sync architecture, offline (2026-10-05)

Read-only audit. Nothing in the repo was changed. Paths are repo-relative.
Short names: `ctrl` = `tona/lib/src/core/bridge/tona_studio_controller.dart`;
`*_part` = the `part` files next to it; `lib/` = `tona/lib/`.

The user's later decisions are built into this report:

- (1) the same Rust `audio_engine` runs everywhere: `cpal` on native, wasm in an AudioWorklet on web, with no JS engine;
- (2) live play and the clip launcher live in a separate **Perform** view, never inside the arrangement view.

## TL;DR

1. **About 8,400 lines of Dart (plus 1,060 lines of JS) are business logic** that belongs in Rust:
   - regex rewriting of `.tona` source (`_appendOrReplaceStatementInScript`, 40+ call sites);
   - clip, track and sampler derivation from source and lens;
   - collab protocol handling, a fake jj, undo hooks, deep-link semantics, telemetry simulation, a JS step sequencer, and role guards.

   About 40% of it **duplicates code that already exists in Rust**: clip derivation, pipe-chain reorder, deep links, jj change IDs, fork/remix, scales, punch-in bake args, the starter script and mutate-style.

2. **The boundary is a stringly-typed JSON RPC with full-state responses.**
   - Every mutation returns `DocumentUpdated{code, lens, telemetry, studio_state}`.
   - **Measured on the running `tona-server` (:3000): one `get_lens` response is 71,990,232 bytes.** Of that, `studio_state.latest_sync_bundle` (every jj commit with its full tree) is 71.6 MB, and the lens is 148 KB.
   - The same snapshot is built for every mutation, and `studio_state.json` on disk is 72 MB (`.tmp/tona_studio_workspace/studio_state.json`).
   - Web has a 3.5 s HTTP timeout. Native runs a synchronous FFI call on the UI isolate.
3. **The Rust core can run in the browser.**
   - `tonalang` (lexer, parser, evaluator, compiler, lens, formatter, runtime, workspace and the embedded `TonaJjRepo`) **builds for `wasm32-unknown-unknown` with `std,all_modules` after 4 small fixes**. I verified this on a scratch copy in `/tmp`: `Finished`. `tonband_wasm` builds too.
   - Today **both fail at HEAD**, because `tonalang/std` turns on `audio_engine/vst3`. So `tonband_wasm` (the worklet crate) is currently broken.
   - The studio-instance logic (`ffi_studio_*`, `ffi_clip_derivation`, `collab/*`) sits behind the `server` feature (tokio, tiny_http, tungstenite, agy-bridge), so it can't go to wasm until it is extracted into a server-free crate.
   - jj is an **in-process, alloc-only model** (`workspace/jj_vcs.rs`). It is not jj-lib or the jj CLI, so it runs in wasm.
4. **Target:** one `tona_studio_core` crate, hosted in-process on every client and on the server.
   - Native: a core thread plus `NativeCallable.listener` push.
   - Web: wasm in a dedicated Web Worker, with OPFS sync handles for persistence.
   - Server: the same core inside a per-session actor.
   - Typed `ClientMsg`/`CoreEvent` go over one wire format, with Dart types generated from Rust (serde + schemars JSON Schema + an in-repo generator).
   - The UI gets versioned per-slice deltas. Sync is Replicache/Figma-style speculative replay of pending intents on top of server-confirmed state, with outbox persistence for offline.
   - Dart is reduced to a generated client store, view geometry, gesture previews and focus/shortcut dispatch.

---

## 1. Inventory of business logic in Dart

Legend for **Class**:

- **RW**: rewrites source text.
- **DER**: derives musical state from source or lens.
- **COL**: collab protocol or peer state.
- **JJ**: version history.
- **UNDO**: undo/redo.
- **CLIP**: clip/timeline semantics.
- **MUS**: musical logic.
- **SCHED**: audio scheduling.
- **PERS**: persistence.
- **PREF**: preferences or keymap.
- **ROLE**: validation or role guards.
- **TEL**: telemetry simulation.
- **DEF**: hard-coded defaults.

**Dup** = a Rust equivalent already exists.

### 1.1 `ctrl` (1,150 LOC)

| Lines                            | LOC | Class     | What it does                                                                                                                                                                                                                                  | Target in Rust                                                                         | Dup?                                                              |
| -------------------------------- | --- | --------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- | ----------------------------------------------------------------- |
| 33-37, collab_part 980-993       | 19  | JJ        | `computeJjChangeId`: SHA-256 of `tona_jj_change_id:N`, mapped to k..z                                                                                                                                                                         | `workspace/jj_vcs.rs:30-41` `JjChangeId::from_seed`                                    | **Yes, byte-identical algorithm**                                 |
| 41-46, 117-118, 157-172, 195-197 | 35  | DEF       | Default track files; session hash `live8f4a2c1e`; device knob defaults (drive 0.25, res 0.40, ADSR, EQ, `#saw`, reverb 2.8 s); jj id `kpqxywon`; tempo node 128 BPM                                                                           | Core state, read from the AST through `DeviceLens`                                     | Partly (`collab::DEFAULT_INITIAL_SCRIPT`, `INITIAL_JJ_CHANGE_ID`) |
| 302-408                          | 107 | PERS      | Boot orchestration: restore policy (`persistedRev > 1`), reset to starter, catalog, collab join, completions, workspace lens; WS only if `backendMode != localOfflineOnly`                                                                    | `StudioCore::open(project_id)`                                                         | No                                                                |
| 411-438, 686-834                 | 175 | SCHED     | Transport (play, stop, seek, jump, morph, punch-in): stopwatch beat anchor; `_webAudio.*` and FFI and WS all sent by hand                                                                                                                     | Engine transport (`runtime/`) plus a core `Transport` intent and the ephemeral channel | Partly (`runtime::seek_to_beat_warm`, `jump`, `morph`)            |
| 494-504, 610-629                 | 31  | MUS/ROLE  | Clamps (intensity 0.05..1); routes by param name (`contains('cutoff')` sets the single global JS filter; resonance ×10)                                                                                                                       | `ParamSpec` ranges and tapers (`audio_engine::module_registry`) plus a param fast path | Yes (registry specs)                                              |
| 508-520                          | 13  | DER       | Cursor line computed from **UTF-16 code units**, sent as `cursor_byte`                                                                                                                                                                        | Rope with UTF-16↔byte mapping in core                                                 | Bug: offsets are wrong for non-ASCII                              |
| 522-540                          | 19  | COL       | Cursor presence sent to both FFI collab and WS by hand                                                                                                                                                                                        | Core presence (ephemeral)                                                              | Yes (`collab/presence.rs`)                                        |
| 546-556                          | 11  | ROLE      | `_guardAstWriteRole`: client-side role check, downgrades sync mode                                                                                                                                                                            | Server-enforced `handle_role_checked_client_message` (`collab/mod.rs:717-750`)         | Yes (exists, unused on WS)                                        |
| 559-590                          | 32  | DER       | `loadScript`: multi-file bookkeeping, pin heuristics (`contains('@pin')`), tempo heuristic (`contains('tempo')`), clearing the clip cache                                                                                                     | Core workspace plus lenses                                                             | Partly                                                            |
| 651-680                          | 30  | RW        | `applyCompletionItem`: word-boundary regex, inserts `label: `, then whole-document `loadScript`                                                                                                                                               | `completion::apply_completion(source, cursor, item)` returning a text op               | No (completion items exist, apply doesn't)                        |
| 841-921                          | 81  | TEL/SCHED | `stepAudioAndCaptureTelemetry`: loop length from sections (default 16), audio-clock or stopwatch beat, `simulateNextTick`, `timing_sync` every 256 ticks; **`notifyListeners()` at 60 Hz on the whole controller** (916)                      | Engine clock and telemetry ring; no core involvement per frame                         | Yes (`RuntimeTelemetryFrame` in `runtime/`)                       |
| 936-953                          | 18  | COL       | `_dispatchCommand`: sync FFI or fire-and-forget HTTP; raw WS send                                                                                                                                                                             | Generated client transport                                                             | —                                                                 |
| 955-1114                         | 160 | COL/DER   | `_applyBridgeResponse`: parses status strings; re-extracts sampler chops and video stage **from source with regex**; synthesises a fake revision history (full-document span); sends **malformed whole-document `surgical_edit`** (1024-1034) | Generated `CoreEvent` plus a slice store                                               | —                                                                 |

### 1.2 `tona_studio_collab_tracks_part.dart` (994 LOC)

| Lines   | LOC | Class    | What it does                                                                                                                                                                                                    | Target                                                                                   | Dup?                                                                                            |
| ------- | --- | -------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| 11-105  | 95  | COL/DEF  | `syncTelemetry`: fake Link telemetry (`pingMs: 8`, quantum 4, `LinkSyncTelemetry.initial` demo peers); cue-bus routing rules                                                                                    | Core `TransportSlice` and `PresenceSlice`; delete the fakes                              | —                                                                                               |
| 112-188 | 77  | RW/CLIP  | Builds `.clip(at:..,take:..,xfade:)`, split/slip/fade/envelope, `MacroRack {mode}` statements                                                                                                                   | `StudioIntent::{SplitClips, SetClipProps, …}` lowered in Rust                            | Partly (`lens/workspace.rs:568-720`)                                                            |
| 190-245 | 56  | **RW**   | `_statementReplacementKey` + **`_appendOrReplaceStatementInScript`**: line-prefix matching, last-wins replace or append, `_revision++`, whole-document `loadScript`                                             | Deleted. Every caller becomes an intent                                                  | No (Rust has a similar `starts_with` routine at `ffi_studio_state.rs:~620-647`, also to delete) |
| 277-286 | 10  | RW       | `updateVideoOutStage` → `TonaVideoStageState.syncIntoScript`                                                                                                                                                    | Frozen feature: delete                                                                   | —                                                                                               |
| 318-355 | 38  | MUS/RW   | XY pad: `120·130^x` Hz, `0.5+12y` Q; on release, bakes `morph_xy(cutoff: (200+7800x).hz…)` with a **different mapping**; `?? 'lead'`                                                                            | Perform view: engine param fast path plus `BakeGesture` intent, mapping from `ParamSpec` | No                                                                                              |
| 361-433 | 73  | COL      | Create/join, WS connect, `join`, snapshot, restore sent twice (FFI and WS)                                                                                                                                      | Core sync engine (`SyncTransport`)                                                       | Yes (`collab/*`)                                                                                |
| 444-458 | 15  | —        | Agent call                                                                                                                                                                                                      | Core agent session (native/server)                                                       | Yes                                                                                             |
| 467-491 | 25  | COL      | `_syncLocalAudioRuntimeFromRemoteSource`: FFI `load_script`, keeps the old lens when the new one is empty                                                                                                       | Core applies remote ops → engine swap                                                    | —                                                                                               |
| 493-726 | 234 | COL      | `_handleCollabEvent`: overwrites source/lens on `edit_applied`, computes the remote-edit highlight, peer lookup, wall-clock latency compensation (`now - serverTs`), 0.05-beat hard seek, fake snapshot history | Core sync engine plus clock sync (`runtime::clock_sync`)                                 | Partly                                                                                          |
| 733-752 | 20  | COL      | `slider_slidie` and `timing_sync` messages                                                                                                                                                                      | Ephemeral channel (core)                                                                 | Yes                                                                                             |
| 761-779 | 19  | DER      | Track files found by regex on `import/use "…vs"`                                                                                                                                                                | `TonaWorkspace` / `lens/workspace.rs`                                                    | **Yes**                                                                                         |
| 786-840 | 55  | DER/DEF  | `spawnTrackFile`: stem regex `^\d+_`, default mix strip (sends −12/−18, fake peaks 0.42/0.40), colour `#8E7CC3`                                                                                                 | `AddTrack` intent                                                                        | Partly (`SpawnTrackFile` event)                                                                 |
| 914-976 | 63  | ROLE/DEF | Comment pins: role check, `?? 'sub'`, +4 beats, bar=beat/4+1; client-side role picker                                                                                                                           | Core `AddCommentPin` intent; server roles                                                | Yes (`collab/comments.rs`)                                                                      |

### 1.3 `tona_studio_deeplink_jj_part.dart` (879 LOC)

| Lines         | LOC | Class    | What it does                                                                                                                                                                    | Target                                                       | Dup?                                                                     |
| ------------- | --- | -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------ | ------------------------------------------------------------------------ |
| 62-68, 94-119 | 33  | DER      | Per-file buffers; maps the active file to a `tracks/<stem>` payload; resends **all** track sources on every edit                                                                | Core workspace `TextEdit{file}`                              | Yes (`TonaWorkspace`)                                                    |
| 80-91         | 12  | DER      | `_resolvedScriptBpm`: BPM read by regex on source                                                                                                                               | `lens.bpm`                                                   | **Yes**                                                                  |
| 122-134       | 13  | UNDO     | Undo = `jj_undo` / `jj_restore_op` (global, coarse); clears the Dart clip cache                                                                                                 | Per-user intent undo stack in core                           | No (only jj op restore)                                                  |
| 142-208       | 67  | JJ       | **Dart-side fake jj**: computes change IDs, keeps full-source snapshots in memory, checks out by prefix, then `loadScript`                                                      | `VersionStore` in core                                       | **Yes** (`jj_vcs.rs:201-330`)                                            |
| 212-320       | 109 | DER      | Deep link build/apply: bar/beat/time conversion, fuzzy track-file matching, fork on `mode=fork`, seek                                                                           | `workspace/deep_link.rs` plus a core `ApplyDeepLink` intent  | **Yes** (`deep_link.rs:120-256`, and `StudioDomainEvent::ApplyDeepLink`) |
| 324-354       | 29  | JJ       | Fork/remix proposal (ids, counts, `diffLineCount = lines`)                                                                                                                      | `jj_vcs.rs:461-482` `fork_project` / `create_remix_proposal` | **Yes**                                                                  |
| 358-397       | 40  | MUS/RW   | Retro MIDI capture: IOI→BPM estimate, token building, `${target}.play([...])` (`?? 'lead'`)                                                                                     | Core `CaptureMidi` intent (MIDI events buffered in core)     | No                                                                       |
| 400-458       | 59  | JJ/RW    | Conflict register/audition/resolve: appends the chosen expression with regex; sends unknown `resolve_musical_conflict`                                                          | `JjMerge` resolve (`jj_vcs.rs:428`)                          | **Yes**                                                                  |
| 461-496       | 36  | MUS      | `previewStyleMutation`: euclid hits `3+5d`, chord by tension, swing `50+22s`; sends unknown `preview_style_mutation`                                                            | `AgentBootstrapper::mutate_track_style` (`MutateTrackStyle`) | **Yes**                                                                  |
| 514-596       | 83  | —        | Test tone / exports under **wrong command names**                                                                                                                               | Core commands                                                | Yes (renamed)                                                            |
| 598-692       | 95  | DER      | `_syncFromRustStudioState`: conflict defaults (`'lead'`, `'cutoff'`), track-file merge with Dart defaults, mix overrides                                                        | Generated slices                                             | —                                                                        |
| 696-878       | 183 | DER/CLIP | `_syncTimelineAndMetadataFromRust`: bars→beats `×4`, **clamps 0..32 beats**, curve-name fuzzy match, tempo-map heuristics (`contains('tempo_ramp')`), pin visibility heuristics | Rust `ArrangementSlice` in beats, no clamps                  | —                                                                        |

### 1.4 `tona_studio_arrangement_part.dart` (963 LOC)

| Lines   | LOC | Class       | What it does                                                                                                                                                                                                   | Target                                                        | Dup?                                                      |
| ------- | --- | ----------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------- | --------------------------------------------------------- | --------------------- | ---------------------------------------------------------------------------- |
| 1-148   | 148 | CLIP        | `ArrangementClipBlock` model plus `nextShape` cycle semantics                                                                                                                                                  | Generated `Clip` type                                         | —                                                         |
| 156-350 | 195 | ROLE/MUS    | Piano-roll, drum, section and FX commands with **Dart validation ranges** (vel 0.05..1, dur 0.25..16, hits 0..32, section 1..256); JS audition on every edit                                                   | Intents, with validation in Rust                              | Commands exist in Rust                                    |
| 374-408 | 35  | CLIP        | Tempo node upsert: clamps beat 0..32 and BPM 60..220, keeps a local map                                                                                                                                        | `UpsertTempoNode` intent                                      | Yes (event exists)                                        |
| 451-463 | 13  | RW/DEF      | "@Agent Apply" appends a hard-coded `${track}_agent_eq = Filter(peaking 250 Hz)`                                                                                                                               | Real agent turn                                               | —                                                         |
| 483-533 | 51  | CLIP/RW     | Automation curve shape; writes `.automate(...)` **on web only**, plus an event                                                                                                                                 | `SetClipProps`                                                | Yes (event)                                               |
| 537-812 | 276 | **CLIP/RW** | Split, resize, trim, slip, duplicate, automation points: semantic math (min 1 beat, `_L/_R/_dupN` IDs, 0..32 clamps, `num.clamp` crash at 556/675), **double write** (Dart `.clip()` on web plus a Rust event) | `MoveClips/ResizeClip/SplitClips/DuplicateClips/SetClipProps` | Partly (`ffi_studio_events.rs`)                           |
| 814-933 | 120 | **DER**     | `_deriveClipsFromScriptAndLens`: name heuristics (`contains('kick'                                                                                                                                             | 'drum'                                                        | …)`), one clip per section, regex `.clip(...)` args parse | Rust arrangement lens | **Yes** (`ffi_clip_derivation.rs:312` `extract_clips_from_source_for_track`) |
| 935-963 | 29  | DER         | Workspace response merge                                                                                                                                                                                       | Generated slices                                              | —                                                         |

### 1.5 `tona_studio_interactive_curves_part.dart` (736 LOC)

| Lines   | LOC  | Class   | What it does                                                                                                                                             | Target                                                     | Dup?                          |
| ------- | ---- | ------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------- | ----------------------------- |
| 13-373  | ~360 | CLIP/RW | Move, snap, fades, tension/gain, mute, gain dB, automation add/remove: each mutates the Dart cache, builds `.clip_*` statements, and dispatches an event | Arrangement intents                                        | Partly (events exist)         |
| 375-415 | 40   | CLIP    | Tempo node edit: BPM step, cycles time signature from a hard-coded list                                                                                  | `UpsertTempoNode`                                          | Yes                           |
| 417-583 | ~165 | MUS/RW  | ADSR, EQ, wavetable, reverb: normalised↔ms/dB maps, handle constraints, `_webAudio.setSynthParams`, statement writes                                    | `DeviceLens` + `SetParam` (taper from registry)            | Partly (registry specs)       |
| 584-627 | 44   | RW/DEF  | Root and scale changed by **regex replace** on source; **hard-coded scale list** `['minor','dorian','phrygian','lydian','major']`                        | `SetKey{root, scale}` intent; `lens::get_supported_scales` | **Yes** (`lens/values.rs:47`) |
| 629-706 | 78   | MUS     | Piano-roll lane → param mapping: Cutoff `120·100^v`, Pan to the track mixer, **MPE/Pan/Cutoff overwrite velocity**                                       | `SetStepProps{lane}` intent                                | No                            |
| 708-736 | 29   | RW      | Conflict keep A/B via append                                                                                                                             | `ResolveMergeConflict`                                     | Yes                           |

### 1.6 `tona_studio_sampler_part.dart` (1,073 LOC)

| Lines     | LOC  | Class     | What it does                                                                                                                                                      | Target                                                   | Dup?                                          |
| --------- | ---- | --------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------- | --------------------------------------------- |
| 40-208    | ~170 | DER       | Known-sample check; waveform-peak cache; unpacks the pyramid response                                                                                             | Core `SampleSlice`; engine pyramid                       | Yes (`GetMipmapWaveformPyramid`)              |
| 210-397   | ~190 | RW        | Spawn sampler, upload, chop steps, preset patterns, filter params, all via the `SampleChopLens` static rewriters; **`amen_chop` auto-insert**                     | Sampler intents lowered in Rust                          | Partly (`lens/drums.rs` slice steps)          |
| 421-444   | 24   | PREF/PERS | `updatePreferences`: theme applied; 4 fields saved to **project** scope (`save_preferences` → jj `project_meta.json`)                                             | Core `Settings{device,user}`                             | —                                             |
| 481-520   | 40   | DER       | `selectTrackByIndex`: index→file/instrument mapping                                                                                                               | `TrackSlice` IDs                                         | —                                             |
| 521-655   | ~135 | DER/RW    | Cutoff lens lookup (first match in the **whole document**), drive/res/reverb writes with wrong targets (`chorus.set(mix:)` fallback)                              | `DeviceLens` + `SetParam{device,param}`                  | —                                             |
| 657-709   | 53   | MUS       | Style-mutation sliders → commit                                                                                                                                   | `MutateTrackStyle`                                       | **Yes**                                       |
| 737-763   | 27   | RW        | `quantize(grid: 1/16)`, `.reverse()` appends (`?? 'amen_chop'`)                                                                                                   | Intents                                                  | —                                             |
| 779-835   | 57   | RW        | Slide note, chord stamp, device reorder through **widget static helpers**                                                                                         | Intents                                                  | **Yes** for reorder (`lens/workspace.rs:217`) |
| 845-940   | 95   | DER/DEF   | `arrangementTrackStrips`: tracks derived from `lens.instruments`; **fallback `['kick','sub','lead','hat']`**; fake meter split `peak·(0.92-0.12i)`; default sends | `TrackSlice` (Rust `StudioTrackMixState` already exists) | **Yes**                                       |
| 942-977   | 36   | SCHED     | Clip windows and mix state pushed into the JS sequencer                                                                                                           | Engine                                                   | —                                             |
| 979-1055  | 77   | ROLE      | Mixer setters with clamps (−48..6, −60..6)                                                                                                                        | `SetMixer`                                               | Yes (`SetTrackMix`)                           |
| 1056-1073 | 18   | RW        | Bypass via an appended `${id}.bypass(b)`                                                                                                                          | `SetBypass`                                              | —                                             |

### 1.7 Models, input, web audio, feature widgets

| File:lines                                                                                 | LOC   | Class         | What it does                                                                                                                                                         | Target                                                                            | Dup?                                  |
| ------------------------------------------------------------------------------------------ | ----- | ------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------- | ------------------------------------- |
| `core/models/sample_chop_models.dart:378-606`                                              | ~230  | **DER**       | `SampleChopLens.extractFromScript`: 26 regexes parse `Sampler`/`.chop`/filters/comments/sections from source                                                         | New `lens::sampler` (`SamplerLens`)                                               | Partly (`lens/drums.rs` slice steps)  |
| `sample_chop_models.dart:607-773`                                                          | ~165  | **RW**        | `spawnSampleInScript`, `updateSampleStepInScript`, `replaceSamplePatternStepsInScript`, `updateSampleParametersInScript`                                             | Sampler intents                                                                   | No                                    |
| `sample_chop_models.dart:109-222`                                                          | ~110  | MUS           | `SampleChopPresetPattern.buildSteps` (pattern generators)                                                                                                            | `theory`/`lens::sampler`                                                          | No                                    |
| `core/models/studio_collab_models.dart:387-463`                                            | 77    | MUS           | `activeRowPitches`: 12-row register windowing around the sequence                                                                                                    | `lens/piano_roll.rs` (`compute_piano_roll_pitch_rows`)                            | Partly                                |
| `studio_collab_models.dart:649-929`                                                        | ~280  | **TEL**       | `simulateNextTick` and helpers: fake spectrum from drum "fundamentals" by name, section detection                                                                    | Delete (engine telemetry)                                                         | **Yes** (`RuntimeTelemetryFrame`)     |
| `core/models/studio_models.dart:181-308`                                                   | ~128  | MUS/RW        | `PunchInFxKind.bakeMethod/defaultBakeArgs` (Tona snippets at 219-267); `DrumStepState.nextCycleState` 117-133                                                        | `runtime::PunchInFxKind` / `lens::DrumStepState`                                  | **Yes**                               |
| `core/models/studio_preferences_models.dart:493-543, 567, 803`                             | ~70   | PREF/ROLE/DEF | Backend-mode default `localOfflineOnly`; `SessionRole.privilegeLevel/canWriteAst`; `/v1/models` JSON parse                                                           | Core `Settings` + server roles                                                    | **Yes** (`collab` `SessionRole`)      |
| `studio_preferences_models.dart` (rest)                                                    | ~800  | PREF          | 46 fields, `copyWith`/`toJson` by hand                                                                                                                               | Generated settings types                                                          | —                                     |
| `core/models/studio_bridge_events.dart`                                                    | 495   | COL           | Hand-written parse of 10 of 16 `CollabServerEvent`s; defaults (`'default00001'`)                                                                                     | Generated                                                                         | —                                     |
| `core/input/keymap_controller.dart:55-138`                                                 | 84    | PREF          | Chord→action tables per profile, hard-coded                                                                                                                          | Keymap profile data in core `Settings`; Dart keeps `Shortcuts`/`Actions` dispatch | No                                    |
| `core/input/viewport_zoom_controller.dart:25-100`                                          | 75    | MUS           | `MidiCcPickupRouter` (soft takeover)                                                                                                                                 | Core MIDI input                                                                   | No                                    |
| `core/bridge/web_audio/web_audio_driver.dart:120-658`                                      | ~540  | **SCHED**     | `WebAudioStepSequencer`: `buildLookaheadScheduleJson` (lens-only schedule), drum-voice and waveform name heuristics, mix and solo resolution, clip windows, audition | Delete (Rust engine in worklet)                                                   | **Yes** (`runtime/` step scheduler)   |
| `web_audio/web_audio_driver_web.dart`                                                      | 297   | SCHED         | JS interop to `tona_audio.js`                                                                                                                                        | A thin interop for the worker and worklet (~120 LOC)                              | —                                     |
| `web/tona_audio.js`                                                                        | 1,060 | SCHED         | JS oscillator engine plus a Worker lookahead                                                                                                                         | Delete (M1.3)                                                                     | Yes (`audio_engine`)                  |
| `features/sequencer/piano_roll_and_drums_panel.dart:43-130, 871-930`                       | ~150  | MUS/RW        | Chord tables (`m9`, `maj7`…), slide token, `patchSequenceStepInSource`, pitch-class helpers                                                                          | `theory` + piano-roll intents                                                     | Partly (`lens/piano_roll.rs:800-968`) |
| `features/studio/docking_layout_engine.dart:192-244`                                       | 53    | RW            | `rewritePipeChainOrder`                                                                                                                                              | `lens/workspace.rs:217` `reorder_device_in_pipe_chain`                            | **Yes**                               |
| `features/arranger/sample_timeline_clip_view.dart:164-265`                                 | ~100  | CLIP/RW       | Split clip, release ramp, `formatClipTonaStatement`, `formatAutomationEnvelopeStatement`                                                                             | `lens/workspace.rs:568-720`                                                       | **Yes**                               |
| `features/visualizers_and_collab/visualizers_and_collab_panel.dart:139-266`                | ~128  | RW/DER        | `TonaVideoStageState.syncIntoScript/parseFromScript`                                                                                                                 | Frozen: delete                                                                    | —                                     |
| `features/studio/web_embed_player_card.dart:67-278`                                        | ~210  | DER           | `TonaDeepLink` parse, format, `resolveTargetBeat`                                                                                                                    | `workspace/deep_link.rs`                                                          | **Yes**                               |
| `features/bootstrap/agent_mutation_panel.dart:7-96`                                        | ~90   | MUS           | `StyleMutationDimension` defaults                                                                                                                                    | `agent_bootstrap::StyleMutation`                                                  | **Yes**                               |
| `features/studio/mobile_pad_performance_view.dart:94-115`                                  | ~20   | MUS           | Note-repeat beat offsets                                                                                                                                             | Perform-view engine feature                                                       | No                                    |
| `features/arranger/session_clip_matrix_view.dart:25-32`                                    | ~10   | MUS           | `LaunchQuantizeDivision` constants                                                                                                                                   | Perform-view core types                                                           | No                                    |
| `core/widgets/tactile_rotary_knob.dart:60`, `features/editor/in_code_scrubber.dart:28-198` | ~80   | MUS           | Unit parse and format tables (`hz`, `ms`, `db`, …)                                                                                                                   | `ParamSpec{unit,taper}` + `format_param` in Rust                                  | Partly (`lens/values.rs` units)       |
| `core/constants/app_constants.dart:~100-130`                                               | ~30   | DEF           | `defaultStarterScript`                                                                                                                                               | `collab::DEFAULT_INITIAL_SCRIPT`                                                  | **Yes**                               |

### 1.8 Persistence written by Dart

- **None.** Dart has no `SharedPreferences`, `localStorage` or IndexedDB, and `pubspec.yaml` has no storage plugin. All persistence happens in Rust:
  - native FFI storage dir (`tona_native_executor_io.dart:120-165`), default `${systemTemp}/…`;
  - web goes to the server's global `.tmp/tona_studio_workspace`.
- So **web has no local persistence at all**, and preferences are never restored.

### 1.9 Totals (approximate)

| Area                | Business-logic LOC | Of which duplicates Rust |
| ------------------- | ------------------ | ------------------------ |
| `ctrl`              | ~710               | ~250                     |
| collab part         | ~790               | ~280                     |
| deeplink/jj part    | ~760               | ~420                     |
| arrangement part    | ~850               | ~350                     |
| curves part         | ~715               | ~150                     |
| sampler part        | ~990               | ~330                     |
| models (5 files)    | ~1,590             | ~600                     |
| input               | ~160               | 0                        |
| web_audio Dart      | ~840               | ~540                     |
| feature widgets     | ~990               | ~560                     |
| **Dart total**      | **≈ 8,400**        | **≈ 3,500 (≈ 42%)**      |
| `web/tona_audio.js` | 1,060              | 1,060 (engine)           |

UI-only state (toggles, selection, panel visibility) is excluded. That part legitimately stays in Dart.

---

## 2. The current Dart↔Rust boundary

### 2.1 Transports

| Path       | Mechanism                                                                                                                                                                                                  | Evidence                                                                                                          |
| ---------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| Native     | `tona_studio_execute_command_json(handle, *c_char) -> *c_char`, a **synchronous call on the UI isolate**; one `Mutex<StudioInnerState>`                                                                    | `crates/tonalang/src/ffi.rs:821`, `:408-410`; `tona_native_executor_io.dart:72-90`; `tona_rust_bridge.dart:67-75` |
| Web edits  | `POST /api/vibe/command` → **one global `TonaNativeStudioInstance`** for all browsers, thread per request; Dart timeout 3.5 s                                                                              | `crates/tonalang/src/bin/tona_server.rs:177-190, 600-622`; `tona_rust_bridge.dart:78-100`                         |
| Web collab | `WS /ws/session/<hash>`, a separate `CollabSessionManager` (not the one inside the studio instance)                                                                                                        | `collab/ws.rs:602-640`; `ffi.rs:426-428`                                                                          |
| Envelopes  | `StudioBridgeRequest` `#[serde(tag="cmd")]` (55 variants), `StudioBridgeResponse` `tag="status"` (15), `StudioDomainEvent` `tag="event_kind"` (33), `CollabClientMessage`/`CollabServerEvent` `tag="type"` | `ffi.rs:33-375`; `ffi_studio_state.rs:228-395`; `collab/types.rs:155-354`                                         |

### 2.2 What Dart sends (from `rg "'cmd': '…'"`; count of call sites in parentheses)

- **Commands (40 distinct):** `load_script`(5), `get_workspace_lens`(3), `get_touch_completions`(3), `collab_create_or_join`(3), `trigger_punch_in_fx`(2), `seek_to_beat_warm`(2), `get_module_catalog`(2), `get_mipmap_waveform_pyramid`(2), `dispatch_studio_event`(2), and these with one site each:
  - `update_piano_roll_step`, `append_piano_roll_step`, `transpose_sequence`, `audition_note`
  - `set_drum_step`, `set_drum_euclidean`
  - `reorder_sections`, `resize_section`, `duplicate_section`
  - `insert_effect`, `remove_effect`, `spawn_instrument`, `bake_punch_in_fx`
  - `step_audio_and_capture_telemetry`, `select_in_code_tag`, `scrub_in_code_value`
  - `run_co_producer_agent`, `morph_to_section`, `jump_to_section`
  - `load_workspace_files`, `get_studio_state`, `get_lens`, `format_script`
  - `collab_update_cursor`, `collab_restore_revision`, `collab_create_snapshot`
  - plus the 5 unknown commands below.
- **Domain events (22):** `add_comment_pin`, `cycle_clip_automation_curve`, `duplicate_arrangement_clip`, `jj_checkout_revision`, `jj_create_keyframe_snapshot`, `jj_fork_project`, `jj_restore_op`, `jj_undo`, `reset_project_to_starter`, `resolve_musical_conflict`, `save_preferences`, `set_clip_muted`, `set_comment_pin_resolved`, `set_track_mix`, `slip_arrangement_clip`, `spawn_track_file`, `split_arrangement_clip`, `trim_arrangement_clip`, `update_clip_automation_point`, `update_clip_fade`, `update_clip_gain_and_tension`, `upsert_tempo_node`.
- **WS messages (11):** `join`, `surgical_edit`, `update_cursor`, `live_seek`, `jump_to_section`, `morph_to_section`, `punch_in_fx`, `create_snapshot`, `restore_revision`, `slider_slidie`, `timing_sync`.

### 2.3 Mismatches

| #   | Dart sends or parses                                                                                                                                       | Rust has                                                                                                             | Effect                                                   | Evidence                                                     |
| --- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------- | ------------------------------------------------------------ |
| 1   | `preview_style_mutation`                                                                                                                                   | — (only `mutate_track_style`)                                                                                        | serde error                                              | deeplink_jj_part 484; `ffi.rs:225`                           |
| 2   | `play_test_tone{active,frequency_hz,level_db,driver,…}`                                                                                                    | `set_calibration_test_tone{enabled}`                                                                                 | error; UI shows success                                  | deeplink_jj_part 527-545; `ffi.rs:254`                       |
| 3   | `export_tona_bundle_v3`                                                                                                                                    | `export_seekable_tona_bundle_v3`                                                                                     | error; success banner                                    | deeplink_jj_part 551-563; `ffi.rs:248`                       |
| 4   | `export_ableton_als`, `export_midi_smf`                                                                                                                    | no variants in `StudioBridgeRequest`                                                                                 | error; success banner                                    | deeplink_jj_part 567-596                                     |
| 5   | event `resolve_musical_conflict{conflict_id,track_id,kept_side,expression}`                                                                                | `resolve_merge_conflict{file_path, chosen_side_index}`                                                               | error                                                    | deeplink_jj_part 448-454; `ffi_studio_state.rs:371-374`      |
| 6   | `jj_checkout_revision{change_id}`                                                                                                                          | `{target_rev}`                                                                                                       | error                                                    | deeplink_jj_part 201-204; `ffi_studio_state.rs:356-358`      |
| 7   | Dart conflict parse `conflict_id/side_a_label/side_a_expression/...` from `merge_conflicts`                                                                | Rust sends `active_conflicts[{file_path, base_source, side_a_source, side_b_source}]`                                | conflicts never shown                                    | deeplink_jj_part 619-640; `ffi_studio_state.rs:145-150, 202` |
| 8   | Agent `reply`                                                                                                                                              | The FFI `AgentReply.reply` exists, but the inner agent emits `text` (`agent_tools.rs` vs `ffi_workspace_ext.rs:476`) | reply always empty. This is a **Rust-internal** mismatch | `ffi.rs:318-325`                                             |
| 9   | WS `surgical_edit` with flat fields, `replacement`, whole document                                                                                         | `SurgicalEdit{op: SurgicalSpanEditOp{…replacement_text}}`                                                            | every WS edit rejected                                   | ctrl 1024-1034; `collab/types.rs:47-60,165`                  |
| 10  | Responses not handled by `_applyBridgeResponse`: `join_plan`, `timing_sync_result`, `tona_bundle_v3_exported`, `audio_route_status`, `remote_vst_snapshot` | —                                                                                                                    | silently dropped                                         | ctrl 955-1113                                                |
| 11  | Collab events not parsed: `multi_file_edit_applied`, `peer_touch_halo`, `comment_thread_updated`, `remote_vst_tick_bundle`, `permission_denied`            | —                                                                                                                    | `default:` branch                                        | `studio_bridge_events.dart:272-356`                          |
| 12  | Offsets: Dart UTF-16 code units are sent as `*_byte`                                                                                                       | Rust uses UTF-8 bytes                                                                                                | corrupt spans on non-ASCII                               | ctrl 508-520, 621-627                                        |

### 2.4 Response size (measured)

`curl POST :3000/api/vibe/command` against the running `tona-server` (pid 122226), read-only commands only:

| Command              | Bytes          | Time               |
| -------------------- | -------------- | ------------------ |
| `get_lens`           | **71,990,232** | 0.28 s (localhost) |
| `get_workspace_lens` | 333,371        | 0.03 s             |
| `get_module_catalog` | 382,201        | 0.15 s             |

Breakdown of `get_lens`:

- `code` 1.2 KB, `lens` 148 KB (`diagnostics` 86 KB, `semantic_tokens` 26 KB, `in_code_values` 14 KB), `telemetry` 2.7 KB;
- `studio_state` 71.6 MB: **`latest_sync_bundle` 71.58 MB** (all jj commits with full file trees), `metadata` 47 KB, `recent_events` 6 KB.

The same `snapshot_document_and_studio_response` is returned by **every mutation**: `apply_new_source_and_persist` → `ffi_studio_state.rs:647-700` and `build_studio_state_snapshot` → `:544` `latest_sync_bundle: Some(build_sync_bundle(state))`.

Every mutation also does the following:

- recompiles and runs `load_graph`, and renders 512 frames (`:666-673`);
- runs `sync_authoritative_source`, which broadcasts the full document;
- takes a jj snapshot of all files plus pretty-printed metadata JSON (`:556-578`);
- rewrites `studio_state.json`, which is **72 MB on disk**.

Results:

- **Web:** mutations very likely exceed the 3.5 s timeout once history grows.
- **Native:** JSON-encodes and decodes tens of MB on the UI isolate per knob tick.

---

## 3. Running the Rust core in the web client

### 3.1 Build results (`cargo check --lib --target wasm32-unknown-unknown -j 4`, separate `CARGO_TARGET_DIR` in /tmp)

| Configuration                                                                             | Result                                                                      | Blocker (file:line)                                                                                                                                                                                                                                                                                                                                                                                                              |
| ----------------------------------------------------------------------------------------- | --------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `-p tonalang --no-default-features` (no std)                                              | **34 errors**. The no_std path is broken                                    | `runtime/live_control.rs:16` (`master_bus` cfg), `parser/expressions.rs:589` (`format!` without alloc import), `completion/catalog.rs:5` (`String`), `runtime/mod.rs:77` (`AUDIO_CMD_ERROR_COUNT`), `evaluator/routing_graph.rs:381` (`std::`), `types/compact_ident.rs:255,262`, `visual_shader/transpiler/statements.rs:89`, plus 3 unused imports. **Not worth fixing:** the browser has std, so use `std` without native IO. |
| `-p tonalang --no-default-features --features std,all_modules` (what `tonband_wasm` uses) | **fails at HEAD**                                                           | `crates/audio_engine/src/modules/mod.rs:458-459`: `pub use vst3::Vst3Node` is gated only on `feature="vst3"`, but `mod vst3` (`:454`) is `not(wasm32)`. `tonalang/Cargo.toml` `std = [... "audio_engine/vst3" ...]` always enables it.                                                                                                                                                                                           |
| `-p tonband_wasm`                                                                         | **fails at HEAD** (same vst3 error). The worklet crate does not build today | same                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Scratch copy with probe patches (see 3.2)                                                 | **`Finished`** for `tonalang` (std,all_modules) and for `tonband_wasm`      | —                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `--features server`                                                                       | fails                                                                       | `getrandom 0.4.2` without `wasm_js` (via the server deps); tokio `rt-multi-thread`, tiny_http, tungstenite (std::net) and agy-bridge are inherently native-only                                                                                                                                                                                                                                                                  |

### 3.2 Remaining blockers after the vst3 fix (all small)

| #   | Fix                                                                                                                                                                                                                                                                                                                                    | Evidence                                                                                                                                                                                                                            |
| --- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| B1  | Add `not(target_arch="wasm32")` to the `Vst3Node` re-export, or move `audio_engine/vst3` out of `tonalang`'s `std` feature into a native-only feature                                                                                                                                                                                  | `audio_engine/src/modules/mod.rs:458`; `crates/tonalang/Cargo.toml` `[features] std`                                                                                                                                                |
| B2  | `plugin_host_common` is native-only (SHM, processes), but `tonalang` needs only the pure `resolve_plugin_param_name` (8 uses) and `resolve_plugin_path` (1 use). Split `plugin_host_common.rs:62-197` (descriptors, `to_snake_case`, `build_param_name_map`, `resolve_plugin_param_name`) into a wasm-safe `plugin_param_names` module | uses at `audio_engine_bridge.rs:290,495`, `audio_engine_bridge/wiring_and_params.rs:151,555`, `evaluator/methods/mod.rs:386,411`, `evaluator/statements.rs:294,346`, `evaluator/routing_graph.rs:430`; gate at `modules/mod.rs:504` |
| B3  | Unconditional `tona_video::VideoPreset` reference, while the dependency is `cfg(not(wasm32))`                                                                                                                                                                                                                                          | `evaluator/declarations_and_pipes.rs:863`                                                                                                                                                                                           |
| B4  | Dead code / unused imports on wasm (the lints are `deny`)                                                                                                                                                                                                                                                                              | `runtime/subsystems_and_video.rs:4`, `workspace/tona_bundle_v3.rs:26` (`DEFAULT_ZSTD_COMPRESSION_LEVEL`)                                                                                                                            |

I reproduced this with a scratch copy (`/tmp/tona_wasm_probe`, not in the repo). After B1-B4, `tonalang` and `tonband_wasm` check clean for wasm32.

### 3.3 What is available in wasm, and what isn't

| Component                                                                                                                                     | Module                                                                                                              | wasm today                                                 | Notes                                                                                                                                                                                                                                |
| --------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Lexer, parser, formatter, completion, lens (sections, routing, piano roll, drums, values, workspace lens) and the surgical lowering functions | `tonalang::{lexer,parser,formatter,completion,lens}`                                                                | ✅ after B1-B4                                             | `lens::*` already contains most intent lowerings (`lens/arrangement_and_fx.rs:807-1111`, `piano_roll.rs:800-968`, `drums.rs:750-840`, `workspace.rs:171-720`)                                                                        |
| Compiler, evaluator, `AudioRuntime`                                                                                                           | `tonalang::{evaluator,runtime}`, `audio_engine`                                                                     | ✅                                                         | `WasmAudioRuntime` (`crates/tonband_wasm/src/lib.rs:97-290`) exports `load_script`, `set_playing`, `seek_to_beat_warm`, `set_node_parameter`, `trigger_punch_in_fx`, `render_planar_block`, `capture_telemetry_frame`, `encode_flac` |
| Workspace + **embedded jj** (`TonaJjRepo`, `JjMerge`, fork, merge, op log)                                                                    | `tonalang::workspace::jj_vcs`                                                                                       | ✅                                                         | Alloc-only (`jj_vcs.rs:4-21`; sha2, serde); timestamps are passed in. **This is not jj:** there is no jj dependency in `Cargo.toml`                                                                                                  |
| Deep links, `.tona` bundle reader                                                                                                             | `workspace::{deep_link,tona_bundle_v3}`                                                                             | ✅ (zstd is native-only, `ruzstd` decode works on wasm)    | —                                                                                                                                                                                                                                    |
| Studio instance state machine, domain events, clip derivation, workspace ext, extended commands                                               | `ffi`, `ffi_studio_state`, `ffi_studio_events`, `ffi_clip_derivation`, `ffi_workspace_ext`, `ffi_extended_commands` | ❌ gated by `server` (`lib.rs` `#[cfg(feature="server")]`) | Also uses `std::fs` directly (`ffi_studio_state.rs:438-475`, `ffi_studio_events.rs`, `ffi_extended_commands.rs`)                                                                                                                     |
| Collab types, span OT DAG, presence, RBAC/offline, comments                                                                                   | `collab::*`                                                                                                         | ❌ gated by `server`                                       | Pure logic is mixed with tiny_http/tungstenite (`ws.rs`) and fs (`storage.rs`). `SystemTime::now()` (`collab/mod.rs`) **compiles on wasm32 but panics at runtime**                                                                   |
| Agent (agy-bridge, llm-tool, tokio)                                                                                                           | `agent_tools`, `prompts`                                                                                            | ❌ native/server only                                      | Web uses the server agent                                                                                                                                                                                                            |
| Real jj (jj-lib/gix) if adopted later                                                                                                         | —                                                                                                                   | ❌ (fs, threads)                                           | Native and server only                                                                                                                                                                                                               |

**Conclusion:** the core logic is wasm-ready. The work is structural:

- move the pure parts of `ffi_studio_*`, `ffi_clip_derivation`, `collab::{types,span_ot_dag,presence,rbac_and_offline,comments}` out of the `server` feature into a new IO-free crate;
- inject `Clock`, `ProjectStore` and `SyncTransport` instead of calling `std::fs`/`SystemTime`/sockets.

---

## 4. Target architecture

### 4.0 Crates

```
crates/tonalang            language + lenses + lowering + runtime + embedded jj   (wasm-clean, no IO)
crates/tona_studio_protocol   NEW: wire types only (StudioIntent, ClientMsg, CoreEvent, Slices, Deltas,
                              ServerMsg, Ephemeral). serde + schemars. No logic.
crates/tona_studio_core       NEW: StudioCore (state store, intent apply/lower, undo, slice diff,
                              sync engine, VersionStore, settings). Traits: ProjectStore, Clock,
                              SyncTransport, EngineSink. No std::fs/net/time. Compiles to wasm32.
crates/tona_studio_native     NEW cdylib: core thread + FFI (NativeCallable push), FsStore,
                              tungstenite WS transport, cpal engine host, optional agent.
crates/tona_studio_wasm       NEW: Web Worker host (wasm-bindgen), OpfsStore, web_sys::WebSocket
                              transport, MessagePort to the AudioWorklet.
crates/tonband_wasm        existing: AudioWorklet engine (WasmAudioRuntime)
tona-server (bin)             session actors running tona_studio_core + FsStore + VersionStore;
                              WS only; agent sessions; /api/vibe/command global instance removed
xtask gen-dart-protocol       NEW: schemars JSON Schema → Dart sealed classes + codecs + fixtures
```

```mermaid
flowchart LR
  subgraph Client["Every client (native: core thread / web: Web Worker)"]
    UI["Flutter UI (thin)"] -- "ClientMsg (Commit, Query, Subscribe, Ephemeral)" --> CORE["StudioCore (Rust)"]
    CORE -- "CoreEvent (SliceDelta, Ack, Rejected, Status)" --> UI
    CORE -- "graph swap / schedule" --> ENG["audio_engine (cpal thread / AudioWorklet)"]
    UI -- "ParamDrag (ephemeral, direct)" --> ENG
    ENG -- "telemetry ring" --> UI
    CORE <--> STORE["ProjectStore (fs / OPFS)"]
  end
  CORE <-- "WS: Commit/Ack/Ops + Ephemeral" --> SRV["tona-server session actor (same StudioCore, authoritative)"]
  SRV --> JJ["VersionStore (embedded jj now, jj-lib later)"]
```

### 4.1 (a) Typed protocol and codegen

The message shapes (one enum family, used on every transport):

```rust
// tona_studio_protocol
pub enum ClientMsg {
    Commit { client_seq: ClientSeq, intent: StudioIntent },          // durable, undoable
    Undo { client_seq: ClientSeq }, Redo { client_seq: ClientSeq },
    Query { request_id: RequestId, query: StudioQuery },             // completions, hover, pyramid…
    Subscribe { slices: SliceSet }, Unsubscribe { slices: SliceSet },
    Ephemeral(Ephemeral),                                            // presence, ParamDrag, transport
    Session(SessionCmd),                                             // open project, join/leave, share
}
pub enum CoreEvent {
    Snapshot { core_rev: CoreRev, slices: SliceSnapshot },           // on subscribe
    Delta { core_rev: CoreRev, caused_by: Option<ClientSeq>, deltas: Vec<SliceDelta> },
    Ack { client_seq: ClientSeq, core_rev: CoreRev },
    Rejected { client_seq: ClientSeq, reason: RejectReason },        // typed, shown as error
    QueryResult { request_id: RequestId, result: QueryResult },
    SyncStatus(SyncStatus),                                          // offline/online, pending count, server rev
    RemoteEphemeral(Ephemeral),
}
```

`StudioIntent` is the enum from concept §3.3. Intents address **stable semantic IDs** (`TrackId`, `DeviceId`, `ClipId` ULID, `ParamId`), never byte spans. The only span-based intent is `TextEdit { file, base_rev, ops }` from the code editor.

Codegen options compared:

| Option                                                                 | Rust-first SSOT                                                                                                                                          | Web                                                                                                                                                                      | Native                                | Server leg                                                   | Dart type quality                                                                                               | Verdict                                                                                                                                        |
| ---------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------- | ------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| flutter_rust_bridge v2                                                 | ✅                                                                                                                                                       | Needs a wasm threads build (nightly `-Zbuild-std` with atomics) and cross-origin isolation (COOP/COEP); runs Rust in its own worker pool; check the current FRB web docs | ✅ excellent (isolates, `StreamSink`) | ❌ no help: WS to the server still needs a serde wire format | ✅ sealed classes                                                                                               | RPC-per-call model; hard to host **one long-lived core actor in a dedicated worker with OPFS sync handles**; heavy toolchain. Not recommended. |
| protobuf (prost + `protoc_plugin`)                                     | ❌ `.proto` becomes the SSOT; Rust domain types either become prost types (weak enums, `Option` everywhere) or need a mapping layer that duplicates them | ✅                                                                                                                                                                       | ✅ (bytes over FFI)                   | ✅                                                           | OK (no sealed data enums; `oneof`)                                                                              | Good evolution story, but it violates "Rust is the SSOT" and adds a mapping layer.                                                             |
| `serde-reflection` + `serde-generate` (Dart backend, bincode)          | ✅                                                                                                                                                       | ✅                                                                                                                                                                       | ✅                                    | ✅                                                           | Medium (abstract classes; needs samples to trace enums)                                                         | Possible fallback.                                                                                                                             |
| **serde + `schemars` JSON Schema → in-repo `xtask gen-dart-protocol`** | ✅ (`schemars` is already an optional dependency)                                                                                                        | ✅ (strings or `ArrayBuffer` over `postMessage`)                                                                                                                         | ✅ (ptr+len)                          | ✅ same bytes on WS                                          | ✅ **we control it**: sealed classes for `#[serde(tag)]` enums, enhanced enums, `final` fields, `==`/`hashCode` | **Recommended**                                                                                                                                |

Why the recommended option:

- one wire format for FFI, `postMessage` and WS;
- Rust stays the only source of truth;
- the generated Dart follows the repo's strong-typing rules (sealed hierarchies, exhaustive `switch`, no string keys);
- JSON is debuggable, and serde lets us switch to CBOR/MessagePack later without touching any type.

Guard rails:

- `xtask` writes golden fixtures (one per variant) from Rust.
- Rust and Dart tests both decode and re-encode every fixture. CI fails if the generated Dart is stale (`git diff --exit-code`).
- Unknown variants are errors on both sides.

### 4.2 (b) UI sync model

- **Slices** (each versioned; `SliceRev` bumps only when it changes):
  - `Transport` (bpm, signature, loop, play state; the playhead comes from the engine clock, not from deltas)
  - `Tracks` (order, name, colour, mixer)
  - `Arrangement` (clips, sections/markers, loop region)
  - `Devices` (chains per track)
  - `Params` (values per `DeviceId`, specs from the registry)
  - `Patterns` (piano roll, drums, sampler slices)
  - `Code` (files + `TextOp`s for open buffers, diagnostics, semantic tokens; subscribed only while the editor is open)
  - `History` (undo depth, jj log page)
  - `Presence`, `Chat`/`Agent`, `Settings`, `Catalog` (sent once)
  - `Sync` (online, pending, server rev)
  - `PerformSession` (scenes, launch state; **only in the Perform view**)
- **Delta format:** a generic `KeyedDiff<K, T>` (upsert/remove by stable ID, with order changes as a move list) for collections, and `Replace(T)` for scalars.
  - Rust computes `diff(prev_slices, next_slices)` after each apply. Diffing derived lenses is cheap compared with today's full serialisation.
  - Text uses `TextOp`s, not the full source.
  - Expected size: a param change is about 100 B; a clip move about 300 B (target M1.7 is under 5 KB).
- **Push, not poll:**
  - Native: `tona_core_start(callback)`, where `callback` is a `NativeCallable<…>.listener` (Dart ≥ 3.1). The Rust core thread calls it with `(ptr, len)`; Dart copies the bytes, frees them via `tona_core_free`, decodes, and applies to the store.
  - Commands use `tona_core_send(ptr, len)`, a non-blocking enqueue onto a channel. **No FFI call ever blocks the UI isolate.**
  - Web: `Worker.postMessage` both ways (transferable `ArrayBuffer`).
- **Optimistic gestures:**
  - During a drag, Dart keeps a _view-only_ preview: geometry computed from drag start (`orig + (x - x0)/pxPerBeat`).
  - For params it sends `Ephemeral::ParamDrag` **directly to the engine** (native through the core's engine channel, web straight to the worklet port) at frame rate, latest value wins.
  - On release it sends one `Commit{client_seq, intent}`. The local core applies it within milliseconds and emits a `Delta{caused_by: client_seq}`. Dart drops the preview when `caused_by >= gesture.seq` arrives.
- **Stale suppression:** the Dart store ignores any `Delta`/`Snapshot` with `core_rev <= applied_rev`. The local channel is ordered, so this is only a guard. Server ordering is the core's job; the UI never sees server messages.
- **Telemetry** (meters, scope, playhead) is a separate high-rate path from the engine, not part of core deltas.
  - Native: a lock-free ring read on a `Ticker` through a non-allocating FFI read.
  - Web: worklet → main thread via `postMessage` at 30-60 Hz, or a SharedArrayBuffer when cross-origin isolated.
  - Only a `ValueNotifier<Telemetry>` rebuilds. Compare today's 60 Hz `notifyListeners()` on the whole controller (ctrl 916).

### 4.3 (c) Dart side

- `lib/src/core/protocol/generated/*.dart` contains the types and codecs (generated, never edited by hand).
- `StudioClient` (~150 LOC, hand-written) holds the transport: an FFI implementation and a Worker implementation, both behind the same `Stream<CoreEvent> events` and `send(ClientMsg)`.
- `StudioStore` (~300 LOC) holds one `ValueNotifier<Slice>` per slice and applies deltas generically. `select<T>(slice, selector)` helpers rebuild only what changed. `GestureController` holds view previews only.
- What stays in Dart:
  - `TimelineViewport` geometry, painters and hit tests;
  - focus and `Shortcuts`/`Actions` dispatch, with keymap _tables_ coming from the `Settings` slice;
  - theme and layout widgets;
  - platform capture (MIDI on web through Web MIDI, file picker), forwarded as `ClientMsg`.
- **Rules (enforced by lint):**
  - no `RegExp`, `'cmd':` literals or `.tona` interpolation under `lib/src/core`;
  - no derivation of tracks, clips or devices in Dart;
  - no `?? 'lead'|'kick'|'sub'`.

### 4.4 (d) Sync engine in Rust (`tona_studio_core::sync`)

The model is speculative replay over confirmed state (Replicache/Figma style).

- **Client state:** `confirmed` (server rev R), `pending: Vec<PendingCommit{client_seq, intent, base_rev}>`, `speculative = replay(confirmed, pending)`. The UI always sees `speculative`.
- **Local commit:**
  1. Validate and lower the intent against `speculative`.
  2. Push it to `pending` and append to the persisted **outbox** (`outbox.jsonl` through `ProjectStore`).
  3. Emit the delta and send it if online.
- **Server `Ack{client_seq, rev, text_ops}`, or `Ops{rev, author, text_ops}` from others:**
  1. Apply the text ops to `confirmed`.
  2. Drop acked entries from `pending`.
  3. Re-run the remaining pending intents against the new `confirmed`. Intents are **re-lowered**; code-editor `TextEdit`s are rebased with span OT (`collab/span_ot_dag.rs`, extended with an insert tie-break by client ID and with history-window checks).
  4. Diff the old speculative state against the new one and emit a delta.
  5. Any intent that no longer applies (its target was deleted) becomes `Rejected{reason}`, which the UI shows as a toast.
- Because the client and server run **the same lowering code**, replay is deterministic and convergence is testable.
- **Reconnect:** `Hello{session, last_confirmed_rev, pending}`. The server sends the ops since `rev`, or a snapshot if the gap is outside the log window (no more silent wrong rebases past 256), then processes the pending commits in order.
- **Server session actor:**
  - one tokio task per session hash, owning `SessionCore` (confirmed only) and the op log (WAL with text ops, **not full source copies**);
  - role check on every message (reuse `handle_role_checked_client_message`);
  - no audio compile in the actor;
  - broadcasts the `Ack` to the author and `Ops` to everyone else.
- **Ephemeral channel:** presence, `ParamDrag`, transport and ping/pong. It is not logged, is rate-limited to 30-60 Hz per peer, and stale drags expire after 500 ms. Remote `ParamDrag`s are applied to the **local engine** of each peer.
- **Clock:** NTP-style 4-timestamp samples go into the existing `clock_sync` (`runtime/`). One conductor (owner or server). Tempo slew of at most ±0.5%. Quantized join through `plan_quantized_peer_join` and `seek_to_beat_warm`.
- **Undo:** each client keeps a per-user stack of `(intent, inverse_intent)`. The inverse is computed at apply time as a _semantic_ inverse (`SetParam` old value, `MoveClips` −delta, `DeleteClips` → `PasteClips` payload). Undo is a normal `Commit` of the inverse, so it is concurrency-safe. jj op restore stays for the History drawer, not for Ctrl/⌘+Z.

### 4.5 (e) jj placement

- **Now:** a `VersionStore` trait with an `EmbeddedJjStore` implementation, a refactor of `TonaJjRepo` that runs **on all three hosts**, wasm included.
  - Store trees as content-addressed blobs (`vcs/objects/<sha>`) plus commit records referencing blob hashes. That removes today's full-tree-per-commit growth (the 71.6 MB `latest_sync_bundle`).
  - Snapshots are debounced (2 s idle or explicit save), never taken per drag.
- **Web offline:** the local `EmbeddedJjStore` lives in OPFS. Snapshots, fork and checkout work offline.
  - When back online, the core pushes missing commits and blobs (`JjSyncBundle`, sent incrementally as `have/want` by hash instead of the whole DAG) to the server, which is canonical for shared projects.
- **Later:** a `JjLibStore` (real jj-lib/gix) on native and server only. Web keeps the embedded store and syncs through the server. The trait boundary makes this a host choice.

### 4.6 (f) Persistence adapter

```rust
pub trait ProjectStore {
    fn read(&self, path: &StorePath) -> Result<Option<Vec<u8>>, StoreError>;
    fn write_atomic(&mut self, path: &StorePath, bytes: &[u8]) -> Result<(), StoreError>;
    fn append(&mut self, path: &StorePath, bytes: &[u8]) -> Result<(), StoreError>;
    fn list(&self, dir: &StorePath) -> Result<Vec<StorePath>, StoreError>;
    fn remove(&mut self, path: &StorePath) -> Result<(), StoreError>;
}
pub trait Clock { fn now_unix_ms(&self) -> u64; fn monotonic_us(&self) -> u64; }
```

- The trait is **synchronous** because both backends are synchronous where the core runs:
  - native `std::fs` (temp file + rename) under the platform app-support directory;
  - web **OPFS `FileSystemSyncAccessHandle`**, which is only available in dedicated workers. That fits the worker host exactly.
- OPFS is required on web. If it is missing, fail loudly (no silent IndexedDB fallback).
- Layout per project:
  - `workspace/main.tona`, `workspace/tracks/*.tona`
  - `project.json` (small meta: tempo, signature, quantize)
  - `oplog/NNNN.jsonl`, `outbox.jsonl`
  - `vcs/objects/<sha>`, `vcs/commits.jsonl`, `samples/<sha>` (CAS)
- Global files: `settings/device.json` (never synced) and `settings/user.json`. Project-scoped settings go in `project.json`, which is in jj.
- Write policy per commit: append the oplog entry and rewrite the changed `.tona` file. Both are small. **No `studio_state.json` mega-file.**
- `Clock`: web uses `js_sys::Date::now()` and `performance.now()`. `SystemTime::now()` panics on wasm32-unknown-unknown.
- **Offline app shell for web:** add a service worker that caches `main.dart.js`, `*.wasm`, worklet and worker scripts, and assets. Otherwise "offline" fails at reload, even though the data is in OPFS.

### 4.7 Engine hosting (same engine everywhere, user decision 1)

- **Native:** `tona_studio_native` owns a `cpal` output stream.
  - The core thread compiles off the audio thread and posts `LoadGraphQuantized`, `SetNodeParameter` and transport commands over an `rtrb` SPSC ring (already a dependency).
  - The telemetry ring goes back out.
- **Web:** the core worker compiles and posts the serialized graph and schedule to the `tonband_wasm` AudioWorklet over a `MessageChannel` port handed to it at startup, **bypassing the main thread**.
  - The UI posts `ParamDrag` straight to the worklet port.
  - Prerequisites: B1-B4, plus defining the factory that `web/tona_rust_worklet.js:33` expects.
- **Perform view (user decision 2):** clip launcher, scenes, pads, XY and note repeat are a separate `PerformSession` slice with intents (`LaunchClip`, `LaunchScene`, `StopTrack`, `SetLaunchQuantize`, `BakePerformance`). Their engine-side launch scheduling is quantized in Rust.
  - The arrangement view never shows them.
  - Perform state is ephemeral per peer unless it is baked, which commits one intent into the arrangement.

---

## 5. Migration plan

| Step                                           | Work                                                                                                                                                                                                                                                                                                                                                                                                                                | Dart shrinks/deletes                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | Risk                                                                   | Tests to add                                                                                                                                                                                                 |
| ---------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 0. Stop the bleeding (days)                    | (a) Drop `latest_sync_bundle` and pretty metadata from per-mutation responses; return `DocumentUpdated` without `studio_state` unless asked. (b) Stop the per-edit full `studio_state.json` rewrite (debounce it). (c) Fix the 7 contract mismatches (2.3 #1-#7) and the Rust-internal agent `text`/`reply`. (d) Make B1-B4 wasm fixes and add a CI gate `cargo check --target wasm32-unknown-unknown -p tonalang -p tonband_wasm`. | —                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | Low                                                                    | Rust: mutation response stays under 50 KB after 100 edits. Contract: every Dart command string deserializes (a temporary test generated from `rg` output).                                                   |
| 1. Protocol crate + codegen                    | `tona_studio_protocol` (start by moving `StudioBridgeRequest/Response`, `StudioDomainEvent`, collab types), `xtask gen-dart-protocol`, golden fixtures                                                                                                                                                                                                                                                                              | `studio_bridge_events.dart` (495), hand-written `fromJson` in `studio_collab_models.dart`/`studio_models.dart` replaced by generated code                                                                                                                                                                                                                                                                                                                                                                   | Medium (generator scope)                                               | Fixture round-trip in Rust and Dart; stale-codegen CI check; unknown variant → error                                                                                                                         |
| 2. Extract `tona_studio_core`                  | Move the pure logic of `ffi_studio_state/events`, `ffi_clip_derivation`, `ffi_workspace_ext`, `ffi_extended_commands`, `collab::{types,span_ot_dag,presence,rbac_and_offline,comments}` behind the `ProjectStore`/`Clock`/`SyncTransport` traits; `server` feature no longer gates core logic; `FsStore` in the native host                                                                                                         | —                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | Medium-high (large move; keep behaviour equal)                         | Existing Rust tests moved; core compiles for wasm32 (CI); `ProjectStore` conformance suite run against `FsStore` and an in-memory store                                                                      |
| 3. Native host + push channel                  | `tona_studio_native` core thread, `tona_core_send`, `NativeCallable.listener` events; Dart `StudioClient` + `StudioStore` + slices; old sync FFI deleted                                                                                                                                                                                                                                                                            | `tona_native_executor_io.dart` (→ ~80), `tona_rust_bridge.dart` (→ ~60)                                                                                                                                                                                                                                                                                                                                                                                                                                     | Medium (Dart ≥ 3.1 `NativeCallable`, thread lifecycle)                 | No UI-isolate FFI call over 1 ms (instrumented); delta apply ≡ snapshot property test in Dart                                                                                                                |
| 4. Intents replace Dart rewriting, worst first | (i) arrangement: canonical `arrangement{}` (M2.1), clip intents, one clip derivation; (ii) tracks, devices, params (`DeviceLens`, `SetParam`, `SetBypass`, `MoveDevice`); (iii) key/scale/tempo; (iv) sampler lens + intents; (v) comments; (vi) deep link, fork, conflicts through core; (vii) per-user undo                                                                                                                       | Delete `tona_studio_arrangement_part.dart`, `tona_studio_interactive_curves_part.dart`, `tona_studio_sampler_part.dart`, `tona_studio_deeplink_jj_part.dart`, `tona_studio_collab_tracks_part.dart` (≈ 4,650 LOC), `sample_chop_models.dart` (773), the static rewriters in `docking_layout_engine.dart`, `piano_roll_and_drums_panel.dart`, `sample_timeline_clip_view.dart`, `web_embed_player_card.dart` (`TonaDeepLink`), `visualizers_and_collab_panel.dart` (VideoOut); `ctrl` → ~250 LOC of UI state | High (user-visible behaviour; timeline UX)                             | Per intent: Rust apply test + undo byte-identical; LibAFL/Nautilus fuzz: no clip overlap after any intent sequence; widget test on the mounted shell (120 px at 40 px/beat → +3 beats, one commit)           |
| 5. Web host (offline)                          | `tona_studio_wasm` worker, `OpfsStore`, service worker app shell, Dart Worker transport; `/api/vibe/command` editing path removed                                                                                                                                                                                                                                                                                                   | `web_audio_driver_web.dart` → thin worker and worklet interop                                                                                                                                                                                                                                                                                                                                                                                                                                               | Medium (OPFS quotas, Safari versions, worker bootstrap in Flutter web) | `wasm-bindgen-test` headless: `OpfsStore` conformance; Playwright: edit offline → reload → state present → go online → server has it                                                                         |
| 6. Sync engine + server actors                 | Speculative replay, outbox, `Hello` reconnect, per-session actors with `tona_studio_core`, role enforcement, ephemeral channel, single collab manager; WS from Rust (native tungstenite thread, web `web_sys::WebSocket` in the worker)                                                                                                                                                                                             | collab handling gone from Dart (now only `SyncStatus`/`Presence` slices)                                                                                                                                                                                                                                                                                                                                                                                                                                    | High (concurrency)                                                     | Fuzz: 3 clients + server, random delivery, offline windows, reconnects → identical SHA; concurrent `SetParam` on different devices never rejects; history-window gap → snapshot, never a silent wrong rebase |
| 7. Audio everywhere (M1)                       | cpal host in `tona_studio_native`; worklet fed by the core worker; param fast path                                                                                                                                                                                                                                                                                                                                                  | Delete `web/tona_audio.js` (1,060), `WebAudioStepSequencer` (~540), `web_audio_driver_stub.dart`, `simulateNextTick` (~280)                                                                                                                                                                                                                                                                                                                                                                                 | Medium                                                                 | Null test: worklet render ≈ `tona-render` offline render; 60 Hz drag for 5 s → 0 graph rebuilds, 0 jj ops, 1 commit                                                                                          |
| 8. Settings + keymap in core                   | `Settings{device,user,project}` slices persisted through `ProjectStore`; keymap tables from Rust; Dart `Shortcuts` built from them                                                                                                                                                                                                                                                                                                  | `studio_preferences_models.dart` → generated; `keymap_controller.dart` → table consumer                                                                                                                                                                                                                                                                                                                                                                                                                     | Low                                                                    | Restart test: every setting restored and in effect                                                                                                                                                           |
| 9. Cleanup                                     | Delete legacy `main.dart:57-796`, the temporary contract test from step 0, and the `server`-gated duplicates                                                                                                                                                                                                                                                                                                                        | —                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | Low                                                                    | `check_no_studio_mocks.py` + lint rules (no `RegExp`/`'cmd':`/`.tona` interpolation in `lib/src/core`)                                                                                                       |

Ordering notes:

- Step 0 is independent of the rest and fixes the worst observed failure: the 72 MB responses.
- Steps 2-3 must land before step 4 so that new intents are written once, in core.
- Step 5 can run in parallel with step 4 after step 2.
- Step 7 needs B1-B4 (step 0d).

---

### Appendix: commands run

- `cargo check -p tonalang --lib --target wasm32-unknown-unknown --no-default-features` → 34 errors (no_std path).
- `… --features std,all_modules` → `audio_engine/src/modules/mod.rs:459` vst3. `-p tonband_wasm` → same. `… ,server` → getrandom 0.4 without `wasm_js`.
- On the scratch copy `/tmp/tona_wasm_probe` with B1-B4 applied: `tonalang` (std,all_modules) and `tonband_wasm` → `Finished`.
- `curl -X POST :3000/api/vibe/command {"cmd":"get_lens"|"get_workspace_lens"|"get_module_catalog"}` (read-only) → sizes in 2.4.
