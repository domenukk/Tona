# Tona Flutter Studio audit: tracks, FX chains, cutoff display, clicks

Repo: `tona` @ `26bd295c`. This was a read-only audit. I checked the claims marked **[probe]** by running the prebuilt `target/debug/tona-server` (built Oct 5 19:57) on port 39517, with storage under `/tmp`. Those scratch files have since been deleted.

## 0. What is actually mounted, and what actually makes sound

- `main()` runs `TonaLiveStudioApp` (`lib/main.dart:48-53`, defined in `lib/src/features/studio/live_studio_app_shell.dart:44`). That widget builds `AdaptiveStudioViewport` (`live_studio_app_shell.dart:278`).
- `TonaStudioApp` and `TonaStudioWorkbenchScreen` (`main.dart:57-…`) are never mounted by `main()`. Only tests use them (`test/tona_studio_e2e_test.dart`, `test/studio_screens_capture_test.dart`, `test/sample_and_adaptive_studio_test.dart`). So most widget tests exercise a shell that users never see.
- Desktop/tablet shell (`live_studio_app_shell.dart:666-931`):
  - Arrangement or session matrix, plus `InPlaceArrangementMixer`.
  - **`HardwareDeviceRackStrip` is always shown** (`:822`).
  - Bottom tabs: PianoRoll / DrumMatrix / Sampler / Arranger / **FX (`LiveFxChainAndPunchInPanel`)** / **ModuleLibrary (`ModuleLibraryBrowserPanel`)** (`:908-927`).
  - Right drawer: conflicts + `AgentMutationPanel` (`live_studio_right_inspector.dart:57-127`).
- Phone layout: `_buildCompactPhoneView` (`adaptive_studio_viewport.dart:123-213`) shows pads, arranger, piano, sampler, FX and code, plus a mobile device drawer.
- **Audio output**
  - **Web:** the only sound comes from the JS fallback synth `web/tona_audio.js`, through the `TonbandBridge` global (`web_audio_driver_web.dart:7-13`, `web/index.html:53`). `web/tona_rust_worklet.js` is not referenced anywhere (no script tag, no `addModule`), so its `set_node_parameter` fast path is dead.
  - **Web control path:** every `_dispatchCommand` is an HTTP POST to `tona_server` at `/api/vibe/command` (`tona_studio_controller.dart:936-941`, `tona_rust_bridge.dart:78-86`, `tona_server.rs:177`).
  - **Native (FFI):** `WebAudioDriverStub` does nothing (`web_audio_driver_stub.dart:3-60`). `tonalang` has no cpal/output device (`TonaNativeStudioInstance::new`, `ffi.rs:426`). When `_useRealtimeClock` is true (`startSixtyFpsTelemetry`, `tona_studio_controller.dart:411-429`), `stepAudioAndCaptureTelemetry` returns early at `:845-883` and never calls the FFI step. **The native Flutter build therefore produces no realtime audio.** The Rust runtime only advances 512 frames (`DEFAULT_STEP_FRAMES`, `ffi.rs:29`) each time a command runs `apply_new_source_and_persist` (`ffi_studio_state.rs:666-670`).
  - **Consequence:** the clicks the user hears come from the web JS engine plus the reload/persist work each slider tick triggers. Section D covers this.

## A. Track / instrument lifecycle

| Capability                      | UI                                                                                                | Controller                                                      | Rust                                                                  | Reachable in mounted shell?                                                                                                                |
| ------------------------------- | ------------------------------------------------------------------------------------------------- | --------------------------------------------------------------- | --------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| Add instrument                  | `ModuleLibraryBrowserPanel` "+ Spawn Synth" (`live_arranger_fx_and_library_panel.dart:1091-1101`) | `spawnInstrument` (`tona_studio_arrangement_part.dart:326-333`) | `spawn_instrument_in_script` (`lens/arrangement_and_fx.rs:1026-1068`) | Only via the bottom tab "Module Library" (`live_studio_app_shell.dart:924`). Mixer, timeline and session matrix have no "+ track" control. |
| Delete track                    | none                                                                                              | none                                                            | none (no `delete/remove_instrument` in `crates/tonalang/src/lens`)    | No                                                                                                                                         |
| Rename track                    | none                                                                                              | none                                                            | none                                                                  | No                                                                                                                                         |
| Reorder tracks                  | none                                                                                              | none                                                            | none                                                                  | No (track order = declaration order in the lens)                                                                                           |
| Choose instrument type / preset | Type only: any catalog row whose `isInstrument` is true                                           | —                                                               | Hard-coded declaration template                                       | Partly                                                                                                                                     |

