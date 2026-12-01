# Tona Studio Concept

Status: authoritative for all Flutter studio work. Written 2026-10-05 after a full
end-to-end audit (`docs/audits/2026-10-05/`). Where older design docs in
`docs/design/` disagree with this file, this file wins.

## 0. Where we actually are

The audit found that the studio looks like a DAW but mostly is not one yet.

- **Native Flutter (desktop/mobile) makes no sound.** The FFI library runs the real
  Rust `AudioRuntime` but there is no audio device output. The web-audio driver is a
  stub on native, and the realtime tick never steps the FFI engine.
- **Web plays a JavaScript imitation** (`web/tonband.js`): oscillators fed with
  lens drum/melody patterns, one global filter for all tracks, no effects, no
  sampler. `web/tona_rust_worklet.js` (real Rust DSP in an AudioWorklet) is never
  loaded.
- **The timeline does not affect audio.** `.clip(...)` statements write node params
  that nothing reads. Five copies of clip state (two Dart, two Rust, the `.tona` text)
  disagree, use different ID schemes and overwrite each other. Resize runs at half
  speed on web because stale async responses reset the base value mid-drag. Zoom
  exists but the timeline ignores it and is hard-coded to 32 beats.
- **Tracks and devices are hard-coded.** Five fixed rack cards with literal default
  values, wrong-target writes (`lead` fallback, reverb mix writes `chorus`, EQ
  writes a phantom `<track>_eq` node). No add/delete/rename/reorder for tracks or
  devices.
- **Every knob tick recompiles the whole project**, hot-reloads the graph,
  snapshots all files into jj and rewrites a growing `studio_state.json` (1 MB after
  ~40 edits). On web each tick is a ~100 ms round trip with a ~180 KB response.
  That backlog, plus main-thread scheduling, causes the lag and clicks.
- **About 55% of ~210 controls do nothing useful**: local-only UI state (25%),
  no-ops (18%), duplicates (12%). Fake data is shown (demo peers, "2 Link Peers",
  painted VST mock-up, made-up labels).
- **Shortcuts fire while typing**, and after leaving a text field they stop working
  until reload.
- **The AI "co-producer" is not a chat.** One stateless call per message, a key
  mismatch drops the reply, web always times out (3.5 s), native freezes the UI.
  `@Agent` pins and the mutation panel are keyword templates, not an agent.
- **Collaboration does not work end to end.** Flutter's WS edits are rejected
  (schema mismatch), idle peers never get pushes, roles are not enforced, and
  web clients accidentally share one global server-side project.
- **Preferences are decorative.** 46 fields, none restored on restart, none reach
  the audio engine; 4 are written to project scope (wrong for buffer size/keymap).
- **Tests pass because they test the wrong things**: mostly a legacy shell
  (`main.dart`) that users never see, synchronous native paths only, and
  assertions like "source contains string" or "value got larger".

The concept below fixes the architecture first, then rebuilds the UI on top of it.

## 1. What we are building

A collaborative DAW where the project is plain Tona text.

- You can work entirely in the UI (timeline, piano roll, devices, mixer) and never
  look at code. Every gesture is saved as a readable edit to the `.tona` files.
- You can open the code at any time and edit it; the UI follows.
- Several people can work on the same project at the same time and hear each
  other's changes.
- An AI agent in a chat panel can read and edit the project like another
  collaborator.
- Versions, forks and deep links (`?bar=17&track=lead`) are built on jj.

Targets, in order: **desktop (Linux/macOS/Windows) and web first**, phone as a
performance/sketch surface second.

### Non-goals until the core works

Video stage, remote VST GUI streaming, spatial/binaural output, `.als` export,
LAN/Ableton Link, 128-pad racks, modulation matrix UI. These stay frozen
(`TODO.md` → Frozen) and their UI is removed until the core milestones are done.

## 2. Principles

1. **One source of truth per concern.**
   - Musical content: the `.tona` workspace text.
   - Derived structure (tracks, devices, arrangement, params): Rust lenses computed
     from the text. Dart never derives musical state itself.
   - Ephemeral state (drag previews, playhead, selection, presence): client memory.
