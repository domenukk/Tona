# Tona Flutter Studio — Arrangement Timeline Audit (read-only)

Repo: `tona` @ `26bd295c`. Paths below are relative to the repo root.
`FS` = `tona/lib/src`, `VS` = `crates/tonalang/src`.

## TL;DR — root causes

| Symptom                                      | Root cause                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| -------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Moving a clip doesn't change the sound       | **No audio path reads clip start/length.** In Rust, `.clip(at:, dur:)` only writes `clip_at`/`clip_dur` node params. Nothing outside the evaluator reads them, and the call never moves notes (`VS/evaluator/methods/sampler.rs:357-462`). On web, the JS lookahead sequencer loops lens patterns and never looks at clips (`FS/core/bridge/web_audio/web_audio_driver.dart:217-345`, `web/tona_audio.js:671-767`). On native desktop there is **no audio output at all**: the web-audio driver is a no-op stub and `tonalang` has no cpal/device backend. |
| Resize moves at ~half speed                  | **Web/HTTP path race.** Every drag frame (a) mutates the Dart list, (b) rewrites source and calls `loadScript`, which **clears the clip cache** and sends an async `load_script`, and (c) sends an async `dispatch_studio_event`. When the stale responses come back, `_syncTimelineAndMetadataFromRust` overwrites the clip list. Each later incremental `delta` is then added to a stale base, so every other delta is lost. With a 1-frame round trip you get exactly ½ speed. The pixel↔beat math itself is consistent (1:1).                         |
| Split / duplicate / length change don't show | Three things fight each other: **two clip-ID schemes** (Dart `kick_c1`, Rust `kick_intro`), **re-derivation from sections that brings the original full-length clip back**, and **prefix-matching statement replacement** that overwrites the wrong `.clip` line. There are also hard **32-beat clamps** and `num.clamp` **ArgumentErrors** when lower > upper.                                                                                                                                                                                            |
| Clips overlap freely                         | No overlap resolution anywhere (Dart or Rust).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| No scroll/zoom                               | The timeline is hard-coded to `_totalTimelineBeats = 32` and stretched to the `LayoutBuilder` width. `ViewportZoomController` exists, but the timeline never reads it.                                                                                                                                                                                                                                                                                                                                                                                     |
| Tests pass anyway                            | They check only the _direction_ of change and that the source _contains a string_. They never check magnitude, overlap, audio, or what is visible on screen. Tests also run on the synchronous native FFI path, where the race can't happen.                                                                                                                                                                                                                                                                                                               |

---

## 1. Data model & ownership — there is no single source of truth

There are **five** separate copies of "the arrangement":

1. **Dart cache** `TonaStudioController._trackArrangementClips: Map<String, List<ArrangementClipBlock>>` (`FS/core/bridge/tona_studio_controller.dart:189`). Every UI handler mutates it in place.
   - `ArrangementClipBlock` (`FS/core/bridge/tona_studio_arrangement_part.dart:65-140`) holds `startBeat`, `lengthBeats`, `loopLengthBeats`, fades, gain, slip, curve, automation points and preview steps. All units are **beats**.
2. **Dart fallback derivation** `_deriveClipsFromScriptAndLens` (`tona_studio_arrangement_part.dart:814-933`). It builds one clip per `lens.sections` entry with id **`${trackId}_c${i+1}`** (:877). Then it regex-parses `trackId.clip(...)` (:837-840, :893-931). Unmatched ids are assigned `'${trackId}_c${derivedClips.length + 1}'` (:909), and everything is clamped to `[0,31]`/`[1,32]` (:913-924). `clipsForTrack` uses this whenever the cache is empty (:537-547), which happens after every `loadScript` because of `_trackArrangementClips.clear()` (`tona_studio_controller.dart:567`).
3. **Rust metadata** `StudioProjectMetadata.arrangement_clips: BTreeMap<String, Vec<StudioArrangementClipState>>` (`VS/ffi_studio_state.rs:179`). Units are **bars, 1-based** (`start_bar`, `length_bars`). It is sent to Dart in every `DocumentUpdated.studio_state`, and Dart **replaces** its cache wholesale per track (`FS/core/bridge/tona_studio_deeplink_jj_part.dart:696-771`, line 770).
4. **Rust derivation** `extract_clips_from_source_for_track` (`VS/ffi_clip_derivation.rs:312-548`). It builds one clip per section with id **`{track_id}_{section_slug}`** (:352), plus a special `_fill` clip (:359), then applies explicit `.clip(...)` calls. Unmatched ids become `{track_id}_clip_{idx}` (:514). It is called by:
   - `sync_arrangement_clips_from_source` on **every `load_script`**, via `apply_new_source_and_persist` (`VS/ffi_studio_state.rs:660`). This **throws away** all metadata edits that aren't expressed as `.clip(` at/dur/offset. `.clip_fade`, `.clip_gain` and `.clip_mute` are ignored by the derivation, so fades, gain and mute reset to their defaults.
   - `ensure_track_clips_populated_for_source` (`VS/ffi_workspace_ext.rs:161-179`) when a track's list is empty.