Root causes:

1. **Tracks are a direct projection of `_lens.instruments`** (`tona_studio_sampler_part.dart:845-895`). Name is `instrumentId`, colour is `palette[i % 5]`, and volume/pan/sends are local `_trackMixOverrides`. When the lens is empty the strips fall back to the hard-coded `['kick','sub','lead','hat']` (`:855`). That makes the UI show phantom tracks that do not exist in the source.
2. **Spawn is a stub.**
   - The variable name is generated as `'${canonical.toLowerCase()}_${n+1}'` (`live_arranger_fx_and_library_panel.dart:1096-1097`). The user cannot name it, and names can collide after a delete.
   - The declaration is hard-coded: Drum → `{ type: #kick }`, anything else → `{ waveform: #saw }` (`arrangement_and_fx.rs:1042-1046`). There is no preset or stdlib instrument choice, even though `stdlib_catalog()` exists (`ffi_extended_commands.rs:921`).
   - A starter pattern is only added when the script has **no** sections (`:1057-1066`). The default script has `#intro`/`#drop`, so a spawned instrument has no notes and no explicit routing; the evaluator auto-routes it to master (`evaluator/mod.rs:445-470`).
   - **[probe]** `spawn_instrument polysynth_7 PolySynth` → `polysynth_7 = PolySynth { waveform: #saw }` appears in the lens but plays nothing.
   - "+ Insert FX" falls back to spawning an _instrument_ when there are no instruments yet (`:1095`).
3. **Track selection writes to the wrong file buffer.**
   - `selectTrackByIndex` sets `_activeTrackFile` to a `tracks/*.tona` path by substring match (`tona_studio_sampler_part.dart:481-518`).
   - Every later `loadScript` writes the **main** source into `_trackFileSources[_activeTrackFile]` (`tona_studio_controller.dart:562-566`). Meanwhile Rust treats `load_script` as main-source only (`ffi_studio_state.rs:655-656`).
   - Result: after you click a track chip in the device rack, any cutoff drag overwrites that track's Dart-side buffer with `main.tona`.
4. The track file list is hard-coded as `tracks/01_drums.tona`, `02_bass.tona`, `03_chords.tona` (`tona_studio_controller.dart:43-45`).

## B. Per-track device chain / FX

### B.1 Two device UIs that disagree

1. **`HardwareDeviceRackStrip`** (always visible on desktop) shows **five fixed cards**: Scale, Wavetable, Filter (labelled "EQ Eight & Ladder"), Envelope, Reverb (`hardware_device_rack_strip.dart:61-71`).
   - Nothing in it comes from AST routing. The real chain of the selected track (e.g. `lead > chorus`) is never shown.
   - The default script has **no LadderFilter, EQ or Reverb module at all**. `cutoff`/`resonance` are PolySynth constructor params, and the only FX is `Chorus` (**[probe]** `get_lens`). The "Reverb" card's mix knob writes `chorus.set(mix:)`.
   - You cannot add, remove, reorder or bypass anything here.
2. **`LiveFxChainAndPunchInPanel`** (bottom "FX" tab) _is_ derived from the AST: `instrument.effects` comes from `InstrumentRoutingLens` (`arrangement_and_fx.rs:57-68`; panel `live_arranger_fx_and_library_panel.dart:568-629`). However:
   - Tapping an FX chip **removes** it immediately (`:577-582`). There is no bypass, no parameters and no confirmation.
   - Insert offers only `quickEffects.take(3)` (`:649-660`). The order comes from a hard-coded `_preferredEffectOrder` (Chorus, Reverb, Delay, …) at `:271-279`, so in practice only Chorus/Reverb/Delay.
   - There is no reorder: `ChainedEffectLens` has no move op, and Rust has no `move_effect`.
   - FX parameters cannot be edited. `ChainedEffectLens` carries only `effect_id`, `module_type` and `hop_span` (`arrangement_and_fx.rs:46-53`). The lens `in_code_values` do contain per-owner params (e.g. `chorus rate/depth/mix`), but nothing joins the two.
   - "MASTER 1/2" is a hard-coded label (`:638-646`).
   - Mobile device drawer: three fake devices with ids `'drums'`, `'lead'`, `'chorus'` and titles "LadderFilter · ZDF 4-Pole", "SpaceReverb · FDN" (`adaptive_studio_viewport.dart:350-370`). Its bypass switch calls `toggleModuleBypass(deviceId)`, which writes e.g. `drums.bypass(true)` against a node that does not exist (`tona_studio_sampler_part.dart:1059-1071`).

