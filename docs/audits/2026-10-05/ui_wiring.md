# Tona Flutter Studio: UI wiring, clutter, config and keymap audit

Repo: `tona` (HEAD `26bd295c` plus uncommitted work), audited 2026-10-05. Read-only: no repo files were changed.

Detailed per-control tables are in three companion files:

- `bottom_panels.md`: device rack, piano roll, drums, sampler, arranger tab, FX/punch-in, module library, XY pad.
- `inspector_mobile.md`: right inspector, AI, collab, presets, sync pill, code drawer, embed card, phone and tablet.
- `prefs_keymap.md`: all 46 preference fields and every keymap action.

**Class key:**

- **a** WORKS: changes the `.tona` source or Rust state.
- **b** LOCAL-ONLY: changes Dart state or the view only.
- **c** NO-OP, fake, or broken.
- **d** DUPLICATE of another control.

All file paths are under `lib/` unless noted.

---

## 0. Headline findings (why the UI "does nothing")

1. **Desktop and mobile native builds play no sound.**
   - On native, `WebAudioDriver` is a stub with no-op methods (`src/core/bridge/web_audio/web_audio_driver_stub.dart`).
   - The Rust `tonalang` library that Flutter loads through FFI has no `cpal` dependency. Only `crates/tona` and the wasm feature of `crates/audio_engine` have one.
   - `StepAudioAndCaptureTelemetry` (`crates/tonalang/src/ffi_extended_commands.rs:897`) calls `render_live_block(n)`, but the buffers only feed the meters. Nothing sends them to an audio device.
   - So on native, "works" can at best mean "changes the source or Rust state". Every control that only drives `_webAudio.*` (XY pad, intensity slider, sampler filter sliders, BPM nudge preview) does nothing at all.
   - Web plays sound through `web/tona_audio.js` or the worklet. Web telemetry comes from `simulateNextTick` (`tona_studio_controller.dart:897`).
2. **The tests mostly exercise a different shell.**
   - The running app is `TonaLiveStudioApp` (`src/features/studio/live_studio_app_shell.dart:44`, started from `main.dart:48`).
   - `main.dart:57-796` still contains a legacy `TonaStudioApp` / `TonaStudioWorkbenchScreen` tree, used only by `test/tona_studio_e2e_test.dart`, `test/sample_and_adaptive_studio_test.dart:644` and `test/studio_screens_capture_test.dart:50`.
   - `LiveTelemetryVisualizerBar` is rendered only by that dead tree.
   - Green tests and goldens therefore say little about what users actually see.
3. **Dart and Rust disagree on the command protocol.** Rust answers with `Error`, and Dart only sets a status banner, sometimes one that claims success.
   - **Commands Rust doesn't know:** `play_test_tone`, `export_tona_bundle_v3` (Rust calls it `export_seekable_tona_bundle_v3`), `export_ableton_als`, `export_midi_smf`, `preview_style_mutation`.
   - **Event kind with no Rust handler:** `resolve_musical_conflict`.
   - **Payload mismatches:**
     - `jj_checkout_revision{change_id}`: Rust expects `target_rev`.
     - Merge-conflict snapshot: Rust sends `{file_path, side_a_source…}`, Dart reads `{conflict_id, side_a_label…}`.
     - Agent reply: Rust emits `text`, Dart reads `reply`.
4. **The device rack shows invented values.**
   - The drive, resonance, mix, ADSR, EQ, waveform, wavetable and reverb defaults are hardcoded in `tona_studio_controller.dart:157-168`. They are never loaded from the AST and don't change when you switch tracks.
   - Edits often land on the wrong target:
     - Writes fall back to `?? 'lead'`.
     - EQ① writes `${tid}_eq.band1`, which usually doesn't exist.
     - Reverb mix falls back to `chorus.set(mix:)`.
     - The drive and mix lookups take the first match in the whole document, so they can edit another track.
5. **Preferences:** nothing is reloaded at startup and no setting reaches the audio engine. Only the theme preset is applied, and only to part of the UI (about 49 themed color references against 782 fixed `AppConstants` colors).
6. **Keymap:**
   - The profile chosen in Preferences is never applied.
   - Typing in the code editor fires global shortcuts: Space plays, `r` appends `.reverse()`, Tab switches views. Both focus problems were reproduced in throwaway widget tests.
   - After clicking a text field and then the canvas, every shortcut stops working until reload.
7. **The layout system is mostly cosmetic.**
   - The 5 workspace-preset chips set `_isLeft/Right/BottomCollapsed` and `_bottomHeight`, which the shell never reads.
   - The bottom splitter changes `bottomHeight`, but the bottom zone is `Expanded(flex: 5)`, so the drag has no visible effect.
   - The "floating window" is a 320 px title-only card.
   - The only real "dock" behavior is dragging the "Code" tab to the right zone.
8. **Fake data is shown.**
   - Tablet peer bar: Alex/Mia/Sam/Zoe (`live_studio_app_shell.dart:385-390`).
   - Sync pill: Sarah/Alex, so it always says "2 Link Peers".
   - Remote VST viewport: decodes 4 hardcoded YCoCg colors.
   - Sampler: a fake `amen_chop` preview, and touching any control silently adds `Sample("drum_break_120bpm.wav")` to the source.
   - Mobile: "-11LU" readout and fake pad sample names.
   - Labels with nothing behind them: "64-bit ZDF", "MASTER 1/2", "60 FPS GPU", "157 modules".

---

## 1. Rendered widget tree

```
main() → TonaStudioController.initialize(restoreFromDisk) → runApp(TonaLiveStudioApp)
└─ StudioThemeScope → MaterialApp
   ├─ embedMode (?embed=1) → WebEmbedPlayerCard            (web_embed_player_card.dart)
   └─ Focus(autofocus, onKeyEvent: _handleGlobalKeyEvent)   (shell:273)  ← keymap (see §5)
      └─ WindowStageManager (Stack: child + floating title card if any panel "popped out")
         └─ AdaptiveStudioViewport (adaptive_studio_viewport.dart:115-131)
            ├─ width < 600                       → PHONE view
            ├─ 600–1024, OR (600–1200 wide AND ≤860 tall) → TABLET shell (_buildScaledWorkstationShell isTablet:true)
            └─ otherwise (incl. ≥1280)           → DESKTOP shell (isTablet:false)
```