2. **Gestures are intents, not text.** The UI sends typed intents (`MoveClips`,
   `InsertDevice`, `SetParam`, ...). Rust validates them against the current AST and
   lowers them to minimal text edits. No Dart regex rewriting of source.
3. **Gesture vs commit.** While dragging, only previews and real-time engine
   parameter updates happen. On release, exactly one intent is committed: one
   revision, one undo step, one jj operation (debounced).
4. **One audio engine, three hosts.** The Rust `tonband` runs in a native audio
   thread (desktop), in an AudioWorklet (web), and headless on the server (offline
   renders/previews only). No second engine in JavaScript.
5. **Nothing fake on screen.** If a feature is not wired end to end, it is not
   shown. No demo peers, no placeholder labels, no success banners for failed
   commands. Failures are shown as errors.
6. **Tests prove what a user would observe.** Rendered audio changes, pixel-accurate
   drags, the mounted shell, the web build. A test that only checks
   "source contains X" is not acceptance.

## 3. Architecture

```mermaid
flowchart LR
  subgraph Client["Flutter client (desktop / web)"]
    UI["UI surfaces<br/>timeline, clip editor, devices, mixer, code, chat"]
    CS["Client store<br/>lenses + ephemeral state"]
    ENG["Audio engine host<br/>native thread or AudioWorklet"]
  end
  subgraph Core["Rust core (tonalang + audio_engine)"]
    INT["Intent handler<br/>validate + lower to text edits"]
    WS["Workspace<br/>.tona files + revision log"]
    LENS["Lenses<br/>tracks, devices, arrangement, params"]
    COMP["Compiler<br/>graph + event schedule"]
  end
  SRV["tona-server<br/>session actor, OT, persistence, agent sessions"]
  JJ["jj<br/>snapshots, forks, deep links"]

  UI -- intents --> INT
  INT --> WS --> LENS --> CS --> UI
  WS --> COMP -- graph swap at quantum --> ENG
  UI -- SetParam during drag --> ENG
  INT <-- commits / ops --> SRV
  WS -- debounced snapshot --> JJ
```

### 3.1 Engine hosts

| Host    | How                                                                             | Notes                                                                        |
| ------- | ------------------------------------------------------------------------------- | ---------------------------------------------------------------------------- |
| Desktop | `cpal` output stream owned by the FFI studio instance, driven by `AudioRuntime` | device, sample rate, buffer are device-scoped settings with real enumeration |
| Web     | `crates/tonband-wasm` in an `AudioWorkletProcessor`, loaded at startup          | graph + schedule posted from main thread; param updates via `MessagePort`    |
| Server  | headless `AudioRuntime` for offline renders (audition, previews, bounce)        | never "renders telemetry nobody hears"                                       |

Rules:

- The audio thread never compiles. Structural changes compile off-thread and swap
  at the next quantum with a short crossfade.
- Parameter changes during gestures go straight to the engine
  (`SetNodeParameter { node, param, value }`) and are smoothed in the module.
- `tonband.js` is deleted once a null test (web render vs `tona-render` offline
  render of the same project) passes within tolerance.
- Master bus always ends in a safety limiter.

### 3.2 Project model

```
Workspace
 ├─ main.tona, tracks/*.tona            (text, the saved form)
 └─ derived by Rust:
     Tracks[]        id, name, color, instrument device, device chain, mixer state
     DeviceChain[]   ordered devices per track (from the routing pipe chain)
     Device          node id, module type, params[] (from ModuleRegistry specs)
     Param           id, unit, min, max, default, taper (lin/log/exp), current value
     Arrangement     clips[] on tracks, in beats; sections/markers; loop region
     Clip            id (ULID), track, start, length, source (pattern ref), offset,
                     loop length, gain, fades, mute, color, name
```