5. **`.tona` source**: `.clip(id: #x, at: N.beats, dur: M.beats)` lines that both sides append at the end of the file (Dart: `_appendOrReplaceStatementInScript`, `FS/core/bridge/tona_studio_collab_tracks_part.dart:216-245`; Rust: `append_or_replace_statement_in_source`, `VS/ffi_studio_state.rs:620-647`).

There is also a **sixth, unused** clip model: `TimelineAudioClipData` + `SampleTimelineClipView` (`FS/features/arranger/sample_timeline_clip_view.dart`). It has its own correct `pixelsPerBeat` math, but the app never instantiates it. Only tests and `splitTimelineClipAtBeat` (`tona_studio_collab_tracks_part.dart:126-135`) use it. That is dead UI code.

**Verdict:** state is duplicated and ownership is split. Dart writes optimistically, Rust overwrites, and both re-derive from the source with _different_ ID schemes and _different_ rules. Section-derived clips are always rebuilt from `lens.sections`, so they can't be deleted, shortened or split permanently.

---

## 2. Edit path end-to-end, and whether `.clip(...)` affects audio

### 2a. Dart → controller → source/event

The two transport modes behave differently (`FS/core/bridge/tona_rust_bridge.dart:64,78-107`):

- **Native FFI** (`bridge.isNativeFfiBound == true`, desktop with `libtonalang.so`): handlers **only** send a `dispatch_studio_event` (sync). Rust appends the `.clip` statement.
- **Web / HTTP** (`tona-server :8089`, `isNativeFfiBound == false`): handlers do **both**. Dart appends the statement and calls `loadScript`, which clears the cache and sends an async `load_script`. Then Dart sends an async `dispatch_studio_event`. The **same mutation is applied twice** on the server, through two different code paths, in two racing HTTP requests.

| UI action                            | Handler                                                      | Controller                                                                                                                                                 | Dart-emitted stmt (web only)                            | Rust event / stmt                                                                                                                                                         |
| ------------------------------------ | ------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Drag header                          | `arrangement_clip_painters.dart:312-316`                     | `moveArrangementClip` (`tona_studio_interactive_curves_part.dart:24-67`)                                                                                   | `t.clip(id: #c, at: X.beats, dur: L.beats)` (:35-39)    | Sends **`trim_arrangement_clip`**, not `move_arrangement_clip` (:41-47). `MoveArrangementClip` (with quarter-bar rounding, `ffi_studio_events.rs:295-317`) is never used. |
| Drag-end snap                        | `arrangement_clip_painters.dart:317-319`                     | `snapArrangementClipToGrid` (`…curves_part.dart:71-93`)                                                                                                    | none                                                    | **none.** Snap is local only and gets overwritten by the next Rust sync.                                                                                                  |
| Right/left trim                      | `arrangement_clip_painters.dart:239-246`, `202-209`          | `trimArrangementClipEnd/Start` (`tona_studio_arrangement_part.dart:669-697`, `637-666`)                                                                    | `t.clip(id:#c, at, dur)`                                | `TrimArrangementClip` (`ffi_studio_events.rs:270-294`) → `t.clip(id:#c, at:.., dur:..);`                                                                                  |
| Slip (pointer tool body drag)        | `arrangement_clip_painters.dart:90-105`                      | `slipArrangementClipContent` (:700-732). It also _rotates preview steps by one per drag frame_ (:707-711), so the visual has nothing to do with the delta. | `t.clip_slip(...)`                                      | `SlipArrangementClip`                                                                                                                                                     |
| Fade                                 | `:134-141`, `:168-175`                                       | `updateArrangementClipFadeIn/Out` (`…curves_part.dart:96-185`)                                                                                             | `t.clip_fade(...)`                                      | `UpdateClipFade`. Note Rust clamps fades to `length_bars * 2.0` = half the length in beats (`ffi_studio_events.rs:355`).                                                  |
| Split (double-tap / razor / toolbar) | `:59-72`, toolbar `center_arrangement_timeline.dart:189-196` | `splitArrangementClipAtBeat` (`tona_studio_arrangement_part.dart:550-599`)                                                                                 | **Two `t.clip(at:, dur:)` lines with no id** (:583-586) | `SplitArrangementClip` (`ffi_studio_events.rs:215-269`) → `_L`/`_R` with ids                                                                                              |
| Duplicate                            | `arrangement_clip_painters.dart:395-399`                     | `duplicateArrangementClip` (:735-766)                                                                                                                      | `t.clip(id: #c_dupN, …)`                                | `DuplicateArrangementClip` (:410-440)                                                                                                                                     |
| Mute                                 | `:365-367`                                                   | `toggleArrangementClipMute` (`…curves_part.dart:240-277`)                                                                                                  | `t.clip_mute(...)`                                      | `SetClipMuted`                                                                                                                                                            |