### Desktop and tablet shell (`_buildScaledWorkstationShell`, shell:301-363)

```
Scaffold/Column
├─ [R1] Top transport + dock header, 40 px (shell:460-664), horizontally scrolling:
│     logo · Play · Stop · Eval · Presets(n) · Mixer · Console · Dual · Code · AI · #session-hash ·
│     5× workspace preset chips · LiveSyncTransportPanel(compact) · [Prefs pinned right]
├─ [R2] StudioStatusBannerStrip (when lastStatusBanner != null)
├─ [R3] TABLET ONLY: "MULTITOUCH SPLIT" peer-avatar bar, fake peers when none (shell:365-458)
├─ Row
│  ├─ Center + bottom column (DragTarget 'bottom', shell:666-852)
│  │  ├─ TOP (flex 6) Row:
│  │  │   ├─ [C1] InPlaceArrangementMixer as a left column   (only if !horizontalConsole && (code drawer in center || session mode))
│  │  │   └─ [C2] one of:
│  │  │        • Code drawer (track-file tabs + TonaCodeEditorPanel) when Code is on and docked center
│  │  │        • TABLET: SessionClipMatrixView | CenterArrangementTimeline side by side
│  │  │        • DESKTOP: SessionClipMatrixView (Tab) OR CenterArrangementTimeline
│  │  │            (the timeline embeds its own InPlaceArrangementMixer column, center_arrangement_timeline.dart:141,
│  │  │             or integrated track headers)
│  │  │   └─ [C3] InPlaceArrangementMixer horizontal console (if Console is on or on tablet, and Mixer is on)
│  │  ├─ ZoneSplitterBar 'bottom'  → changes bottomHeight, which nothing reads (no visible effect)
│  │  └─ BOTTOM (flex 5):
│  │      ├─ [B1] HardwareDeviceRackStrip (always): track pills, Scale, Wavetable, Filter, Envelope, Reverb cards, draggable "Code" tab
│  │      └─ [B2] Dual on → StackedDetailContainer(PianoRoll + LiveFxChain)
│  │              Dual off → tab strip [Piano Roll | Drum Matrix | Sampler Chops | Arranger | FX & Punch-In | Module Library]
│  ├─ ZoneSplitterBar 'right'
│  └─ [RZ] Right dock (DragTarget 'right', live_studio_right_inspector.dart:5-55):
│        • code drawer (580 px) if the Code tab was dragged here
│        • AI on → ListView: conflict cards · AgentMutationPanel · AiCoProducerDrawer (360 px) · RemoteVstPluginViewport (150 px)
│        • otherwise a 28 px strip with the vertical text "RIGHT DOCK ZONE"
└─ [R4] Info-view HUD, 24 px: hover text + active track file
```

### Phone (<600, `adaptive_studio_viewport.dart:133+`, `mobile_pad_performance_view.dart`)

- An AppBar with only Play/Pause.
- An `IndexedStack` that keeps all 6 surfaces alive:
  - Pads (`MobilePadPerformanceView`, with an "aurora" thumb mixer)
  - "Timeline", which is actually `LiveSectionArrangerPanel`
  - Piano roll (no drum matrix)
  - Chopper
  - FX
  - Code (no track tabs)
- A 6-button thumb bar and a device drawer sheet with cutoff, resonance, drive, mix and bypass controls.
- Missing: AI, collab, presets, preferences, mixer console, session matrix and the arrangement timeline.

### Counts

- **Mixers:** the desktop and tablet shells contain **3 placements of the same `InPlaceArrangementMixer`** (C1, the timeline-embedded column, and the C3 console). The phone has a 4th mixer (the thumb mixer).
- **Arrangement views:** **4 views of the same sections**:
  - `CenterArrangementTimeline`
  - `SessionClipMatrixView`
  - the `LiveSectionArrangerPanel` tab
  - the scene/jump controls inside the piano roll
- **Cutoff/res/drive/mix editors:** up to **5**:
  - rack knobs
  - XY pad
  - RemoteVst knobs
  - sampler filter sliders
  - mobile drawer

---

## 2. Control inventory by panel

### 2.1 [R1] Top transport and dock header (`live_studio_app_shell.dart`)

| Control                          | file:line | Calls                                                        | Class                | Evidence / notes                                                                                                                                                                                                                                                                   |
| -------------------------------- | --------- | ------------------------------------------------------------ | -------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Play/Pause                       | 490-498   | `togglePlayPause` (controller:686)                           | a (web) / b (native) | Calls `_webAudio.setPlaying` (a no-op stub on native) and starts the telemetry stopwatch. Rust renders blocks only for meters, so nothing is audible on native.                                                                                                                    |
| Stop                             | 500-506   | `stopPlayback` (controller:711)                              | a/b                  | Sends `seek_to_beat_warm` to Rust and a WebSocket `live_seek`.                                                                                                                                                                                                                     |
| Eval                             | 508-517   | `loadScript(sourceCode)` (controller:559)                    | a, d                 | Sends `load_script`. Duplicates the code editor's live reload; main.tona already reloads on every keystroke.                                                                                                                                                                       |
| Presets (n)                      | 519-532   | `PresetBrowserDialog`                                        | a                    | Load works.                                                                                                                                                                                                                                                                        |
| Mixer                            | 534-542   | `toggleInPlaceMixer` (sampler_part:446)                      | b                    | Visibility toggle.                                                                                                                                                                                                                                                                 |
| Console                          | 544-552   | `toggleHorizontalMixerDockMode` (arrangement_part:426)       | b, d; c on tablet    | Same mixer, horizontal. Tablet forces the horizontal layout (shell:683), so the pill does nothing there. Merge with Mixer.                                                                                                                                                         |
| Dual                             | 554-562   | `toggleDualStackedDetail`                                    | b, d                 | Shows piano roll + FX, which duplicates two tabs. Its resize/collapse controls are no-ops (see bottom report). **Remove.**                                                                                                                                                         |
| Code                             | 564-572   | `toggleCodeDrawer`                                           | b                    | Fine. Duplicated by the rack's draggable "Code" tab and by ⌥⌘C.                                                                                                                                                                                                                    |
| AI                               | 574-582   | `toggleCoProducerDrawer` (controller:484)                    | b                    | Opens the right inspector. The inspector's own ✕ duplicates it.                                                                                                                                                                                                                    |
| #session hash                    | 584-597   | `CollabSessionDialog`                                        | a (in-process)       | "Join" calls the in-process Rust `CollabSessionManager`. The WebSocket connects only at boot, only on web, and doesn't reconnect on Join.                                                                                                                                          |
| 5× workspace preset chips        | 599-636   | `dockingEngine.applyPreset` (docking_layout_engine.dart:143) | **c**                | Sets `_isLeft/Right/BottomCollapsed` and `_bottomHeight`, which have 0 readers outside the engine. Rewrites `_panelZones` (only the code-drawer zone is ever read, and every preset sets it to bottom). "Live Performance" also pops out an empty floating title card. **Remove.** |
| LiveSyncTransportPanel (compact) | 638-641   | live_sync_transport_panel.dart                               | mostly b/c           | Link toggle: a flag nothing reads (c). "2 Link Peers" comes from fake peers (c). BPM nudge works only if a `bpm` literal exists (a). Participation pills and Cue 16b are local only (b).                                                                                           |
| Prefs                            | 647-660   | `PreferencesModal.show`                                      | see §4               |                                                                                                                                                                                                                                                                                    |