The song timeline is stored as one canonical `song { }` block in `main.tona` (paired with `mix { }` for the mixer table and `live { }` for live clip-launcher follow actions) so it is concise, readable, and diffable:

```tona
song {
    #intro
    #drop x2
    bass  9   #drop  from: 2beats  gain: -3db
    lead  17  #hook  dur: 4bars  loop: 1bar  fade_in: 1beat
    keys  21  _
    lead.cutoff  17: 400hz  25: 4khz
}
```

- `#intro`, `#drop`, `#hook` are named sections (holding per-track patterns).
- Positions are 1-based ruler bars (`9`, `17`, `17.3` = bar 17 beat 3, or `17 + 2beats`), and clip identity is `(track, start)` with zero generated IDs in the file.
- If a project has no `song { }` block, Rust derives default clips from the sections in file order. The first timeline edit materialises the `song { }` block.
- The evaluator schedules notes **from clips**: take the pattern events, window by `from:`/`dur:`/`loop:`, shift to clip start, and apply clip `gain:`/`fade_in:`/`fade_out:`/`mute`.
- Overlap rule: "last placed wins". Moving or pasting a clip onto others trims, splits or removes the covered parts in Rust, as one intent.

### 3.3 Intents and the edit protocol

One typed enum in Rust, mirrored in Dart by generated code (or a contract test
generated from the Rust enum), never hand-written JSON keys.

```rust
enum StudioIntent {
    // arrangement
    MoveClips { ids: Vec<ClipId>, delta_beats: f64, delta_tracks: i32 },
    ResizeClip { id: ClipId, edge: ClipEdge, new_beat: f64 },
    SplitClips { ids: Vec<ClipId>, at_beat: f64 },
    DuplicateClips { ids: Vec<ClipId> },
    PasteClips { clips: Vec<ClipPayload>, at_beat: f64, track: TrackId },
    DeleteClips { ids: Vec<ClipId> },
    SetClipProps { id: ClipId, props: ClipProps },
    SetLoopRegion { start: f64, end: f64, enabled: bool },
    // tracks
    AddTrack { kind: TrackKind, module: ModuleId, name: Option<String>, index: usize },
    DeleteTrack { id: TrackId },
    RenameTrack { id: TrackId, name: String },
    ReorderTrack { id: TrackId, index: usize },
    SetMixer { id: TrackId, mix: MixerProps },
    // devices
    InsertDevice { track: TrackId, module: ModuleId, index: usize },
    RemoveDevice { device: DeviceId },
    MoveDevice { device: DeviceId, track: TrackId, index: usize },
    SetBypass { device: DeviceId, bypassed: bool },
    SetParam { device: DeviceId, param: ParamId, value: f64 },
    // content
    SetSteps { track: TrackId, pattern: PatternId, steps: StepEdit },
    // text
    TextEdit { file: FilePath, base_rev: Revision, ops: Vec<TextOp> },
}
```

Request: `Commit { client_id, client_seq, base_rev, intent }`.
Response: `Ack { client_seq, rev, text_ops, lens_delta }` — a delta, not the full
source + full lens. Stale responses are dropped by `client_seq`/`rev`.

Text-level edits that reference byte spans always carry `base_rev` and the expected
text; Rust rejects them if the span no longer matches (fixes the stale-span
corruption found in `apply_value_scrub`).

### 3.4 Undo, history, persistence, offline

Detailed design: [`core_sync_persistence.md`](./core_sync_persistence.md). In short:

- All business logic lives in one IO-free Rust core (`tona_studio_core`) that runs
  natively, in a browser Worker and on the server. Flutter only renders slices and
  sends intents.
- Every edit is durable in the local op log before the UI shows "Saved locally"; it is
  "Synced" after the server acks. Offline editing, playing and saving work on every
  platform; the outbox syncs on reconnect.
- Undo/redo works on committed intents (inverse stored per log record), per user,
  and survives restarts.
- jj snapshots are debounced (2 s idle, explicit save, per AI turn), never per drag
  frame. History drawer = jj log (snapshots, bookmarks, forks).