### B.2 Rust lens ops

- `insert_effect_into_chain` (`arrangement_and_fx.rs:930-985`) rewrites the pipe or appends `fx = Module {}` with **empty params**.
- `remove_effect_from_chain` (`:992-1018`) deletes only the `> fx` hop. **[probe]** After insert + remove on `sub`, the code still contains `sub_reverb_1 = Reverb {}`. The compiled graph still has the node, now auto-wired into `__automix` (`evaluator/mod.rs:445-470`). The removed FX stays live as an orphan source, and the source is left with a dead declaration.
- Missing ops: reorder/move, bypass (the evaluator supports `.bypass()` at `evaluator/methods/mod.rs:601`, but there is no lens op and no UI), set-param on an FX, delete/rename/duplicate instrument.

### B.3 Every hard-coded device parameter and where it goes

All of these are controller fields with literal initial values (`tona_studio_controller.dart:157-168`). **None is read back from the AST**, except cutoff, which uses the lens with a `1200.0` fallback.

| Param (getter)                      | Initial                                                                                                                            | Writes                                                                                                                                                                                               | Statement / target | Reaches web audio?                                                       | Reaches Rust graph? **[probe]**                                                                                                                                                           |
| ----------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------ | ------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `activeTrackFilterCutoffHz`         | lens, else `1200.0` (`tona_studio_sampler_part.dart:540-541`)                                                                      | `scrubInCodeValue` on the first lens whose param contains `cutoff` for the selected owner, **else any owner** (`:521-537`). Without a lens: appends `<sel ?? 'lead'>.set(cutoff: X.hz)` (`:555-558`) | span edit          | Global `globalCutoff`, new notes only (`tona_audio.js:926-929, 392-395`) | yes (`lead.set(cutoff:)` → `cutoff: 900`)                                                                                                                                                 |
| `activeDeviceResonance`             | `0.40` local                                                                                                                       | First `resonance` lens (owner-filtered), else `.set(resonance:)` (`:607-633`)                                                                                                                        | span edit          | `globalResonance = res*10` as biquad Q in dB, new notes only             | yes                                                                                                                                                                                       |
| `activeDeviceDrive`                 | `0.25` local                                                                                                                       | **Any** `drive` lens with no owner filter, else `<sel>.set(drive:)` (`:587-605`)                                                                                                                     |                    | `setSynthParams` drive → per-note waveshaper                             | yes                                                                                                                                                                                       |
| `activeDeviceReverbMix`             | `0.30` local                                                                                                                       | **Any** `mix` lens, else hard-coded `chorus.set(mix:)` (`:635-652`). Card is labelled "Reverb", target is the Chorus                                                                                 |                    | global reverb send                                                       | yes, but on `chorus`                                                                                                                                                                      |
| `activeReverbDecaySec`              | `2.8` local                                                                                                                        | **nowhere** (`tona_studio_interactive_curves_part.dart:570-580` changes the local value only)                                                                                                        | —                  | no                                                                       | no                                                                                                                                                                                        |
| `activeSynthWavetablePos`           | `0.35` local                                                                                                                       | **nowhere** (`:554-564`)                                                                                                                                                                             | —                  | no                                                                       | no                                                                                                                                                                                        |
| `activeSynthWaveform`               | `'#saw'` local; cycle list hard-coded (`:536-550`)                                                                                 | `<sel>.osc(wave: #…)`                                                                                                                                                                                | append             | schedule waveform via lens                                               | yes (`waveform: #square`)                                                                                                                                                                 |
| `activeAdsr*Norm` / `*Ms`           | `0.16/0.45/0.56/0.76`; magic mappings `1+n*380`, `20+…*1100`, … (`:417-433`)                                                       | `<sel>.adsr(attack:…)` per drag tick (`:448-486`)                                                                                                                                                    | append/replace     | `setSynthParams`, one global ADSR for **all** synths                     | yes (attack/decay/sustain/release params)                                                                                                                                                 |
| `activeEqLowShelfFreqNorm/GainNorm` | `0.28/0.52` local                                                                                                                  | `<sel>_eq.band1(freq:, gain:)` (`:492-507`)                                                                                                                                                          | append             | no                                                                       | **Bug:** creates a phantom node `lead_eq`, evaluated as a **PolySynth**, with warnings "Unrecognized parameter 'band1_freq' for module 'PolySynth'". A topology change on the first drag. |
| EQ node 2                           | —                                                                                                                                  | cutoff via `updateActiveTrackFilterCutoffHz`, resonance local (`:511-530`)                                                                                                                           |                    |                                                                          |                                                                                                                                                                                           |
| XY morph pad                        | —                                                                                                                                  | web cutoff/Q only while held. On release with Record armed: `morph_xy(cutoff: 200+x*7800, res: …)` (`tona_studio_collab_tracks_part.dart:318-355`)                                                   |                    | yes                                                                      | writes `mix: 0.1` and `reverb_return` on PolySynth (warning)                                                                                                                              |
| Knob defaults                       | Cutoff `1200`, Res `0.40`, Drive `0.25`, Mix `0.30`; ranges 20–20000 (`hardware_device_rack_strip.dart:342-358, 481-518, 657-670`) | —                                                                                                                                                                                                    |                    |                                                                          |                                                                                                                                                                                           |
| Mod-ring fallbacks                  | `0.22`, `0.35`, `-0.18`, `0.15` (`:351-354, 491-494, 509-512, 666`)                                                                | Shown as modulation rings even when nothing is modulated                                                                                                                                             |                    |                                                                          |                                                                                                                                                                                           |