### 2.2 [C2] CenterArrangementTimeline (`src/features/studio/center_arrangement_timeline.dart`, `arrangement_clip_painters.dart`)

| Control                            | file:line              | Calls                                                                                                                                                                | Class                 | Evidence                                                                                                                                                                                                                                                   |
| ---------------------------------- | ---------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Split                              | 192-196                | `splitSelectedTrackClipInHalf` (arrangement_part:602)                                                                                                                | a                     | Sends `split_arrangement_clip`. Splits the **first clip ≥2 beats** of the selected track, or of `kick`, rather than the selected clip.                                                                                                                     |
| Curve shape pill                   | 201-205                | `cycleActiveTrackAutomationCurveShape` (arrangement_part:515)                                                                                                        | a                     | Sends `cycle_clip_automation_curve`. Falls back to the `'kick'` track.                                                                                                                                                                                     |
| H+                                 | 207-217                | `zoomController.zoomHorizontalAtCursor(400, 1.25)`                                                                                                                   | b                     | Zooms in only; there is no H− button, though ⌘2 zooms out.                                                                                                                                                                                                 |
| V− / V+                            | 220-240                | `adjustTrackVerticalZoom` (arrangement_part:366)                                                                                                                     | b                     | Fine.                                                                                                                                                                                                                                                      |
| jj revision badge                  | ~241-262               | display only                                                                                                                                                         | —                     |                                                                                                                                                                                                                                                            |
| Undo                               | 266-271                | `undoLastStudioAction` (deeplink_jj_part:122)                                                                                                                        | a                     | Sends `jj_undo`. This is the **only** undo; there is no keyboard shortcut for it.                                                                                                                                                                          |
| Role pill (Owner/…)                | 275-280                | `cycleActiveSessionRole` (collab_tracks_part:971)                                                                                                                    | **b, dangerous**      | Lets the user change their own permission level. Cycling to a role without write access makes `_guardAstWriteRole` (controller:546) block **every** edit, with a banner that is easy to miss. Should be decided by the server, not offered in the toolbar. |
| Fork (n)                           | 284-289                | `forkProjectCopyOnWrite` (deeplink_jj_part:324)                                                                                                                      | a                     | Sends `jj_fork_project`. Demo-ish; belongs in a menu.                                                                                                                                                                                                      |
| Matrix                             | 293-298                | `toggleArrangementSessionMode`                                                                                                                                       | b, d                  | Duplicates the Tab key.                                                                                                                                                                                                                                    |
| Comment pins                       | 339-341, 1019-1037     | `toggleCommentPinPopover` (b); `previewCommentPinRegion` (a: seek + play); `applyCommentPinAgentAction` (**c**); `resolveCommentPin` (a: `set_comment_pin_resolved`) | mixed                 | "@Agent Apply" appends a hardcoded `${track}_agent_eq = Filter(mode: #peaking, cutoff: 250.hz, q: 1.4)` (arrangement_part:457-459). It is not an agent.                                                                                                    |
| Bar/beat ruler tap, drag, bar tick | 389-413                | `seekToBeat`                                                                                                                                                         | a                     | `seek_to_beat_warm`.                                                                                                                                                                                                                                       |
| Tempo node tap / drag              | 594-608                | `updateTempoNodeAtIndex` (curves_part:375)                                                                                                                           | a                     | Sends `upsert_tempo_node`. Tapping a node cycles the time signature (4/4→5/4→7/8…), an easy accidental edit. The lane is clamped to 32 beats and 60–220 BPM.                                                                                               |
| Track header tap                   | 663                    | `selectTrackByIndex` (sampler_part:481)                                                                                                                              | b, with a side effect | Also switches `_activeTrackFile`, which leads to the buffer corruption described in the bottom report.                                                                                                                                                     |
| Clip header drag                   | clip_painters:308-319  | `moveArrangementClip` then `snapArrangementClipToGrid`                                                                                                               | a                     | Writes `.clip(at:)`.                                                                                                                                                                                                                                       |
| Clip body tap                      | clip_painters:64-89    | razor: split; pencil: add automation point; otherwise select                                                                                                         | a/b                   |                                                                                                                                                                                                                                                            |
| Clip body horizontal drag          | clip_painters:90-104   | `slipArrangementClipContent`, or `moveArrangementClip` if the tool is `'move'`                                                                                       | a; move branch is c   | No shortcut or UI ever sets `'move'` (`selectEditTool` only sets pointer/pencil/razor/slip/warp), so that branch is dead.                                                                                                                                  |
| Clip body vertical drag            | clip_painters:106-111  | `updateArrangementClipTensionAndGain`                                                                                                                                | a                     |                                                                                                                                                                                                                                                            |
| Clip body double-tap               | clip_painters:59-63    | split at the midpoint                                                                                                                                                | a, d                  | Same as the Split button.                                                                                                                                                                                                                                  |
| Fade / trim handles                | clip_painters:134-250  | fade and trim events                                                                                                                                                 | a                     |                                                                                                                                                                                                                                                            |
| Mute "M" / Duplicate chip          | clip_painters:366, 397 | `toggleArrangementClipMute`, `duplicateArrangementClip`                                                                                                              | a                     |                                                                                                                                                                                                                                                            |
| Automation breakpoints             | clip_painters:452-520  | tension / point update / `addOrRemoveClipAutomationPoint`                                                                                                            | a/b                   | Adding or removing a point only changes local state until a later event.                                                                                                                                                                                   |