- A project is never replaced by the starter because something failed to load.

## 4. UI

### 4.1 Layout (desktop / web)

```
┌──────────────────────────────────────────────────────────────────────────┐
│ ▶ ■ ● ⟲ | 9.1.1 | 128 BPM 4/4 | F# minor | CPU | ARRANGE MIX EDIT PERFORM | ⚙ | ● avatars │
├────────┬──────────────────────────────────────────────────┬──────────────┤
│Browser │ ARRANGEMENT                                      │ Side panel   │
│ tracks │  ruler (bars, loop brace, markers, playhead)     │ (optional)   │
│ devices│  track headers = mixer (name, M S R, vol, pan)   │  AI chat     │
│ presets│  clip lanes, automation lanes (A)                │  Collab      │
│ samples│  horizontal scroll + zoom, vertical scroll       │  History     │
├────────┴──────────────────────────────────────────────────┴──────────────┤
│ DETAIL for selected track/clip: [Clip editor] [Device chain] [Code]       │
├──────────────────────────────────────────────────────────────────────────┤
│ status line (hover help, active file, errors)                            │
└──────────────────────────────────────────────────────────────────────────┘
```

- **Top bar**: at most ~8 items. Presets, share, fork, export, preferences live in
  the ⚙ menu.
- **Browser (left, toggle)**: drag a module onto empty space → new track; onto a
  track's device chain → insert device. Presets and samples live here too.
- **Arrangement (center)**: the only timeline. Track headers are the mixer in
  ARRANGE; MIX shows the same tracks as a console. No separate mixer copies.
- **Perform view** (separate, user decision): scenes = sections, per-track clip slots,
  quantized launch, queue/jump to markers live, punch-in FX, XY pad. Launches are
  ephemeral until "record performance" writes them into the arrangement.
- **Inspector (left, collapsible)**: properties of whatever is selected (track, clip,
  notes, device, marker, scene), with a link to the exact code span.
- **Detail (bottom)**: for the selected track — clip editor (piano roll / drum grid
  / sampler), device chain (generic cards from `DeviceLens`), or the code for that
  track.
- **Side panel (right, collapsible to 0 px)**: AI chat, collaboration, history.
- **Keep the character**: avatar heads for real peers, semantic track colors,
  M/S/R badges, revision badge. **Remove noise**: duplicate pills, triple headers,
  nested scroll traps, decorative labels.

### 4.2 Remove or merge (from the audit)

Remove: legacy `main.dart` shell; Dual view; workspace preset chips; floating
window card; right-dock strip; Arranger tab (section editing moves into ruler
markers); remote VST viewport; video stage; telemetry bar; fake peers and Link
pill; follow-action chips; timeline role pill; phone BANK B/ROLL; decorative
labels ("64-bit ZDF", "MASTER 1/2", "60 FPS GPU", "157 modules", "-11LU").

Merge: three mixers → track headers; hardware rack + FX chain → one device chain;
punch-in pads + XY pad + scene launch → optional Perform view; two snapshot buttons
→ one; jj badge + revision ledger → History.

### 4.3 Timeline behaviour (must match a normal DAW)

| Area       | Behaviour                                                                                                                                                                                                                                                                      |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Navigation | horizontal + vertical scroll (wheel, trackpad, scrollbar), zoom with Ctrl/⌘+wheel, pinch, `+`/`-`, zoom-to-fit, follow playhead toggle                                                                                                                                         |
| Grid       | adaptive grid (bars → 1/32), grid size menu, triplets, snap on/off (hold Alt to bypass)                                                                                                                                                                                        |
| Clips      | select, shift/ctrl multi-select, marquee, move (also across tracks), resize both edges, slip (Alt-drag), split at cursor/playhead (Ctrl/⌘+E), duplicate (Ctrl/⌘+D), copy/cut/paste (Ctrl/⌘+C/X/V at playhead or cursor), delete, rename, color, mute, fades, gain, loop length |
| Overlap    | last placed wins; covered parts trimmed/split/removed                                                                                                                                                                                                                          |
| Ruler      | click/drag to seek, loop brace (drag), markers from sections, time signature                                                                                                                                                                                                   |
| Tracks     | add (button + browser drag), delete, rename, reorder (drag header), color, arm                                                                                                                                                                                                 |
| Undo       | Ctrl/⌘+Z, Ctrl/⌘+Shift+Z, one step per gesture                                                                                                                                                                                                                                 |
| Feel       | drags are 1:1 with the pointer (computed from drag start, not accumulated deltas); preview is local; commit on release                                                                                                                                                         |