After the event, Rust appends the statement, re-lexes the lens, recompiles and calls `runtime.load_graph(graph, true)`. It then persists the full JSON state to disk and takes a jj snapshot, **on every pointer-move frame** (`ffi_studio_events.rs:1028-1053`, `ffi_studio_state.rs:554-602`). On native this blocks the UI thread synchronously; on web it makes HTTP round trips slow, which makes the race below worse.

### 2b. Does `.clip(...)` change audio in Rust? **Effectively no.**

`eval_timeline_clip_method` (`VS/evaluator/methods/sampler.rs:198-513`):

- **`.clip(at, dur)`** (default arm, :356-510):
  - writes `clip_at`, `clip_dur`, `clip_offset`, `clip_gain_db`, `clip_fade_*` and `clip_muted` into `node.params` (:402-428). `rg` shows **no consumer** of these keys anywhere in `crates/` outside this file.
  - **It never moves, removes or time-shifts existing note events.** Note events are scheduled by the section blocks (`#intro 4.bars { … }`) at `current_loop_offset = prev_offset + start_beat` (`VS/evaluator/expressions/sections_and_instantiation.rs:325-397`), and they stay where they are.
  - If the `[at, at+dur)` window has **no** events for that target, it pushes a **placeholder `note_on` C4 (261.63 Hz, note 60)** (:436-462). Dragging a clip into an empty region adds a C4 blip there, and the original notes keep playing.
  - Gain/fade automation events are only scheduled if `gain`/`fade_in`/`fade_out` are passed. Dart and Rust never pass them in `.clip(...)`.
- **`.clip_fade` / `.clip_gain` / `.clip_mute`** (:221-355) use `current_at`/`current_dur` read from the node's `clip_at`/`clip_dur`. Those params are a **single per-node slot**, overwritten by whichever `.clip(...)` line ran _last_ (any clip id). So a fade/gain/mute applies to the **wrong window**. `clip_mute` removes events in that window, and `clip_gain` writes node-global `gain` (:318-319).
- Ordering: the appended `.clip` lines run after the section blocks, so the windows are usually non-empty and `.clip` is a no-op apart from params.

**Conclusion:** only clip **mute** (and roughly gain/fade) can change sound, and only for a window that is usually wrong. **Move, trim, split and duplicate never change what notes play or when.**

### 2c. Web audio path (what the user actually hears)