### 2.3 [C1 / C3 / timeline column] InPlaceArrangementMixer (`src/features/arranger/in_place_arrangement_mixer.dart`)

| Control                                | file:line        | Calls                                           | Class                   | Evidence                                                                                                   |
| -------------------------------------- | ---------------- | ----------------------------------------------- | ----------------------- | ---------------------------------------------------------------------------------------------------------- |
| Volume fader (multi-touch pointer map) | 383-420, 781-825 | `updateTrackVolume` (sampler_part:989)          | a                       | Sends `set_track_mix{volume_db}` (Rust writes `.gain_db`) and the sequencer mix.                           |
| Pan knob drag                          | 864-869          | `updateTrackPan` (:1004)                        | a                       | `set_track_mix{pan}`.                                                                                      |
| M / S / R                              | via onToggle\*   | `toggleTrackMute/Solo/Arm` (:1018-1056)         | a for M/S; R is b/c     | Arm is sent to Rust, but there is no recording path (no audio input on native).                            |
| Output bus chip                        | 301-308, 719-724 | `updateTrackOutputBus` (collab_tracks_part:289) | a (writes) / c (effect) | `set_track_mix{output_bus}` changes the label. There is no real multi-output device (native has no audio). |
| Master fader                           | 478              | `setMasterVolumeDb` (sampler_part:979)          | b on native / a on web  | WebAudio and sequencer only. Not sent to Rust, so it isn't saved.                                          |

**Duplicates:** the same strip appears in three placements. The phone thumb mixer (`mobile_pad_performance_view.dart:149`) is a fourth implementation.

### 2.4 SessionClipMatrixView (`src/features/arranger/session_clip_matrix_view.dart`)

| Control             | file:line | Calls                                           | Class | Evidence                                                                                                         |
| ------------------- | --------- | ----------------------------------------------- | ----- | ---------------------------------------------------------------------------------------------------------------- |
| Quantize chips      | 127-131   | `setState(_quantize)`                           | b     | Passed into `jumpToSection(quantizedBeats)`, so it does affect launches. It is widget-local and lost on rebuild. |
| Follow-action chips | 171-178   | `setSceneFollowAction(0, …)` (sampler_part:713) | **c** | `_sceneFollowActions` has **0 readers**. It always targets scene 0.                                              |
| Scene launch        | 274-280   | `jumpToSection` (controller:753)                | a, d  | `jump_to_section`. Duplicates the arranger tab's JUMP and the piano-roll section jump.                           |
| Scene morph "~"     | 331-338   | `morphToSection` (controller:780)               | a     | `morph_to_section`, a genuinely unique feature.                                                                  |
| Clip slot           | 369-376   | `selectTrackByIndex` + `jumpToSection`          | a, d  | A slot can't be launched per track; every slot launches the whole scene.                                         |

### 2.5 Docking and window stage

| Control                                         | file:line                                                         | Class | Notes                                                                                                      |
| ----------------------------------------------- | ----------------------------------------------------------------- | ----- | ---------------------------------------------------------------------------------------------------------- |
| Left splitter                                   | shell:723-733                                                     | b     | Changes `leftWidth` (read only for the mixer width).                                                       |
| Right splitter                                  | shell:339-346                                                     | b     | Changes `rightWidth`, but only while the AI inspector is open. When collapsed, the 28 px strip ignores it. |
| Bottom splitter                                 | shell:808-815                                                     | **c** | `bottomHeight` has 0 layout readers.                                                                       |
| Rack "Code" Draggable → right/bottom DragTarget | hardware_device_rack_strip.dart:161; shell:671; right_inspector:9 | b     | The only real docking interaction: it moves the code drawer.                                               |
| Floating card ✕                                 | window_stage_manager.dart:96-99                                   | b     | Closes a card that only holds a title and the text "Popped out via ⌥⌘W". **Remove** along with ⌥⌘W.        |

### 2.6 Bottom workbench (summary; full tables in `bottom_panels.md`)