Geometry: one `TimelineViewport` (px-per-beat, scroll offset, content length =
max(project end, view) + margin). Every painter and hit-test uses it. No 32-beat
constants.

### 4.4 Device chain and parameters

- Cards are generic, built from `DeviceLens` (module type, params with unit/range/
  taper). A filter card is not special-cased in Dart.
- Frequency params use log taper; knobs show the value always (`1.84 kHz`),
  double-click resets to default, typing a value is allowed.
- During a drag: optimistic local value + `SetNodeParameter` to the engine
  (throttled to the frame rate, latest value wins, one request in flight). On
  release: one `SetParam` commit.
- Add device: "+" opens the module picker (same as browser). Reorder by drag.
  Bypass toggle. Remove deletes the node declaration too (no orphans).

### 4.5 Keyboard

- `Shortcuts` + `Actions`, each action declares `TextFocusPolicy::{YieldToText,
Global}`. Actions with `YieldToText` are disabled while an `EditableText` has
  focus, so the text field gets the key. Only modifier chords like Ctrl/⌘+S are
  global.
- Escape and clicking empty canvas unfocus text fields; focus returns to the studio
  root so shortcuts work again.
- Ctrl vs ⌘ mapped per platform. Keymap profile is a user setting and actually
  applied. Shift is part of the chord.

### 4.6 Settings scopes

| Scope   | Stored where                                                 | Examples                                                                                |
| ------- | ------------------------------------------------------------ | --------------------------------------------------------------------------------------- |
| Device  | local file in app support dir (web: IndexedDB), never synced | audio device, sample rate, buffer size, MIDI ports, UI scale, project dir, backend mode |
| User    | user profile (local now, synced later)                       | theme, keymap, agent endpoint/model, display name, collab server URL                    |
| Project | `project_meta.json` in jj                                    | tempo, time signature, launch quantization, warp default, render rate                   |
| Session | assigned by server                                           | role                                                                                    |

Loaded at startup. Every visible setting is consumed somewhere, or it is removed.
Lists (devices, sample rates, MIDI ports, models) are enumerated, never hard-coded.

### 4.7 Phone

Tabs: Perform (pads, XY, scenes), Arrange (real timeline, touch gestures), Clip,
Devices, and a More sheet (AI, collab, presets, settings). Same intents, same
engine (web build or native).

## 5. AI co-producer

A chat with a persistent agy-bridge agent that can read and edit the workspace.

- **Session**: one `AgentHandle` per chat session (history kept by agy-bridge), one
  shared `AgyBridge` per process. Cancel supported.
- **Tools** (`#[llm_tool]`, operating on the live workspace via `ToolContext`):
  `list_files`, `read_file`, `apply_edit` (range replace with `base_rev` check),
  `compile_check` (diagnostics), `get_project_summary` (tracks, devices,
  arrangement), `query_modules`, `get_scale_notes`, `render_preview` (offline
  audition), `submit_turn` (typed final answer via `response_schema`).
- **Edits** go through the same intent/text-edit path as a human, attributed to
  peer `agent:<session>`. Two modes: _review_ (change set shown as per-file diff
  with Apply / Reject / Audition A/B) and _live_ (applied immediately, one undo
  step, jj snapshot per turn).
- **Transport**: streaming events (`Text`, `Thought`, `ToolCall`, `ToolResult`,
  `ChangeSet`, `Done`, `Error`) over SSE/WS from `tona-server`. Native uses the
  same manager on a background runtime (or the embedded local server) — never a
  synchronous FFI call on the UI isolate.