- `web/tona_audio.js` (lookahead scheduler, `:671-767`, `:874-892`) plays `activeSchedule.drums/synths/samplers` patterns modulo the pattern length over `totalLoopBeats`. It contains **no clip concept**.
- The schedule comes from Dart `WebAudioStepSequencer.buildLookaheadScheduleJson(lens, activeSection)` (`web_audio_driver.dart:217-345`). It picks patterns whose `sectionName` matches the telemetry's active section; it is not built from the compiled graph or from clips.
- The only clip influence is `SequencerClipWindow` (`web_audio_driver.dart:9-21`, built in `_syncSequencerMixState`, `FS/core/bridge/tona_studio_sampler_part.dart:942-978`). In the lookahead path, `resolveInstrumentMix(id)` is called **without `atBeat`** (:258, :285, :313), so `beatToCheck = 0.0` (:160). The clip that covers beat 0 therefore mutes or gains the **entire track for the entire loop**, and clips elsewhere do nothing. Clip start/length are never used for scheduling.
- `web/tona_rust_worklet.js` (wasm `WasmAudioRuntime` worklet, which would play the Rust compiled events) is **not wired**. No Dart code posts `init_wasm_runtime` or `load_script` to it.
- **Native desktop:** `WebAudioDriverStub` is a no-op (`web_audio_driver_stub.dart`). `main.dart:43` starts `startSixtyFpsTelemetry`, which sets `_useRealtimeClock = true`, so `stepAudioAndCaptureTelemetry` never sends `step_audio_and_capture_telemetry` (`tona_studio_controller.dart:845-884`). `crates/tonalang` has no audio-device dependency. **Native playback is silent.**

---

## 3. HALF-SPEED resize — precise analysis and fix

### 3a. The geometry is _not_ the bug

- Clip layout: `left = startBeat/32 * totalW`, `width = lengthBeats/32 * totalW - 2` (`center_arrangement_timeline.dart:763-784`). `totalW` is the lane `LayoutBuilder` width (:689-692).
- Drag math: `deltaBeats = delta.dx / safeTotalW * totalTimelineBeats` with `safeTotalW = max(timelineTotalWidth, 64)` and `timelineTotalWidth = totalW` (`arrangement_clip_painters.dart:31, 203-205, 240-242, 313-314`). Pixels-per-beat are identical, so the math is 1:1.
- The Rust trim handler doesn't scale either (`ffi_studio_events.rs:285-288`). Bar↔beat conversion is symmetric (`deeplink_jj_part.dart:746-747`).
- So on the **synchronous native path** a resize is 1:1. It is just laggy because of compile + persist + jj snapshot per frame. The tests run there (`target/debug/libtonalang.so` exists), so they never see the bug.

### 3b. The real bug on the web/HTTP path: stale-response overwrite

Per `onHorizontalDragUpdate` frame _n_, `trimArrangementClipEnd` (`tona_studio_arrangement_part.dart:669-697`) does this:

1. `newLen = list[idx].lengthBeats + δn`; `list[idx] = …` (local).
2. `_appendOrReplaceStatementInScript(stmt)` → `loadScript` → `_trackArrangementClips.clear()` + async HTTP `load_script` (`tona_studio_collab_tracks_part.dart:240-244`, `tona_studio_controller.dart:559-590`, `:940`).
3. `dispatchStudioEvent` → async HTTP `dispatch_studio_event` (`tona_studio_controller.dart:929-941`).
4. When each response arrives, `_applyBridgeResponse` → `_syncFromRustStudioState` → **`_trackArrangementClips[tid] = parsedClips`** (`deeplink_jj_part.dart:770`). This replaces the base with the server's value from frame _k < n_.

Each delta is **relative to whatever base is in the cache**. With a one-frame round trip:

```
u1: S=δ1            → R1(δ1)
u2: S=δ1+δ2         → R2;  R1 lands: S=δ1
u3: S=δ1+δ3         → R3;  R2 lands: S=δ1+δ2
u4: S=δ1+δ2+δ4      → R4;  R3 lands: S=δ1+δ3     (jumps back)
u5: S=δ1+δ3+δ5 …
```

Two interleaved chains result, each holding about half the deltas: **≈½ speed plus jitter**. With a k-frame lag the speed is about 1/(k+1). The two HTTP requests per frame, and a server that compiles and persists on each one, make the lag worse.

The ID mismatch adds to this. After the first sync, Dart holds Rust ids (`kick_intro`). Each `loadScript` clears the cache, and the Dart-side re-derivation then creates **both** `kick_c1` (from sections) **and** `kick_intro` (from the explicit `.clip` line) until the next response lands. The result is an overlapping ghost clip and the visible clip "snaps back".

### 3c. Exact fix (in order)