| Panel                          | a                                                                                                                          | b                                                   | c                                                                                                                                                                                               | d                                                       | Verdict                                                                                                  |
| ------------------------------ | -------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------- | -------------------------------------------------------------------------------------------------------- |
| HardwareDeviceRackStrip        | scale, root keys, waveform cycle, Drive/Cutoff/Res/Mix knobs, ADSR handles, EQ② (all with wrong-target and fake-seed bugs) | track pills, Code drag tab, wavetable Y, reverb X   | EQ① (writes a nonexistent `<track>_eq`); empty `onScrubEnd` (rack:157); headers with `onTap: null`; fake mod rings                                                                              | canvas tap = waveform cycle; knobs duplicated 3–5 times | Always shows 5 fixed cards whatever the track contains. Make it a real device chain loaded from the AST. |
| StackedDetailContainer (Dual)  | —                                                                                                                          | mode pills                                          | resize, double-tap and collapse (inside `Expanded`, so `height` is ignored); HUD disabled                                                                                                       | pianoRoll + FX tabs                                     | **Delete.**                                                                                              |
| PianoRollTouchStudio           | ±ST, +Note, cells, keyboard audition, gate, section jump, ruler                                                            | sequence pills, scale lock, ghost notes, lane chips | Pan / Cutoff / MPE lanes (overwrite velocity with a global value)                                                                                                                               | chord stamps always use the root at step 0              | Keep; fix the lanes; reduce the header pills.                                                            |
| DrumMatrixTouchStudio          | ±Hit (`set_drum_euclidean`), step cells (`set_drum_step`)                                                                  | —                                                   | unused `isSelected` field; no pattern selector                                                                                                                                                  | —                                                       | Keep.                                                                                                    |
| SamplerChopStudioPanel         | most controls (via `SampleChopLens` then `loadScript`)                                                                     | —                                                   | fake `amen_chop` preview that silently adds itself to the source; hardcoded catalog; upload is web-only and never sent to Rust (`LoadCustomSampleWav` unused); filter sliders are WebAudio-only | trim sliders vs waveform drag; pads vs waveform tap     | Keep; add an empty state; flatten the 1 vertical + 4 horizontal nested scrollers.                        |
| LiveSectionArrangerPanel (tab) | jump, resize ±4 beats, reorder, duplicate                                                                                  | —                                                   | —                                                                                                                                                                                               | JUMP = matrix scene launch                              | **Fold into timeline section headers; delete the tab.**                                                  |
| LiveFxChainAndPunchInPanel     | remove FX (tapping the chip deletes immediately), +3 quick FX, punch pads, BAKE                                            | intensity slider (WebAudio)                         | static "MASTER 1/2", "64-bit ZDF", fake mini curves                                                                                                                                             | +FX = Module Library                                    | Merge the chain into the rack; move punch pads to a Perform surface.                                     |
| ModuleLibraryBrowserPanel      | spawn/insert                                                                                                               | search, categories                                  | spawns an FX as an instrument when no instruments exist; shows fake categories when empty; "157" hardcoded                                                                                      | +FX in the FX chain                                     | Turn it into the rack's "+" picker / left browser.                                                       |
| XySpringMorphPad               | release with REC armed (bakes linear cutoff while live play is exponential)                                                | REC; live drag (web only)                           | live drag on native                                                                                                                                                                             | knobs, EQ②                                              | Move to the Perform surface; make the assignment real or drop the "Assignable" label.                    |

### 2.7 Right inspector, dialogs, code drawer, embed, mobile (summary; full tables in `inspector_mobile.md`)

| Panel                             | a                                                                             | b                       | c                                                                                                                                                                         | d                                   |
| --------------------------------- | ----------------------------------------------------------------------------- | ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------- |
| MusicalConflictAuditionCard       | —                                                                             | Audition A/B            | Keep A/B (`resolve_musical_conflict` has no Rust handler); the field schema doesn't match, so the cards never appear                                                      | —                                   |
| AgentMutationPanel                | Commit (but always writes a hardcoded `clap.euclid(N,8)` + `.play([chord])`)  | Density/Tension sliders | Audition (`preview_style_mutation` is not a Rust command); Humanize and Syncopation unused; Reset                                                                         | —                                   |
| AiCoProducerDrawer                | SEND → `run_co_producer_agent` → agy-bridge (real LLM)                        | —                       | reply text dropped (`text` vs `reply`, `ffi_workspace_ext.rs:490-504`); mode pills ignored (system prompt hardcoded to Compose, `agent_tools.rs:876`); Enter doesn't send | ✕ = AI pill                         |
| RemoteVstPluginViewport           | 4 knobs (= rack setters)                                                      | tier badge              | painted fake GUI (4 hardcoded YCoCg triplets, `framePacket` never passed); pointer forwarding drives the XY pad with values outside the setter's range                    | knobs duplicate the rack            |
| CollabSessionDialog               | Join (in-process), Save Snapshot                                              | —                       | the WebSocket is never reconnected                                                                                                                                        | Save Snapshot vs Create JJ Snapshot |
| PresetBrowserDialog               | Load                                                                          | filters                 | —                                                                                                                                                                         | —                                   |
| Code drawer                       | editor, format, completions, tag chips, scrub; "+ Track" (`spawn_track_file`) | track tabs              | completions always edit main.tona; "+ Track" always creates `0N_lead.tona`                                                                                                | Eval pill                           |
| WebEmbedPlayerCard                | Play, stem mute/solo, Fork                                                    | —                       | synthesized visualizer; "60 FPS GPU" / LUFS labels                                                                                                                        | —                                   |
| Phone pads / thumb mixer / drawer | pads → `auditionNote`; thumb faders and mutes; drawer sliders                 | tab bar                 | BANK B and ROLL chips (`_activeBankIndex` and `_rollRate` never read); bypass switches with hardcoded IDs; fake pad names; "-11LU"                                        | drawer = rack knobs                 |
| TonaVideoStageDeckPanel           | —                                                                             | —                       | **not reachable** (only built in tests); no frame or texture path; no `RenderVideoStageFrame` command in Rust                                                             | —                                   |

### 2.8 Approximate tally

About 210 interactive controls were reached in the rendered desktop, tablet and phone trees:

- About 45% are **a**, but on native none of them is audible, and roughly a third of those have wrong-target or fake-seed bugs.
- About 25% are **b**.
- About 18% are **c**.
- About 12% are **d**, which overlaps with the other classes.

The user's impression that "most of the UI does nothing" is accurate for desktop.

---

## 3. Clutter: removal and merge plan

### 3.1 Remove outright (dead, fake, or misleading)

- **Legacy shell:** `main.dart` lines 57-796 (`TonaStudioApp` / `TonaStudioWorkbenchScreen` and their private widgets). Point the remaining tests at `TonaLiveStudioApp`.
- **Layout controls:** the 5 workspace-preset chips; `WindowStageManager`'s floating card; `popOutFloatingWindow` and ⌥⌘W; the bottom splitter (or make it actually work); the "RIGHT DOCK ZONE" strip, replacing the collapsed state with 0 px plus a toggle.
- **Panels:** the `Dual` pill and `StackedDetailContainer`; the `LiveSectionArrangerPanel` tab (move resize, reorder and duplicate into section headers); `RemoteVstPluginViewport` (hide until a real frame stream exists); `TonaVideoStageDeckPanel` (unreachable); `LiveTelemetryVisualizerBar` (dead).
- **Fake data:** the tablet fake-peer bar (show it only with real peers; avatar heads are fine then); the Sync pill's fake peers and Link toggle; the session-matrix follow-action chips; the timeline role pill (the server should assign roles); phone BANK B and ROLL; fake sampler demo data; the "64-bit ZDF", "MASTER 1/2", "60 FPS GPU", "157", "-11LU" and "Outputs 3/4" labels.
- **Dead flags and shortcuts:** `toggleLeftBrowser` and `toggleMidiLearnOverlay` (flags never read) and their shortcuts, unless the left browser is built (see §3.3).