- **Config**: endpoint + model from user settings; fail loudly if missing. No port
  probing, no `set_var`, no global statics.
- **UI**: transcript with streaming text, collapsed tool rows, diff cards, stop
  button, error bubbles. `@Agent` in comment pins starts a real turn with the pin
  as context. The fake mutation panel is removed (or reimplemented as an agent
  prompt preset).
- Prompts stay short and live in `crates/tonalang/prompts/`.

## 6. Collaboration

How it works for the user: press Share → get a link. Others open it, see your
avatar and cursor, see edits appear live, and hear them at the next bar. Roles
(owner, editor, commenter, viewer) are set by the owner and enforced by the server.

How it works technically:

- **Server authority**: one actor per session in `tona-server` owns the workspace
  text, revision counter and op log. No global lock; no shared global studio
  instance across browsers.
- **Committed channel**: clients send `Commit { client_seq, base_rev, intent |
text_ops }`. Server rebases text ops (central OT), lowers intents against the
  current AST, assigns `rev`, broadcasts `Ops { rev, author, text_ops, lens_delta }`.
  Client keeps pending ops and transforms incoming ops (standard client OT for the
  code editor). Overlapping structural intents are resolved semantically (e.g. both
  move the same clip → last wins) instead of being rejected.
- **Ephemeral channel** (not logged, ≤ 30–60 Hz): presence (cursor, selection,
  active view), live parameter drags (applied to each peer's local engine), transport
  state.
- **Audio**: every peer renders locally with the same engine. Structural changes
  swap at the next quantum on each peer. Clock sync: NTP-style ping/pong to the
  server, one conductor (owner or server), small tempo slew to converge; join at the
  next bar via `plan_quantized_peer_join` + warm seek.
- **Offline**: every client runs the full core and saves locally; commits wait in a
  durable outbox and are re-lowered/rebased on reconnect; long divergence becomes a jj
  bookmark plus merge UI ([`core_sync_persistence.md`](./core_sync_persistence.md) §4).
- **jj** is for snapshots, bookmarks, forks and remixes — not realtime sync.
- CRDT is not needed while there is one server per session; revisit only for
  peer-to-peer or long offline forks.

## 7. Verification

Every TODO item needs evidence a user would recognise:

| Kind        | Example                                                                                                                                |
| ----------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| Audio       | offline render before/after an intent; assert onset moved by the expected samples, track silent after mute, filter spectrum changed    |
| Interaction | widget test on the **mounted** shell: drag clip edge 120 px at 40 px/beat → length +3 beats exactly                                    |
| Web         | browser E2E (Playwright) against the built web app served by `tona-server`: play, move a clip, hear (captured audio buffer) the change |
| Protocol    | contract test: every Dart command/intent round-trips through Rust deserialisation; unknown commands are errors                         |
| Persistence | restart app, settings and project state restored                                                                                       |
| Collab      | two clients, concurrent edits converge (fuzzed with LibAFL/Nautilus)                                                                   |
| Performance | knob drag at 60 Hz: no graph rebuild, no jj op, audio callback never misses deadline                                                   |

Rules: no test that only asserts "source contains string" or "value increased";
tests must not use a silent fake driver for audio assertions; legacy-shell tests are
migrated or deleted.

## 8. Plan

See `TODO.md`. Milestones, in order:

0. Stop the bleeding (shortcuts, protocol mismatches, fake UI, crashes, drag race)
1. Real sound everywhere (native output, wasm worklet, param fast path)
2. Arrangement as single source of truth, clips drive playback
3. Timeline that behaves like a DAW
4. Tracks and device chains from the AST
5. UI consolidation
6. Settings and keymap
7. AI co-producer chat
8. Collaboration
9. Phone
10. Engine-driven active-event `source_spans` highlighting, inline `macro`/`0..1` sliders, and complete `PolySynth` filter-envelope reference documentation (`M20.1`–`M20.3`)