1. **Remove the double write on web.** Handlers must not call `_appendOrReplaceStatementInScript` / `loadScript` for clip edits; Rust already appends the statement in `handle_dispatch_studio_event`. Delete the `if (!bridge.isNativeFfiBound) { … _appendOrReplaceStatementInScript … }` blocks in `tona_studio_arrangement_part.dart` (:498-502, :582-587, :649-653, :680-684, :716-720, :751-755, :787-791) and `tona_studio_interactive_curves_part.dart` (:34-40, :108-114, :154-160, :203-209, :248-252, :288-294, …).
2. **Use absolute drag math from the gesture start, not incremental deltas on a mutable base.** In `InteractiveArrangementClipCard`, make it stateful:
   - `onHorizontalDragStart`: capture `startGlobalX`, `origStart`, `origLen` and `pxPerBeat`.
   - `onHorizontalDragUpdate`: `newLen = snap(origLen + (globalX - startGlobalX) / pxPerBeat)`, written into a **transient preview** (`controller.previewClipEdit(clipId, start, len)` that only affects rendering).
   - `onHorizontalDragEnd`: send **one** `TrimArrangementClip` (or a new `SetClipBounds { start_beat, length_beats }` in beats) and clear the preview.

   This removes the dependence on what the cache holds mid-drag.

3. **Drop stale responses.** Tag every request with a monotonically increasing `client_seq`. Rust echoes it, or use `revision`. In `_applyBridgeResponse`, ignore `studio_state` from responses older than the latest locally acknowledged mutation, and never let `_syncTimelineAndMetadataFromRust` clobber a clip that has an active drag preview.
4. Throttle live audio-preview updates (if wanted) to one in flight at a time (latest-wins), separate from the commit.

---

## 4. Why split / duplicate / length changes don't show (or don't persist)

1. **Dart split throws for short clips.** `splitBeat.clamp(orig.startBeat + 1.0, orig.endBeat - 1.0)` (`tona_studio_arrangement_part.dart:556-559`) throws `ArgumentError` when `lengthBeats < 2`. `num.clamp` requires lower ≤ upper. The same thing happens in `trimArrangementClipEnd` `.clamp(1.0, 32.0 - orig.startBeat)` (:675-678) for any clip with `startBeat > 31`, i.e. every clip of a song longer than 8 bars. These are gesture-handler exceptions, so nothing visible happens.
2. **The web split emits id-less statements.** `t.clip(at: …, dur: …)` ×2 (:583-586) is always appended because of `!stmt.contains('.clip(at:')` (`tona_studio_collab_tracks_part.dart:223`). Re-derivation then creates _new_ clips `kick_c{N+1}`/`kick_clip_{idx}`. **The original full-length section clip remains**, so you see the original plus overlapping fragments, and every split adds two more permanent lines.
3. **Section clips are always resurrected.** Both derivations unconditionally rebuild one clip per section (`ffi_clip_derivation.rs:348-450`, `tona_studio_arrangement_part.dart:871-891`). Explicit `.clip` lines can only _override_ at/dur of a matching id or _add_ clips; they can never remove or replace one. After a native split (metadata splice, `ffi_studio_events.rs:262`), the next `load_script` (any code edit, preset, undo, …) calls `sync_arrangement_clips_from_source`, which brings back `kick_intro` at full length under the `_L/_R` halves.
4. **Two ID schemes.** Dart uses `${trackId}_c${i+1}` (`tona_studio_arrangement_part.dart:877`); Rust uses `{track_id}_{section}` (`ffi_clip_derivation.rs:352`). An edit made under one scheme doesn't match in the other: Rust's `find_clip_mut` returns `None` and the edit becomes a silent no-op (`ffi_studio_events.rs:21-34`), or Dart adds a duplicate.
5. **Prefix-collision statement replacement.**
   - Dart key `t.clip(id: #kick_c1` (`tona_studio_collab_tracks_part.dart:190-198`) is matched with `startsWith`, searching from the end (:224-229). It therefore also matches `#kick_c1_L`, `#kick_c1_R`, `#kick_c1_dup3` and `#kick_c10`, and editing `kick_c1` overwrites the **dup/split clip's** line.
   - Rust has the same bug: `statement_match_key` → `split_once(',')` + `starts_with`, searching from the start (`ffi_studio_state.rs:604-647`).