### 3.2 Merge

- **Mixers:** keep one `InPlaceArrangementMixer`, as track headers inside the timeline (Ableton-style). Collapse the Mixer and Console pills into one Mixer toggle. Delete the shell-level C1 and C3 placements.
- **Arrangement views:** Timeline ⇄ Session (Tab). Drop the tablet side-by-side layout and use Tab there too. Section headers carry jump, morph, resize, reorder and duplicate.
- **Device editing:** merge HardwareDeviceRackStrip and LiveFxChain into one **Device Chain** loaded from the selected track's AST pipe chain (`DockingLayoutEngine.rewritePipeChainOrder` already exists). Its "+" opens the Module Library. Keep knobs only here; drop the RemoteVst and XY-pad copies of cutoff/res/drive/mix.
- **Performance controls:** move punch-in pads, the XY pad and scene launch into one optional **Perform** view, which on the phone is the default Pads surface.
- **Snapshots:** merge Save Snapshot and Create JJ Snapshot into one button; merge the jj timeline badge and the revision ledger into one History drawer.
- **Code:** remove the Eval pill (live reload already covers it) or make it explicit "Apply" when live reload is off. Keep the Code toggle in one place and drop the rack's draggable Code tab.

### 3.3 Proposed simplified layout (Ableton-like)

```
┌──────────────────────────────────────────────────────────────────────────────┐
│ ▶ ■ ● | 128 BPM 4/4 | 1.1.1 | CPU/peak meter | Session⇄Arrange | ⚙  [avatars]│  ← transport + project status, real peers only
├────────┬────────────────────────────────────────────────────────┬────────────┤
│Browser │  ARRANGEMENT (track headers = mixer strips M/S/vol/pan) │ Inspector  │
│(Module │      or SESSION matrix (Tab)                            │ (optional) │
│Library │  section header row: jump · morph · ±len · dup · drag   │ AI · Collab│
│Presets │  tempo lane (foldable) · automation lanes (A)           │ · History  │
│Samples)│                                                         │            │
├────────┴────────────────────────────────────────────────────────┴────────────┤
│ DETAIL (selected track): [Clip ▸ Piano Roll | Drums | Sampler]  [Device Chain]│  ← Shift+Tab switches
│                           [</> Code] (opens the code view in this same pane)  │
├──────────────────────────────────────────────────────────────────────────────┤
│ Info HUD (hover text · active file · status banner merged here)               │
└──────────────────────────────────────────────────────────────────────────────┘
```

- **Top bar:** at most 8 items. Prefs goes into the ⚙ menu along with Presets, Share/Session, Fork and Export.
- **Left:** a browser that is genuinely toggleable, finally consuming `leftBrowserVisible`. It replaces the Module Library tab and the Preset dialog.
- **Center:** arrangement or session view with integrated mixer headers.
- **Bottom:** clip editor or device chain for the **selected** track, with the code editor as a third mode.
- **Right inspector:** optional, and collapsed to 0 px. AI, Collab and History only.
- **Status:** merge the banner strip into the HUD, so there is one status line and the layout doesn't jump.
- **Keep the character:** avatar heads for real peers, semantic track colors, M/S/R state badges and the jj revision badge.
- **Drop the noise:** duplicate pills, triple headers ("MULTITOUCH SPLIT", "RIGHT DOCK ZONE"), and nested horizontal-in-vertical scrollers (sampler, arranger rows, FX pane).
- **Phone:** Pads (Perform), Arrange (real timeline, not the arranger list), Clip, Devices, Code, and a **More** sheet for AI, Collab, Presets and Prefs.

---

## 4. Preferences matrix

**Flow:** the modal edits a draft, and Save calls `controller.updatePreferences` (`tona_studio_sampler_part.dart:421-444`). That method:

1. maps the theme preset into `themeManager`;
2. shows a banner claiming the driver, sample rate and buffer size were applied;
3. sends `save_preferences` with **only 4 fields** (keymap_profile, theme_preset, sample_rate, buffer_size).

**Persistence:**

- Rust stores that 4-field JSON in `StudioProjectMetadata.preferences_json` (`ffi_studio_events.rs:769-772`), i.e. in the **jj project tree** (`project_meta.json`, `studio_state.json`). That means **project scope, synced to collaborators**.
- **Nothing reads it back.** `_preferences` is only assigned at controller:88 (defaults) and sampler_part:422.
- No SharedPreferences or local file is used.
- **Result:** every restart starts from defaults.

**Audio settings:**

- The engine is created at a fixed 44100 Hz (`app_constants.dart:42`, `tona_rust_bridge.dart:27`), while Preferences shows 48000 Hz.
- There are no SampleRate, BufferSize or output-device commands in `StudioBridgeRequest`.
- There is no device enumeration: driver, sample-rate, buffer and routing lists are hardcoded, and the same list is shown on every OS.