## C. Why the cutoff control does not show its current value

Controls found:

- Rack knob `device_rack_cutoff_knob` (`hardware_device_rack_strip.dart:481-498`).
- Rack EQ node ② (`:452-474`).
- In-code scrubber (`:143-158`), shown only when `codeDrawerVisible` **and** a cutoff lens exists.
- Mobile drawer slider (`adaptive_studio_viewport.dart:373-384`).
- Remote-VST knob (`remote_vst_viewport.dart:120-137, 263-273`, local `_cutoff` state).
- Piano-roll "Cutoff" stalk (`tona_studio_interactive_curves_part.dart:652-667`).
- Sampler chop cutoff (`sampler_chop_panel.dart:452-462`, separate per-chop value).

`TactileRotaryKnob` itself does render `_formatReadout(widget.value)` (`tactile_rotary_knob.dart:185, 268-276`). The displayed value is wrong or stale because:

1. **The value is only the server's lens value.** `value: controller.activeTrackFilterCutoffHz` equals `activeCutoffLens?.numericValue ?? 1200.0` (`tona_studio_sampler_part.dart:540-541`). The knob keeps no optimistic local value: `_handleDragUpdate` → `onChanged` only (`tactile_rotary_knob.dart:144-171`). On web, the lens updates only when the HTTP response comes back (`tona_studio_controller.dart:970-973`).
   - **[probe]** Each scrub takes **97–136 ms** on the server and returns a **182 KB** JSON response.
   - A 60 Hz drag therefore queues roughly 7× more work than the server can process. The readout lags, then trickles through old values for seconds after release.
2. **The fallback pins it at 1200.** If the selected track has no `cutoff` literal (drum tracks, spawned synths, sampler), the knob shows `1200 Hz` forever. Each tick appends or replaces a `.set(cutoff:)` line. The lens owner inference is heuristic: **[probe]** `sub [...]@0.9` is reported as `owner_id: clap, param: value`.
3. **Wrong owner.** `activeCutoffLens` falls back to _any_ cutoff literal of another instrument (`tona_studio_sampler_part.dart:531-535`). The knob then shows, and edits, another track's cutoff.
4. **Stale byte spans corrupt the source.** While a request is in flight the web client keeps sending the old `span` (the lens is not updated yet). `apply_value_scrub` does not check that the span still covers a number (`lens/values.rs:841-874`).
   - **[probe]** Tick 1 `1450.hz → 999.hz` (one byte shorter), then tick 2 with the old span `[202..209]` gave `cutoff: 1200.hz resonance: 0.45`. **The comma was eaten.** The server still returned `document_updated`.
   - Crossing a digit boundary mid-drag (999↔1000 Hz) breaks the literal, after which the lens loses or misreads the value.