6. **Hard 32-beat clamps.**
   - Dart: move `maxStart = 32 - len` (`…curves_part.dart:32`, :81), duplicate `dupStart.clamp(0, 28)` (`tona_studio_arrangement_part.dart:741`), `resizeArrangementClip` clamps to `[0,30]`/`[1,32]` (:627-628), the Dart derivation clamps to `[0,31]`/`[1,32]` (:913-924), and comment pins/tempo clamp to 32 (`deeplink_jj_part.dart:787, 843-844`).
   - Layout: clips beyond beat 32 are pinned to `totalW - 8` (`center_arrangement_timeline.dart:767`), so they pile up at the right edge. The starter song is exactly 32 beats (`#intro 4.bars` + `#drop 4.bars`), so the last clip **can't be extended or duplicated past the end**. Duplicating the drop clip lands at beat 28, on top of itself.
   - Rust: `start_bar`/`length` clamp to 64 (`ffi_studio_events.rs:285-286`).
7. **Local-only changes overwritten.** `snapArrangementClipToGrid` (`…curves_part.dart:71-93`) and `setTrackAutomationCurveShape` (`tona_studio_arrangement_part.dart:487-513`; it mutates every clip but only sends an event for the first) are local. The next `studio_state` sync throws them away.
8. **Fade/gain/mute visuals reset on `load_script`.** The Rust derivation ignores `.clip_fade`, `.clip_gain` and `.clip_mute`, so `sync_arrangement_clips_from_source` resets them (`ffi_clip_derivation.rs:486-545`). On web every edit triggers `load_script`.
9. **Move goes through the trim event.** Dart's move dispatches `trim_arrangement_clip` (`…curves_part.dart:41-47`). If the Dart length is stale, it also overwrites the length.

---

## 5. Overlap handling — none

- There is no collision check in `moveArrangementClip`, `trim*`, `duplicate*` or `split*` (Dart), nor in `plan_arrangement_clip_mutation` (Rust, `ffi_studio_events.rs:205-450`).
- The render order only puts the active clip on top (`center_arrangement_timeline.dart:749-758`).
- **What's needed:** Ableton/Bitwig-style "last placed wins" overlap resolution, done **in Rust**, the single source of truth. For example `fn place_clip(track: &mut Vec<Clip>, new: Clip) -> Vec<ClipEdit>`:
  - an existing clip fully covered by the new one is removed;
  - a partially overlapped one is trimmed at the overlap edge;
  - a straddling one is split into two.

  Return the resolved list. The Dart drag preview should show the resulting cut (ghost) live. Add a property test (LibAFL/Autarkie grammar over edit sequences) asserting the invariant _non-overlapping, sorted, len ≥ min_ after every edit.

---

## 6. Feature matrix vs Ableton/Bitwig