| Tab       | Setting                                                                 | Persisted                             | Consumed?                                                                                  | Affects audio/device? | Should be                       |
| --------- | ----------------------------------------------------------------------- | ------------------------------------- | ------------------------------------------------------------------------------------------ | --------------------- | ------------------------------- |
| display   | uiScale                                                                 | memory only                           | NO (and the dropdown shows 75% for the 1.0 default)                                        | no                    | device                          |
| display   | knobDragMode                                                            | memory                                | NO                                                                                         | no                    | user                            |
| display   | frameRate                                                               | memory                                | NO                                                                                         | no                    | device                          |
| display   | doubleClickReset                                                        | memory                                | NO                                                                                         | no                    | user                            |
| display   | touchGestures                                                           | memory                                | NO                                                                                         | no                    | device                          |
| display   | useTabKeyNavigation, enableHardwareAcceleration (no editor)             | memory                                | NO                                                                                         | no                    | user / device                   |
| display   | keymapProfile                                                           | memory + jj project meta (write-only) | NO (`setProfile` never called)                                                             | no                    | user (+ device override)        |
| theme     | themePreset                                                             | memory + jj project meta (write-only) | YES, partial (`ThemeData` + 49 themed refs)                                                | UI                    | user                            |
| theme     | highContrastText, trackColorAutoCycle (no editor)                       | memory                                | NO                                                                                         | no                    | user                            |
| audio     | driver                                                                  | memory                                | banner + broken test tone only                                                             | no                    | device                          |
| audio     | sampleRate                                                              | memory + jj meta                      | banner only; engine fixed at 44.1 kHz                                                      | **should be, isn't**  | device (render rate: project)   |
| audio     | bufferSize                                                              | memory + jj meta                      | banner only; slider can't reach 128 or 256                                                 | **should be, isn't**  | device                          |
| audio     | exclusiveMode, channelRoutingMatrix                                     | memory                                | NO (matrix not cleared by Reset)                                                           | should be             | device                          |
| audio     | use64BitSumming, enabledIn/OutChannels (no editor)                      | memory                                | NO                                                                                         | —                     | device                          |
| audio     | _(missing)_ output and input device id                                  | —                                     | —                                                                                          | —                     | device                          |
| midi      | enableAbletonLink, enableMpe                                            | memory                                | NO                                                                                         | —                     | device                          |
| midi      | linkStartStopSync, sendMidiClock (no editor)                            | memory                                | NO                                                                                         | —                     | device                          |
| midi      | _(missing)_ MIDI input/output ports                                     | —                                     | no `requestMIDIAccess`, no midir path                                                      | —                     | device                          |
| workspace | compression                                                             | memory                                | NO                                                                                         | —                     | user                            |
| workspace | projectDir (`~/TonaProjects`, tilde never expanded)                     | memory                                | NO                                                                                         | —                     | device                          |
| workspace | autoSnapshotJj                                                          | memory                                | NO                                                                                         | —                     | user                            |
| workspace | CAS dedup                                                               | memory                                | NO                                                                                         | —                     | user                            |
| workspace | mmap streaming                                                          | memory                                | NO                                                                                         | —                     | device                          |
| plugins   | sandbox, remoteVst, guiStreamMode                                       | memory                                | NO                                                                                         | —                     | device                          |
| plugins   | vst3SearchPath (`/usr/lib/vst3:~/.vst3`, Linux-only, shown on every OS) | memory                                | NO                                                                                         | —                     | device                          |
| warp      | defaultWarpAlgorithm                                                    | memory                                | NO                                                                                         | —                     | user default + project override |
| warp      | launchQuantization                                                      | memory                                | NO (the session matrix uses its own local `_quantize`)                                     | —                     | project                         |
| warp      | metronomeVolumeDb, countInBars (no editor)                              | memory                                | NO                                                                                         | —                     | user                            |
| collab    | backendMode                                                             | memory                                | read once at boot, web only; saved prefs never loaded, so effectively dead                 | —                     | device                          |
| collab    | customServerHttpUrl / WsUrl                                             | memory                                | NO (the bridge uses `AppConstants` 127.0.0.1:3000)                                         | —                     | user                            |
| collab    | defaultSessionRole                                                      | memory                                | NO; the client can pick Owner itself                                                       | —                     | **server-authoritative**        |
| collab    | agentRoomPolicy                                                         | memory                                | NO                                                                                         | —                     | project                         |
| collab    | autoFork                                                                | memory                                | NO                                                                                         | —                     | user                            |
| agent     | endpointUrl (`http://127.0.0.1:8642`)                                   | memory                                | modal-only `/v1/models` discovery (`dart:io`, so it fails on web; runs on every keystroke) | —                     | user                            |
| agent     | modelName (`auto`)                                                      | memory                                | NO (the dropdown shows the first model while `auto` is stored)                             | —                     | user                            |
| agent     | autoGenerateAudition, streamTokenSpeed                                  | memory                                | NO                                                                                         | —                     | user                            |

**Summary:**

- 46 fields: 1 consumed (theme, partially), 0 restored after restart, 0 reaching the audio engine.
- 13 fields have no editor.
- 4 fields are written to project scope, which is the wrong scope for sample rate, buffer size and keymap.

**Hardcoded endpoints:**

- `app_constants.dart:25,39`: `http://127.0.0.1:3000` / `ws://127.0.0.1:3000`.
- `studio_preferences_models.dart:685,720`: agent `http://127.0.0.1:8642`.
- Collab URL defaults (`models:568-619`), unused.
- No model codenames are hardcoded.

**Prefs actions that fail on native while the banner claims success:**

- Test tone: Rust expects `set_calibration_test_tone`.
- Export `.tona`: Rust calls it `export_seekable_tona_bundle_v3`.
- Export `.als` and `.mid`: no Rust handler.

**Silent fallbacks** (against the "fail loudly" rule):

- `AudioDriverKind.fromString` falls back to webAudio.
- `firstWhere(orElse:)` throughout `fromJson`.
- Dropdowns fall back to `items.first`.

**Recommended storage split:**

- **Device:** a local file under the app support directory, keyed by host, never synced. Holds audio, MIDI, display, plugins, projectDir and backendMode.
- **User:** a synced user profile. Holds theme, keymap, agent settings, collab URLs and display name.
- **Project:** `project_meta.json` in jj. Holds tempo, time signature, launch quantization, warp override, agentRoomPolicy and render sample rate.
- **Session:** role assigned by the server.

---

## 5. Keymap status

Mechanics: `_buildKeyChord` (shell:81-132) builds the chord, `keymapController.resolveShortcut` resolves it (shell:156), and a switch dispatches it (shell:160-233).

- **Profile never applied:** the `abletonLive12` profile is always active. `setProfile` and `bindCustomShortcut` are only called from tests. The FL, Pro Tools, Bitwig and Tona Pro profiles are dead config.
- **Shift is dropped:** Shift+letter turns into the bare letter, so Shift+R also reverses.
- **Unmapped keys:**
  - Plain digits.
  - F G H I K N O T X Y Z, Minus, arrows, Delete, Esc and Enter are never produced.
  - So there is **no undo, save or delete shortcut**.