5. **Several sources of truth.** The in-code scrubber has its own `_currentValue`, overwritten by `didUpdateWidget` whenever not dragging (`in_code_scrubber.dart:99-104`). The remote-VST knob has `_cutoff` (`remote_vst_viewport.dart:120-137`). The mobile slider clamps to `60..12000` (`adaptive_studio_viewport.dart:376`) while the rack knob uses `20..20000`. Resonance, drive and mix knobs show local defaults (0.40/0.25/0.30) that are never initialised from the AST (B.3).
6. **Linear Hz mapping.** The knob sweeps 20–20000 Hz linearly over 150 px (`tactile_rotary_knob.dart:34, 164-168`), about 133 Hz per pixel. At low cutoffs one pixel can double the value, so the readout jumps and fine values cannot be set. Cutoff needs a log taper (the EQ node already uses log at `tona_studio_interactive_curves_part.dart:512-522`).
7. The in-code scrubber's `onScrubEnd: () {}` is a no-op (`hardware_device_rack_strip.dart:157`), so there is no commit/undo grouping.

## D. Clicking on cutoff changes — trace and root causes

### D.1 What one knob tick does

```
TactileRotaryKnob._handleDragUpdate → controller.updateActiveTrackFilterCutoffHz (tona_studio_sampler_part.dart:545)
  ├─ _webAudio.setFilterCutoff(hz)                         (#1)
  ├─ scrubInCodeValue → _webAudio.setFilterCutoff(clamped) (#2)  (tona_studio_controller.dart:610-629)
  │    ├─ _dispatchCommand('scrub_in_code_value')  ── web: async HTTP POST / native: SYNC FFI on UI isolate
  │    └─ sendSliderSlidie → WS broadcast
  └─ _notifyStudioChanged() → whole-app rebuild (root ListenableBuilder, live_studio_app_shell.dart:208-216)

Rust (per tick): execute_surgical_lens_command → apply_value_scrub → apply_new_source_and_persist (ffi_studio_state.rs:649-685)
  ├─ sha256 + extract_document_lens (full re-lex) + sync_arrangement_clips_from_source
  ├─ compile(&source)  (full parse/eval/compile)
  ├─ runtime.load_graph(graph, true) → hot_reload_quantized(compiled, 0.0) (runtime/mod.rs:343, 538-780)
  │    ├─ compile_to_serialized_graph + remap ids
  │    ├─ UpdateParam for changed params (smoothed in DSP)
  │    ├─ **UpdateTopology every tick** (rebuild = true; engine/commands/mod.rs:41-49) even if wiring is unchanged
  │    └─ event list rebuilt from current_beat (sorted_events reset, next_event_idx = 0)
  ├─ render_live_block(512)   (advances the transport by 512 frames per *tick*, not per wall-clock)
  ├─ collab sync_authoritative_source
  └─ record_mutation_and_persist (ffi_studio_state.rs:554-601):
       jj snapshot_working_copy_multi of ALL files (error ignored: `let _ =` at :573)
       + persist_studio_state_to_disk → rewrite studio_state.json  [probe: 1.09 MB after ~40 revisions, ≈25-40 KB growth/revision]
Response (182 KB) → _applyBridgeResponse (tona_studio_controller.dart:955-1040):
  decode + TonaDocumentLens.fromJson + SampleChopLens.extractFromScript + TonaVideoStageState.parseFromScript
  + _syncFromRustStudioState + revision history with full source snapshot + WS 'surgical_edit' of whole source
  + _sequencer.syncLensParameters → setFilterCutoff(stale lens value) (#3) + buildLookaheadScheduleJson
    → JS setSchedule(JSON.parse)   (web_audio_driver.dart:186-214, tona_audio.js:874-893)
```

### D.2 Most likely click causes, ranked

1. **Main-thread stalls make the web lookahead scheduler fire notes late.**
   - `tona_audio.js` schedules from a Worker _tick_, but `scheduleLookahead()` runs on the main thread (`:796-817`). The lookahead is only `160 ms`, ticking every 20 ms (`:62-63`).
   - Per D.1, every pointer-move tick causes a full-app rebuild plus decoding and processing a 182 KB response (more than once per tick on drags), and the server latency builds a backlog.
   - When the main thread blocks for more than about 140 ms, steps are late. Late steps get `t0 = Math.max(now, stepAudioTime)` (`:766-767`), or are dropped if more than 25 ms late.
   - Each voice's envelope (`gain.setValueAtTime(0.0001,t0)` → `linearRampToValueAtTime(peak, t0+att)`, `:406-413`) is then scheduled at or slightly before the render quantum already in progress. The ramp starts part-way through, which is an **audible step (click)**, along with flams and dropped hits.
   - This matches "sometimes clicks when playing with cutoff". It scales with drag speed, not with the cutoff value.