| Feature                                 | Status                                                | Evidence                                                                                                                                                                                                                                                                            |
| --------------------------------------- | ----------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Horizontal scroll                       | **Absent**                                            | Lanes are `Expanded` + `LayoutBuilder`, fit-to-width (`center_arrangement_timeline.dart:685-697`); the only `ListView` is vertical (:75-94)                                                                                                                                         |
| Zoom (buttons / Alt+1..5 / G-H)         | **Broken (no effect on timeline)**                    | `H+` calls `zoomController.zoomHorizontalAtCursor(cursorPixelX: 400.0 …)` (:207-218), but no timeline code reads `pixelsPerBeat`/`scrollBeat` (`FS/core/input/viewport_zoom_controller.dart:101-138`). Shell shortcuts do the same (`live_studio_app_shell.dart:~145-153, 215-226`) |
| Ctrl/Cmd+wheel, pinch, shift+wheel      | **Absent**                                            | No `Listener(onPointerSignal)` / `ScaleGestureRecognizer` in `features/studio`                                                                                                                                                                                                      |
| Bars beyond 8 / song length             | **Broken**                                            | `_totalTimelineBeats = 32` (:38); the ruler always draws 8 bars (`List.generate(8)`, :403); grid has 8 columns (:702); tempo painter hard-codes `/32.0` (`arrangement_clip_painters.dart:564`)                                                                                      |
| Snap-to-grid                            | **Broken**                                            | Only on move drag-end, only locally, lost on sync (`…curves_part.dart:71-93`). Not applied to trim/fade. Grid is fixed at 0.25 or 1/3 beat, with no grid-size selector and no zoom-adaptive grid                                                                                    |
| Playhead                                | Present (wraps at 32)                                 | `currentBeat % 32` (:693-696) while the transport loops at the section end (`tona_studio_controller.dart:862-877`), so they mismatch for songs ≠ 32 beats                                                                                                                           |
| Playhead follow / auto-scroll           | **Absent**                                            | n/a                                                                                                                                                                                                                                                                                 |
| Loop region / brace                     | **Absent**                                            | The "toggleLoop" shortcut just calls `seekToBeat(0.0)` (`live_studio_app_shell.dart` `StudioAction.toggleLoop`)                                                                                                                                                                     |
| Ruler click/drag to seek                | Present (approx.)                                     | `timeline_bar_beat_scrub_ruler` (:385-401). Ruler `x`-origin differs from the lanes by 8 px when the in-place mixer is shown (ruler: `padding 8 + (mixerW-8)`; lane: `mixerW + padding 8`)                                                                                          |
| Clip select                             | Partial                                               | `_activeClipId` single selection, z-order only (`…curves_part.dart:13-20`)                                                                                                                                                                                                          |
| Multi-select / marquee                  | **Absent**                                            | no `selectedClipIds`                                                                                                                                                                                                                                                                |
| Copy / paste / cut                      | **Absent**                                            | no controller API, no `StudioAction` (`FS/core/input/keymap_controller.dart:20-47`)                                                                                                                                                                                                 |
| Duplicate (Ctrl+D)                      | Broken                                                | The header button exists but has the problems in §4. The `duplicateSelection` shortcut duplicates **section 0**, not the selected clip (`live_studio_app_shell.dart` `StudioAction.duplicateSelection`)                                                                             |
| Delete clip                             | **Absent**                                            | no API                                                                                                                                                                                                                                                                              |
| Split at playhead (Ctrl+E)              | **Absent**                                            | Split is only in-half / double-tap / razor; see §4 bugs                                                                                                                                                                                                                             |
| Resize (trim L/R)                       | Broken                                                | §3                                                                                                                                                                                                                                                                                  |
| Move                                    | Broken (visual only, no audio; ½-speed jitter on web) | §2/§3                                                                                                                                                                                                                                                                               |
| Slip                                    | Fake visual                                           | Rotates `previewSteps` by one per frame (`tona_studio_arrangement_part.dart:707-711`); no audio effect                                                                                                                                                                              |
| Fades                                   | Visual only (wrong audio window)                      | §2b                                                                                                                                                                                                                                                                                 |
| Clip gain (vertical drag on body)       | Partial                                               | Same wrong-window issue; vertical drag conflicts with the ListView scroll                                                                                                                                                                                                           |
| Overlap handling                        | **Absent**                                            | §5                                                                                                                                                                                                                                                                                  |
| Undo                                    | Partial                                               | `jj_undo` button (`deeplink_jj_part.dart:122-125`). Every drag _frame_ is its own jj op, so one undo reverts one pixel. Not bound to Ctrl+Z                                                                                                                                         |
| Redo                                    | **Absent**                                            | n/a                                                                                                                                                                                                                                                                                 |
| Track add                               | Partial                                               | Workspace track file button (`add_workspace_track_file_button`) only                                                                                                                                                                                                                |
| Track remove / reorder / rename / color | **Absent**                                            | n/a                                                                                                                                                                                                                                                                                 |
| Clip rename / color                     | **Absent**                                            | `label` is derived; color = track color                                                                                                                                                                                                                                             |
| Keyboard nudge (←/→)                    | **Absent**                                            | n/a                                                                                                                                                                                                                                                                                 |
| Audio follows arrangement               | **Absent**                                            | §2b/§2c                                                                                                                                                                                                                                                                             |

---

## 7. Tests that claim timeline features work, and why they pass

`tona/test/collab_daw_an_ao_ap_aq_verification_test.dart`, test `test_center_stage_multitrack_timeline_row_alignment_and_hardware_device_cards` (:180-395):