- **Meta and Control conflated:**
  - On macOS, ⌘M (MIDI Learn) clashes with system Minimize.
  - On Windows, AltGr is reported as Ctrl+Alt, so AltGr+letters toggle drawers.
- **Focus bug 1 (reproduced):**
  - The global `Focus` sits below `DefaultTextEditingShortcuts`, so keys typed in the code editor or other text fields reach the global handler first.
  - Effects: Space plays, `a` toggles automation lanes, `v/b/c/s/w` switch tools, `r` **edits the source** (appends `.reverse()`), Tab switches views.
- **Focus bug 2 (reproduced):**
  - After focusing a text field and then clicking the canvas, focus is left on the route scope, above the global `Focus`.
  - **All shortcuts stop working until reload.**

| Action                  | Chord       | Effect                                                                | Status                                                         |
| ----------------------- | ----------- | --------------------------------------------------------------------- | -------------------------------------------------------------- |
| togglePlayPause         | Space       | transport                                                             | WORKS (web; native is silent), but hijacks Space in the editor |
| continueAtCursor        | Shift+Space | same as Space                                                         | MISLEADING                                                     |
| toggleGlobalRecord      | F9          | arms XY-pad baking only                                               | MISLEADING                                                     |
| captureRetroactiveMidi  | ⇧⌘C         | writes `.play([...])` from on-screen auditions                        | WORKS (limited)                                                |
| toggleLoop              | ⌘L          | `seekToBeat(0)`; there is no loop                                     | MISLEADING                                                     |
| switchArrangeSession    | Tab         | timeline ⇄ matrix                                                     | WORKS (UI); hijacks Tab                                        |
| switchClipDevice        | ⇧Tab        | pianoRoll ⇄ FX tab                                                    | WORKS (UI)                                                     |
| toggleDualStackedDetail | ⌥⌘D         | Dual                                                                  | WORKS (UI); the panel itself should be removed                 |
| toggleInPlaceMixer      | ⌥⌘M         | mixer                                                                 | WORKS (UI)                                                     |
| toggleBrowser           | ⌥⌘B         | `_leftBrowserVisible`, which is never read                            | BROKEN                                                         |
| toggleCodeDrawer        | ⌥⌘C         | code drawer                                                           | WORKS (UI)                                                     |
| toggleCoProducerAi      | ⌥⌘P         | inspector                                                             | WORKS (UI)                                                     |
| popOutFloatingWindow    | ⌥⌘W         | empty in-app card                                                     | MISLEADING (remove)                                            |
| toggleAutomationLanes   | A           | lanes                                                                 | WORKS                                                          |
| toolPointerSelect       | V           | select                                                                | WORKS                                                          |
| toolPencilDraw          | B           | adds an automation point                                              | WORKS (automation only)                                        |
| toolRazorSplit          | C, ⌘E       | split on tap                                                          | WORKS                                                          |
| toolSlipContent         | S           | dragging already slips with every tool                                | MISLEADING                                                     |
| toolWarpMarker          | W           | `'warp'` handled nowhere                                              | BROKEN                                                         |
| duplicateSelection      | ⌘D          | always duplicates section 0                                           | MISLEADING                                                     |
| consolidateToVstem      | ⌘J          | makes a collab snapshot                                               | MISLEADING                                                     |
| quantizeToGrid          | ⌘U          | appends `.quantize(grid: 1/16)` to the selected instrument, or `lead` | WORKS (partial)                                                |
| reverseSampleClip       | R           | reverses step 0, or appends `.reverse()`                              | MISLEADING                                                     |
| narrowGrid / widenGrid  | ⌘1 / ⌘2     | view zoom at x=0; grid unchanged                                      | MISLEADING                                                     |
| toggleTripletGrid       | ⌘3          | snap step 1/3                                                         | WORKS (snap only)                                              |
| toggleMagneticSnap      | ⌘4          | snap on/off                                                           | WORKS                                                          |
| toggleMidiLearn         | ⌘M          | flag never read                                                       | BROKEN                                                         |
| zoom presets            | ⌥1–5        | 32–512 px/beat                                                        | WORKS                                                          |

**Totals:** 30 rows. 16 work (several only partially or UI-only), 10 are misleading, 3 are broken, and the 4 alternative profiles are dead. Every row is affected by the two focus bugs.

**Fix direction:**

- Register shortcuts with `HardwareKeyboard.instance.addHandler`, or place the `Shortcuts`/`Actions` above `MaterialApp` and skip keys while an `EditableText` has focus.
- Map Cmd vs Ctrl per platform instead of treating them as the same key.
- Add ⌘Z/⌘⇧Z (jj undo/redo), ⌘S (snapshot), Delete and Esc.
- Load and save the keymap at **user** scope.

---

## 6. Priority fix list

1. **Native audio output.** Add a cpal output stream in the FFI instance, or route `render_live_block` to a device. Make the device, sample rate and buffer size real device-scoped settings with enumeration.
2. **Keymap focus.** Fix both focus bugs and stop shortcuts firing inside text fields.
3. **Protocol mismatches.** Fix them so they fail loudly (`play_test_tone`, exports, `preview_style_mutation`, `resolve_musical_conflict`, `jj_checkout_revision.target_rev`, conflict schema, agent `text`/`reply`). Add a Dart↔Rust protocol contract test generated from `StudioBridgeRequest`.
4. **Device rack.** Load values from the AST per selected track. Remove the `'lead'`, `chorus` and `_eq` fallbacks. Look up parameters by owner.
5. **Preferences persistence.** Persist per scope (device file, user profile, project jj). Load at boot. Apply theme, keymap, uiScale and backend endpoints.
6. **Remove clutter.** Delete the dead or fake UI listed in §3.1 and the legacy `main.dart` shell.
7. **Simplify the layout.** Consolidate into the §3.3 layout: one mixer, Timeline ⇄ Session, Device Chain + Clip detail, optional inspector.