2. **No master headroom or limiter, with resonant biquads up to +20 dB.**
   - Resonance is mapped `res*10` (`tona_studio_sampler_part.dart:609`, `tona_studio_controller.dart:616`). The XY pad sends `0.5..14` (`tona_studio_collab_tracks_part.dart:328`). JS clamps to `0.1..20` (`tona_audio.js:932`).
   - For `lowpass` `BiquadFilterNode`, `Q` is a **dB** peak, so up to +20 dB resonant peaks per voice.
   - Each note sweeps its filter from `min(globalCutoff, freq*4.5)` down to `freq*1.5` (`:393-395`), so the peak passes through harmonics on every note.
   - The master chain is `masterDjFilter → masterGain(0.85) → analyser → destination` with **no `DynamicsCompressor` or limiter** (`:306-327`). Polyphonic saw voices at `vel*0.45` plus a resonant peak go over 0 dBFS, and the destination hard-clips. This sounds like crackle or clicks exactly when cutoff and resonance are moved.
3. **Cutoff value jumps between notes.** Each tick calls `setFilterCutoff` three times: the new value twice (#1, #2), then **the stale server value** when a delayed response arrives (#3 via `syncLensParameters`, `web_audio_driver.dart:195-202`). New notes alternate between old and new cutoffs, which adds zipper-like discontinuities. With the linear 133 Hz/px taper (C.6) the jumps are large.
4. **Native/Rust path (when it becomes audible, e.g. the AU.1 worklet).** Filter DSP _is_ smoothed:
   - `LadderFilter`: 10 ms smoothers (`ladder_filter.rs:27, 107-137, 396-430`).
   - `ZdfFilter`: 5 ms (`zdf_filter.rs:49, 255-276`).
   - PolySynth: per-sample filter-sweep smoothness test (`poly_synth/node_tests.rs:837`).

   So coefficient zippering is not the problem. The risk is the **full hot-reload per tick**:
   - `UpdateTopology` with `rebuild = true` every tick (`runtime/mod.rs:700-713`).
   - The event list is rebuilt at `current_beat` with a `-0.001` beat tolerance (`:747-778`), which risks note retriggers.
   - Wire-change crossfades when a statement adds a node. **[probe]** `lead_eq.band1` adds a phantom node.
   - `render_live_block` on the command thread.
   - On native FFI all of this runs **synchronously on the Flutter UI isolate** (`tona_studio_controller.dart:937-938`).

5. **Unbounded persistence per tick.** jj snapshot of every file plus a full rewrite of a JSON file that grows each revision (D.1). This is O(revisions) disk I/O per slider pixel. It is the main source of server latency and should never be on a parameter-drag path.

### D.3 Fixes

1. **Add a separate fast path for parameter changes.** Gestures should drive audio; source edits should happen at the end of a gesture.
   - Rust: `StudioBridgeRequest::SetNodeParameter { node_id, param, value }` → `AudioCommand::UpdateParam` only. No compile, no topology, no persist. `tonband_wasm::set_node_parameter` (`crates/tonband_wasm/src/lib.rs`) is the model to follow.
   - Dart: `ParameterGesture { begin, update, end }`.
     - `update` → `setNodeParameter` (FFI/WS), throttled to one per animation frame, with an optimistic local display value.
     - `end` → exactly **one** `scrub_in_code_value` (span edit + reload + jj snapshot as one undo step).
   - Web (until the AU.1 worklet replaces `tona_audio.js`): keep live per-track filter nodes, or at least retune active voices with `filter.frequency.setTargetAtTime(hz, now, 0.01)` / `Q.setTargetAtTime`, instead of a global that only affects new notes.
2. **Make span edits safe.**
   - Send `expected_text` and `revision` with `scrub_in_code_value`. Reject the edit in `apply_value_scrub` when `source[start..end]` is not the expected literal.
   - Or address values by a stable `(owner_id, param_name)` key and re-resolve the span on the server.
   - Serialise client requests and coalesce to the latest value; never keep more than one in flight.
3. **Protect the web master bus.** Insert `DynamicsCompressorNode`/limiter before `destination`. Cap the lowpass Q dB, or map resonance to Q with a gain-compensated curve. Scale voice gain by polyphony.
4. **Fix web scheduling.** Run `scheduleLookahead` in the worklet or worker. Use a larger lookahead (≥ 250 ms). When a step is late, drop it instead of scheduling at `now`. Start envelopes at `max(t0, ctx.currentTime + 0.005)` so a ramp never starts in the past.
5. **Rust hot reload.** Skip `UpdateTopology` and the event rebuild when only parameter values changed. `wires_modified` is already computed (`runtime/mod.rs:552-571`); add `nodes_changed` / `events_changed` checks. Remove `render_live_block` from `apply_new_source_and_persist`. Debounce `record_mutation_and_persist`, and stop ignoring the `snapshot_working_copy_multi` error (log it).
6. **Native Flutter.** Either add a realtime output stream (cpal) driven by the runtime on its own thread, or document that native is silent. Move FFI calls off the UI isolate (`Isolate`/`compute` or an async FFI queue).
7. **Rebuild scope.** Replace the root `ListenableBuilder(controller)` with granular `ValueListenable`/`Selector`-style notifiers (per-parameter `ValueNotifier<double>`). A knob tick should not rebuild the whole `MaterialApp`.

## E. Hard-coded musical/content assumptions that should come from the AST or registry

**Track and instrument ids**

- Fallback strips `['kick','sub','lead','hat']` (`tona_studio_sampler_part.dart:855`).
- Fallback targets `?? 'lead'`: `tona_studio_sampler_part.dart:555,591,625,672,704,739`; `tona_studio_interactive_curves_part.dart:474,501,546,593`; `tona_studio_collab_tracks_part.dart:346`; `tona_studio_deeplink_jj_part.dart:392,468,629,855`; `studio_models.dart:579`; `web_audio_driver.dart:358`.
- Fallback targets `?? 'kick'`: `tona_studio_arrangement_part.dart:516,607`; `center_arrangement_timeline.dart:131`; `studio_models.dart:656`; `web_audio_driver.dart:393`.
- `?? 'sub'` (`tona_studio_collab_tracks_part.dart:929`).
- `?? 'drums'` plus `contains('drum'|'kick')` heuristics for pads (`adaptive_studio_viewport.dart:149-163`).
- Drum detection by name substring (`tona_studio_arrangement_part.dart:820-826`).
- Drum voice and waveform guessed from names (`kick|bd|sub`, `snare|sd|rim`, `clap|cp`, `hat|hh|ch`, `sub|sine`) (`web_audio_driver.dart:428-475`).
- `chorus.set(mix:)` (`tona_studio_sampler_part.dart:646`).
- `'${tid}_eq'` (`tona_studio_interactive_curves_part.dart:503`).
- `clap.euclid(...)` in agent commit (`tona_studio_sampler_part.dart:706`).

**Fixed device cards and labels**

- Rack cards Scale/Wavetable/Filter "EQ Eight & Ladder 24dB"/Envelope/Reverb "Hall" (`hardware_device_rack_strip.dart:14-27, 61-71, 371, 622-624`).
- Mobile drawer devices `'drums'`/`'lead'`/`'chorus'`, "LadderFilter · ZDF 4-Pole 24dB/oct", "SpaceReverb · FDN" (`adaptive_studio_viewport.dart:350-370`).
- Hover text "LadderFilter.cutoff"/"PolySynth Osc Drive"/"SpaceReverb.mix" (`tona_studio_sampler_part.dart:552, 603, 631, 650`).
- "64-bit ZDF" chain badge and "MASTER 1/2" (`live_arranger_fx_and_library_panel.dart:339, 639`).

**Parameter defaults, ranges and mappings**

- See B.3: controller literals at `tona_studio_controller.dart:157-168`; knob defaults and ranges in `hardware_device_rack_strip.dart`; ADSR, EQ and reverb magic mappings at `tona_studio_interactive_curves_part.dart:422-433, 497-500, 571-575`.
- Cutoff fallback `1200.0` (`tona_studio_sampler_part.dart:541`; `sample_timeline_clip_view.dart:281`; `remote_vst_viewport.dart:120`).
- XY → Hz maps `120*130^x` vs `200+x*7800` (`tona_studio_collab_tracks_part.dart:326-328, 347-348`). These two disagree with each other.
- Piano-roll cutoff `120*100^v` (`tona_studio_interactive_curves_part.dart:653`).
- All of these should use `ModuleParameterSpec` min/max/default/unit (`arrangement_and_fx.rs:70-…`) and `InCodeValueLens.min_value/max_value/default_value` (`lens/values.rs:150-157`).

**Lists and catalogs**

- Waveform cycle `#saw,#square,#wavetable,#triangle,#supersaw` (`tona_studio_interactive_curves_part.dart:537-543`). This should be the allowed tags from `InCodeValueLens.allowed_tags`.
- Scale cycle `minor,dorian,phrygian,lydian,major` (`:607`) and scale interval table (`hardware_device_rack_strip.dart:240-249`). Rust already exposes `get_supported_scales()` (`ffi_extended_commands.rs:917`).
- Note names duplicated in 2 places (`hardware_device_rack_strip.dart:222-235`, `adaptive_studio_viewport.dart:77-90`).
- `_preferredEffectOrder` (`live_arranger_fx_and_library_panel.dart:271-279`).
- `_fallbackCategories` (`:865-874`).
- "Search 157 modules" hint (`:934`).
- 16 pads with GM notes and invented sample names (`909_kick.wav`, `reese_sub.wav`, …) (`mobile_pad_performance_view.dart:28-43`).
- Hard-coded thumb-mixer fallback rows with fake levels and dB (`:166-170`).
- Default sample `drum_break_120bpm.wav` (`sampler_chop_panel.dart:75,99`; `sampler_chop_widgets.dart:95`; `tona_studio_sampler_part.dart:341`).
- Track files `tracks/01_drums.tona…03_chords.tona` (`tona_studio_controller.dart:43-45`).
- Demo peers Alex/Mia/Sam/Zoe (`live_studio_app_shell.dart:384-389`).
- Spawn templates `{ type: #kick }`, `{ waveform: #saw }`, `[C3 . Eb3 . G3 . Bb3 .]` (`arrangement_and_fx.rs:1042-1064`).
- Insert-FX ids `{inst}_{fx}_{n}` with empty `{}` params (`:944-946, 966`).

**Web audio engine as a separate musical model**

- `tona_audio.js` ignores module types and FX chains entirely. It has one global cutoff/Q/ADSR/drive (`:27-28, 926-960`), one global convolver reverb, synthetic drum voices, and the schedule JSON carries no effects (`web_audio_driver.dart:253-330`).
- So on web, inserting or removing FX and every device parameter except cutoff, Q, drive, ADSR and global reverb mix has **no audible effect**.

## Recommended architecture

1. **One AST-derived track/device model in Rust, sent to Flutter.**
   - `TrackLens { id, display_name, module_type, declaration_span, devices: Vec<DeviceLens> }`
   - `DeviceLens { node_id, module_type, hop_span, bypassed, params: Vec<DeviceParamLens> }`
   - `DeviceParamLens { name, value, unit, min, max, default, taper: Linear|Log|Db, span: Option<ByteSpan> }`
   - Build it by joining `InstrumentRoutingLens` (chain order), compiled-graph node params (actual values, including defaults not written in source) and `ModuleRegistry` `ModuleParameterSpec`.
   - Flutter renders a **generic device card per `DeviceLens`**, with a knob per param using the spec's taper and range. Delete the five fixed rack cards, the mobile fake devices and all `_active*` controller fields.
2. **Complete the typed lens ops**, each a surgical edit plus one undo step: `SpawnInstrument { name, module_or_stdlib_preset }`, `DeleteInstrument`, `RenameInstrument` (rename all references via tokens), `ReorderInstruments`, `InsertDevice { track, index, module }`, `RemoveDevice` (also delete the declaration when it has no other references), `MoveDevice { from, to }`, `SetDeviceBypass`, `SetDeviceParam { node_id, param, value }` (insert into `{}` when the literal is absent, keyed by `(node_id, param)` rather than a client-side byte span).
3. **Separate the gesture path from the commit path** (D.3 #1): `SetNodeParameter` straight to `AudioCommand::UpdateParam` (DSP already smooths), with source rewrite, recompile, jj and persist only on gesture end, coalesced.
4. **Web audio.** Finish AU.1: load `tona_rust_worklet.js` with the `tonband_wasm` runtime and route `SetNodeParameter` to `set_node_parameter`. That retires `tona_audio.js` and its global-parameter model, which removes the class of D.2 #1–#3 clicks and makes FX chains audible on web.
5. **Strong types in Dart**: `TrackId`, `NodeId`, `ParamKey` value types, plus enums for `DeviceCategory` and `ParamTaper` from the registry. No `?? 'lead'` fallbacks: if nothing is selected, disable the control and say so.
6. **Tests.** Point widget tests at `TonaLiveStudioApp` (the shell that is actually mounted) rather than `TonaStudioWorkbenchScreen`. Add regression tests for:
   - the stale-span corruption (`apply_value_scrub` with a mismatched `expected_text`);
   - orphaned FX declarations after `remove_effect_from_chain`;
   - the phantom `lead_eq` node;
   - "one persist per gesture".