- **Right trim** (:269-278): drags −36 px, then asserts only `lengthBeats < before` (direction) and `sourceCode contains 'kick.clip(id: #…'` (string presence). It never checks Δbeats ≈ −36 px / pxPerBeat, so ½-speed passes.
- **Left trim** (:280-289): only `startBeat > before`.
- **Slip** (:291-303): only `slipOffsetBeats != 0` + string presence. No check that the audio content shifted.
- **Duplicate** (:321-327): only `length == before + 1`. No check of position, overlap with the next clip, or survival across a sync / `loadScript`.
- **No split test** of `InteractiveArrangementClipCard` / `splitArrangementClipAtBeat`. `splitTimelineClipAtBeat` (:888) and `test/collab_daw_remaining_tracks_test.dart:254-307` exercise the **unused** `SampleTimelineClipView` static helpers, not the real timeline.
- **No audio assertions.** Tests use `_SilentWebAudioDriver` (:186). Nothing renders the compiled graph and checks note onsets against clip windows.
- **Transport mismatch.** Tests call `TonaRustBridge.open()`, which binds `target/debug/libtonalang.so` synchronously (`tona_native_executor_io.dart:166`). They never hit the async HTTP path where the race lives.
- No zoom/scroll/overlap/32-beat-boundary tests. The `H+` button is never asserted to change clip pixel width.
- Rust: `crates/tonalang/tests/zero_mocks_ssot_e2e_test.rs:58` only checks that clips are _derived_ (not hard-coded). No test asserts that `.clip(at:)` moves `note_on` events.

---

## Recommended architecture (concrete)

1. **One SSOT, in Rust:** an `Arrangement` model in `StudioProjectMetadata`: `tracks: Vec<TrackLane { id, clips: Vec<Clip> }>`, `Clip { id: ClipId(Ulid), source: ClipSource::Pattern{section|pattern ref} | Audio{asset}, start_beats, length_beats, offset_beats, loop_len_beats, gain_db, fade_in, fade_out, muted, color, name }`, all in **beats**. Serialize it into `.tona` as a single canonical block that Rust rewrites atomically, e.g. `arrangement { kick: [clip(#k1, src: #intro, at: 0.beats, dur: 16.beats), …] }`. Stop appending per-edit lines at end-of-file and drop the prefix-matched replacement.
   - Sections produce **default** clips only when a track has no explicit lane. The first edit materializes the lane, after which section derivation is suppressed for that track.
   - Delete `_deriveClipsFromScriptAndLens` (Dart) and `ArrangementClipBlock` mutation in Dart. Dart renders `studio_state.arrangement` read-only plus a transient drag preview.
2. **Audio must schedule from clips.** In the evaluator/compiler, for each clip, take the source pattern's events and emit those in `[offset, offset+length)` (looping by `loop_len`), shifted by `start`. Apply mute/gain/fades as per-clip automation on that window. Remove the placeholder-C4 hack (`sampler.rs:436-462`) and the per-node `clip_at`/`clip_dur` params.
   - Web: drive playback from Rust. Either wire `tona_rust_worklet.js` + `tonband_wasm` (preferred; one implementation), or export `compiled_graph.events` as the JS schedule instead of Dart rebuilding patterns from the lens.
   - Native: add a cpal output in a shared Rust crate so desktop isn't silent.
3. **Edit protocol:** typed events `MoveClip{start_beats}`, `ResizeClip{edge, beats}`, `SplitClip{at_beats}`, `DuplicateClips{ids, to_beats}`, `DeleteClips`, `PasteClips`, `SetClipProps` with Rust-side overlap resolution (§5) and **one jj op per gesture** (commit on drag end). Add a `client_seq` echo so the UI drops stale responses.
4. **Viewport:**
   - Use `ViewportZoomController` (`pixelsPerBeat`, `scrollBeat`) as the only geometry source for the ruler, tempo lane, all clip lanes, playhead and pins. Content width = `songLengthBeats * ppb`, horizontally scrollable with a shared controller.
   - Ctrl/Cmd+wheel and pinch zoom at the cursor; shift+wheel / trackpad pan.
   - A zoom-adaptive grid with a grid-size selector, used for snapping on all edits; playhead follow; loop brace.
5. **Shortcuts:** Ctrl+C/X/V/D, Delete, Ctrl+E (split at playhead), Ctrl+Z / Ctrl+Shift+Z (jj undo/redo), ←/→ nudge by grid, Ctrl+A, marquee multi-select.
6. **Tests that would actually catch this:**
   - Widget test: drag a trim handle by N px and assert `|Δbeats − N/ppb| < ε`, on **both** the native and a fake-async bridge with an injected one-frame response delay.
   - Rust test: compile a script with `kick` in `#intro`, apply `MoveClip` +4 beats, and assert every `note_on` for `kick` shifted by +4 and none remain in the old window.
   - Overlap invariant fuzzing (LibAFL + Autarkie over edit sequences).
   - Zoom test: `H+` changes clip pixel width by ×1.25.
