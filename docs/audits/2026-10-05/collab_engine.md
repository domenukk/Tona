# Tona audit: multi-user collaboration and audio runtime

Repo: `tona` (read-only audit, 2026-10-05). Paths are repo-relative; `ctrl` = `tona/lib/src/core/bridge/tona_studio_controller.dart`, `collab_part` = `tona/lib/src/core/bridge/tona_studio_collab_tracks_part.dart`.

## TL;DR

- **Collaboration is not working end to end today.** The Rust server has a reasonable skeleton: hash sessions, a revision log, a WAL, span rebasing, and presence. The Flutter client breaks it in three ways:
  1. It sends `surgical_edit` in the wrong JSON shape (flat fields, `replacement` instead of `op.replacement_text`), so the server rejects every WS edit.
  2. Even if the shape were right, it always sends a **whole-document replace** (`start_byte: 0, end_byte: prevLen`). Span OT can't help with that: any concurrent edit overlaps it and gets rejected.
  3. On receive it overwrites the local `_sourceCode` with the server's full `source`, so anything typed locally but not yet confirmed is lost.
- **WS collab is off by default.** `StudioBackendMode.localOfflineOnly` is the default, and the WS only connects on web when the mode is changed.
- **Web clients accidentally share one global document.** `tona-server` creates a single `TonaNativeStudioInstance` for all HTTP clients. Every browser tab POSTs to `/api/vibe/command` against that one instance and one storage dir. In practice that gives last-writer-wins with no session isolation.
- **The web build plays a JS approximation, not the Rust DSP.** `web/tona_audio.js` is a Web Audio oscillator step-sequencer fed a schedule that Dart builds from the lens. The Rust WASM worklet (`web/tona_rust_worklet.js` + `crates/tonband_wasm`) exists but is never loaded, and its factory global is never defined.
- **Native desktop Flutter appears to have no audio output at all.** `WebAudioDriverStub` is a no-op, and `tonalang` / the Flutter pubspec contain no audio device backend (no cpal, rodio, soloud, etc.). In realtime mode Rust is never even stepped: the 60 FPS tick uses the local Dart telemetry path.
- **Recommendation:** use a server-authoritative revision log with **structured intent ops** that get _lowered_ to text edits on the server, plus text OT, or a sequence CRDT for free-typing in the code editor. Add a separate **ephemeral channel** for presence, slider drags and transport. Run the **real Rust DSP on every peer** (WASM AudioWorklet on web, cpal on desktop). Keep jj for snapshots, branches and forks only, never for realtime sync.

---

## 1. Multi-user collaboration as implemented

### 1.1 Transport and endpoints

| Item                                                                                                                       | Evidence                                                                 |
| -------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------ |
| WS endpoint `GET /ws/session/<hash>`, served by `tona-server` through tiny_http upgrade                                    | `crates/tonalang/src/collab/ws.rs:602-640`                               |
| Separate standalone listener (`CollabServerHandle::spawn`, raw TCP plus tungstenite, 15 ms read poll). Tests use this one. | `ws.rs:46-125`, `ws.rs:42` (`WS_READ_POLL_TIMEOUT_MS = 15`), `ws.rs:216` |
| REST: `/api/sessions`, `/api/sessions/<hash>`, `/api/tona/lens`, `/api/tona/touch_completions`, `/api/tona/catalog`        | `ws.rs:458-584`, `ws.rs:643-647`                                         |
| `tona-server` defaults: port 3000, `--static-dir dist-playground`, single studio instance, collab manager from env         | `crates/tonalang/src/bin/tona_server.rs:542-543, 586-622`                |
| Session storage dir defaults to `.tmp/tona_sessions`; optional HTTP PUT cloud replica                                      | `collab/mod.rs:260-274`                                                  |
| JSON, `#[serde(tag="type", rename_all="snake_case")]`                                                                      | `collab/types.rs:155-157, 265-267`                                       |

**Client to server** (`CollabClientMessage`, `types.rs:157-262`): `join`, `surgical_edit{op}`, `multi_file_edit`, `touch_start/move/end`, comment pin/reply/resolve, `remote_vst_command`, `update_cursor`, `live_seek`, `jump_to_section`, `morph_to_section`, `punch_in_fx`, `create_snapshot`, `restore_revision`, `request_telemetry`, `slider_slidie`, `timing_sync`.

**Server to client** (`CollabServerEvent`, `types.rs:267-354`): `session_state` (full source, lens, peers, history, telemetry), `edit_applied` (**includes the full `source` and full `lens` on every edit**, `types.rs:271-281`), `peer_presence_updated`, `peer_touch_halo`, `transport_updated`, `section_morph_started`, `punch_in_fx_updated`, `snapshot_saved`, `telemetry_tick`, `slider_slidie_updated`, `timing_keyframe`, `comment_thread_updated`, `remote_vst_tick_bundle`, `permission_denied`, `error`.

### 1.2 What is synced, and how

- **Source text: span edits rebased against history.** `apply_surgical_edit` (`collab/mod.rs:462-543`):
  1. Calls `rebase_span_against_history` (`collab/span_ot_dag.rs:18-54`).
  2. Applies the replacement, bumps the revision, recomputes the SHA and lens.
  3. **Compiles and `load_graph`s a server-side `AudioRuntime` while holding the global sessions mutex** (`mod.rs:488-494`).
  4. Shifts peer cursors, pushes a history entry, broadcasts, then appends the WAL and writes an atomic snapshot (`mod.rs:535-541`).
- **Rebase semantics** (`span_ot_dag.rs:29-50`):
  - Edits entirely after a prior span get shifted. Edits entirely before it stay put.
  - An edit with exactly the same span as the prior one is treated as a replace of the replace.
  - **Every other overlap is a hard reject** (`Err("Concurrent edit span ... overlaps")`). The REST path maps that to HTTP 409 (`ws.rs:528-530`).
  - There is no tie-break for two inserts at the same offset, no client-side transform, and no retry.
- **History cap of 256** (`types.rs:24`). Once history is drained, a stale `base_revision` older than the window is rebased against an _incomplete_ history and gives wrong offsets silently, with no error.
- **Cursors:** `update_cursor` is a byte offset. On edit, the server only shifts cursors at or after `rebased_end` (`mod.rs:496-501`); cursors inside a replaced span are left stale.
- **Slider "slidies":** `slider_slidie` is relayed and broadcast as `slider_slidie_updated` (`mod.rs:1074-1088`). Remote clients only render a highlight card (`collab_part:667-690`); nothing in the client wires it to audio. `touch_move` also pushes `AudioCommand::UpdateParam` into the _server's_ runtime (`mod.rs:548-598`), and nobody listens to that runtime.
- **Transport:** `live_seek`, `jump_to_section` and `morph_to_section` mutate the server runtime and broadcast `transport_updated` (`mod.rs:902-967`). The client re-anchors its local beat and calls `seek_to_beat_warm` over FFI if native (`collab_part:581-595`).
- **Timing keyframes:**
  - Each client sends `timing_sync` every 256 ticks (`ctrl:918-920`; that is about 4 s at 60 FPS, not "every 4 bars").
  - The server echoes it as `timing_keyframe` with `leader_peer_id` set to _whoever sent it_ (`mod.rs:1089-1126`). With N peers you get N competing leaders.
  - Clock compensation uses `now - server_timestamp_ms` on the client's wall clock (`collab_part:701-708`). That assumes synchronized client and server clocks. The server's `ingest_timing_sync_sample` call passes `now_ms` for three of its four timestamps (`mod.rs:1098-1103`), so it isn't a real NTP exchange.
  - `TimingKeyframe` carries `revision` and `sha256_hex`, but convergence checking isn't acted on.

### 1.3 Is it actually connected in the default app?

- **Default backend mode is `localOfflineOnly`** (`tona/lib/src/core/models/studio_preferences_models.dart:493-497, 567, 614`).
- On web, the WS connects **only if** `kIsWeb && backendMode != localOfflineOnly` (`ctrl:398-402`). On native desktop, `connectWebSocketSession` is never called at startup. Native startup does call `collab_create_or_join` against the _in-process_ FFI collab manager (`ctrl:358-367`), which has no network listener.
- **Web edits never reach the server over WS.** Flutter's outbound `surgical_edit` is malformed (`ctrl:1024-1034`):
  ```dart
  {'type':'surgical_edit','peer_id':..,'base_revision':prevRev,'start_byte':0,
   'end_byte':prevLen,'replacement':_sourceCode,'description':..}
  ```
  Rust expects `{"type":"surgical_edit","op":{peer_id, base_revision, start_byte, end_byte, replacement_text, description}}` (`types.rs:47-60, 165`). Serde fails ("missing field `op`") and the server replies `error` (`ws.rs:299-306`). Even if fixed, it is a **full-document replacement**.
- **Where propagation actually happens on web.** Flutter web sends every mutation over HTTP `POST /api/vibe/command` (`ctrl:937-943`). That hits the **single global** `TonaNativeStudioInstance` (`tona_server.rs:602-613`). After each mutation, the instance calls `collab_manager.sync_authoritative_source(active_session_hash, full_source)` (`crates/tonalang/src/ffi_studio_state.rs:673-677`), which broadcasts a full-document `edit_applied` authored by `"local_studio"` (`collab/mod.rs:346-395`). So "sync" today means one shared server-side document plus whole-file broadcasts.
- **Two separate collab managers.** The FFI instance builds its own `CollabSessionManager` over the _studio_ storage dir (`crates/tonalang/src/ffi.rs:426-428`). The WS handler uses the one created in `tona_server.rs:586`. `sync_authoritative_source` therefore broadcasts to subscribers of the **studio instance's** manager, while WS clients subscribe to the **server's** manager. On a casual read they look disjoint. That needs confirming with a live run, but either way the design has two sources of truth.
- **Passive WS peers in `tona-server` don't receive broadcasts.** `run_websocket_event_loop` drains `rx.try_recv()` and then **blocks on `ws.read()`** (`ws.rs:247-256`). The tiny_http-upgraded stream has no read timeout (tiny_http 0.12 sets none), so a peer that isn't sending anything gets no pushes. The standalone listener avoids this with its 15 ms poll, and that is the path the tests cover.

### 1.4 Sessions, roles, persistence, jj

- **Sessions.** `#s=<hash>` is a 12-char hash, created on first subscribe or join (`mod.rs:285-312, 400-412`). There is no auth: anyone who knows the hash can join and edit. Share fragment: `ctrl:244`.
- **Roles.**
  - Rust has `SessionRole` and `handle_role_checked_client_message` (`mod.rs:717-750`), but the WS loop calls the **unchecked** `handle_client_message` (`ws.rs:278`). Nothing outside `collab/` calls the role-checked entry.
  - The Flutter role is a local enum defaulting to `owner` (`ctrl:175`). It is enforced only client-side (`ctrl:547-550`, `collab_part:921-923, 960-962`).
- **Peer lifecycle.** Peers are never removed on disconnect. There is no leave/retain on peers, only dead subscriber channels get dropped (`mod.rs:227-229`), so ghost peers accumulate.
- **Persistence.** Append-only `sessions/<hash>.wal.jsonl`, an atomic `<hash>.json` snapshot, content-addressed `snapshots/<sha>.tona`, and optional cloud PUT (`collab/storage.rs`). Every revision entry stores a full `source_snapshot` copy (`mod.rs:512`), so storage grows O(n·size) and the snapshot JSON is rewritten on every keystroke-level edit (`mod.rs:541`).
- **jj.** `TonaJjRepo` (`crates/tonalang/src/workspace/jj_vcs.rs:143-482`) is an **in-process jj-like model**, not jj-lib or the jj CLI (no jj dependency in `crates/tonalang/Cargo.toml`). Every studio mutation snapshots the working copy (`ffi_studio_state.rs:554-600`). It is tied to the single studio instance, not to collab sessions. Fork and bookmark creation exist (`jj_vcs.rs:260-482`).

### 1.5 Concurrent conflicting edits

- With the server path (span ops), overlapping edits are rejected with `Error` / 409. The client doesn't retry, transform, or roll back optimistic state. The user just sees an error banner (`collab_part:715-718`).
- Because the Flutter client sends whole-doc replaces, _any_ concurrency would conflict.
- On receive, `edit_applied` overwrites `_sourceCode`, `_lens` and `_revision` wholesale (`collab_part:535-549`). Local un-acked typing is lost, and the caret isn't transformed.

### 1.6 Does each peer render audio locally? How is playback synced?

- **Intent: yes.** Remote edits call `_syncLocalAudioRuntimeFromRemoteSource`, which runs `load_script` over FFI if native and updates the JS schedule on web (`collab_part:467-491`).
- **Reality:** web renders a JS approximation (§3), and native desktop produces no audible output (§3.2). The server additionally runs a per-session `AudioRuntime` whose output goes nowhere except telemetry snapshots (`mod.rs:488-494, 907-912`).
- **Sync model:** beat-anchor re-alignment on `transport_updated` / `timing_keyframe` with a 0.05-beat threshold and hard jumps (`collab_part:705-708`). There is no shared clock offset estimate, no quantized join on the client, and no "start at bar N at server time T" scheduling. Rust has `plan_quantized_peer_join`, `seek_to_beat_warm` and `clock_sync`, but the Flutter client doesn't use them for joins.

### 1.7 Real vs stub/demo table

| Feature                                       | Status                                                                                                                                                            | Evidence                                                                                 |
| --------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| Session create/join, `#s=` hash, REST listing | **Real** (server)                                                                                                                                                 | `collab/mod.rs:285-343`                                                                  |
| WAL plus atomic snapshot plus CAS blob        | **Real** (but every snapshot is a full copy)                                                                                                                      | `collab/storage.rs`, `mod.rs:535-541`                                                    |
| Span rebasing OT                              | **Real but minimal** (reject on overlap, breaks past 256 revisions)                                                                                               | `span_ot_dag.rs:18-54`, `types.rs:24`                                                    |
| Flutter to server WS edits                    | **Broken** (wrong schema, whole-doc replace)                                                                                                                      | `ctrl:1024-1034` vs `types.rs:47-60,165`                                                 |
| Server to Flutter edit apply                  | **Real but destructive** (full overwrite)                                                                                                                         | `collab_part:535-549`                                                                    |
| WS on by default                              | **No** (`localOfflineOnly`)                                                                                                                                       | `studio_preferences_models.dart:567`, `ctrl:398-402`                                     |
| WS push to idle peers in `tona-server`        | **Broken** (blocking read, no timeout)                                                                                                                            | `ws.rs:247-256, 632-639`                                                                 |
| Cross-client sharing on web                   | **Accidental**: one global studio instance for all browsers                                                                                                       | `tona_server.rs:602-622`                                                                 |
| RBAC                                          | **Client-only**; server path bypasses the check                                                                                                                   | `ws.rs:278`, `mod.rs:717-750`, `ctrl:175`                                                |
| Presence and cursors                          | **Real** relay; cursor shift is incomplete; no disconnect cleanup                                                                                                 | `mod.rs:417-457, 496-501`                                                                |
| Slider slidies                                | **Visual relay only** (no remote audio effect)                                                                                                                    | `mod.rs:1074-1088`, `collab_part:667-690`                                                |
| Timing keyframes                              | **Naive**: every peer is a leader; wall-clock latency                                                                                                             | `mod.rs:1089-1126`, `collab_part:694-710`                                                |
| Peer list fallback                            | **Hardcoded demo peers** "Sarah (Lead Synth)" and "Alex (Drum Rack)" with fixed 8/12 ms ping when there are no peers; real peers also get a hardcoded `pingMs: 8` | `tona/lib/src/features/sync/live_sync_transport_panel.dart:115-145`, `collab_part:42-56` |
| Tablet avatar bar fallback                    | **Hardcoded** Alex/Mia/Sam/Zoe                                                                                                                                    | `tona/lib/src/features/studio/live_studio_app_shell.dart:385-390`                        |
| `embeddedLanHost` (mDNS / Ableton Link)       | **Enum label only**; no mDNS or Link implementation found                                                                                                         | `studio_preferences_models.dart:498-501`                                                 |
| Remote VST command                            | **Echo stub** (hashes the command, returns it as "GUI frame bytes")                                                                                               | `mod.rs:876-883`                                                                         |
| jj                                            | **Simulated in-process** jj model, not real jj                                                                                                                    | `workspace/jj_vcs.rs`                                                                    |

---

## 2. Design soundness and recommendation

### 2.1 Evaluation

| Concern               | Current                                                                   | Verdict                                                                                                                                                                                                                                                   |
| --------------------- | ------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Algorithm             | Server-sequenced span rebasing, reject on overlap, no client transform    | OK as a _server-authoritative_ base (a central server makes OT simple: a Jupiter / Google Wave style protocol needs only one transform direction). It needs client-side pending-op transform and correct insert tie-breaking. A full CRDT isn't required. |
| Granularity           | Raw byte spans, and in practice whole-document replaces                   | Wrong level for a DAW. UI gestures such as "set drum step 5", "move clip", "set cutoff" are **intents**. They should travel as typed ops and be lowered by the server against the _current_ AST, so they never conflict at byte level.                    |
| High-frequency params | `slider_slidie` / `touch_move` broadcast, commit on release               | Right idea (ephemeral vs committed), but the remote side ignores the values for audio, and there is no throttle or coalescing.                                                                                                                            |
| Offline-first         | Whole-doc replace plus reject means offline edits can't be merged         | Needs an op queue with rebase-on-reconnect, or CRDT.                                                                                                                                                                                                      |
| Undo                  | Global history only; `restore_revision` is a full-doc revert for everyone | Needs per-user undo, which comes from inverse ops transformed over later ops.                                                                                                                                                                             |
| Conflict UX           | Error banner                                                              | Needs auto-merge for intents, plus a visible "your edit was rebased/overridden" toast and an inline diff for true text conflicts.                                                                                                                         |
| Payload               | `edit_applied` ships full source plus full lens each time                 | Fine on LAN, wasteful on mobile. Ship the op; clients recompute the lens locally (they already have Rust via FFI/WASM).                                                                                                                                   |
| Locking               | Compile plus `load_graph` inside the global sessions mutex                | All sessions serialize on one lock, and audio compile time blocks edits.                                                                                                                                                                                  |

**OT or CRDT for the free-text editor?** With a single authoritative server per session, a simple OT (server assigns order, client transforms its pending ops) is enough and stays compatible with the existing revision log. Use a CRDT such as **`diamond-types`** (Rust, fast) or **`yrs`** (Yjs port, with Dart/JS bindings) only if true peer-to-peer or long offline forks become a requirement. Either way, structured intents sit above the text layer.

### 2.2 Target concept: "Intent log over text SSOT"

```
               ┌───────────────────── tona-server (per-session actor) ─────────────────────┐
 client ──WS──►│ ingress → auth/role check → op queue → [lower intent→TextEdit vs current] │
               │  → transform vs ops since base_rev → apply → rev++ → WAL append            │
               │  → broadcast {rev, op(s), author, sha}  (no full source)                   │
               │  ephemeral bus: presence / slidies / transport (not logged, rate-limited)  │
               │  clock service: NTP-style ping/pong; transport authority (one "conductor") │
               └────────────────────────────────────────────────────────────────────────────┘
 every client: local Rust engine (cpal desktop / WASM AudioWorklet web) renders audio itself
```

**Authority model**

- There is one **session actor** per hash (own thread or task, own mutex), not a global map lock.
- The actor owns `source`, `rev`, the op log, and the transport state.
- Compiling for audio is _not_ the server's job. The server only parses to validate and lower intents. Clients render.

**Op layers** (one `serde` tagged enum; strong types, no stringly keys)

```rust
enum CommittedOp {                       // logged, versioned, undoable
    Text(TextEdit),                      // {pos, delete_len, insert} in UTF-8 bytes (or chars)
    Intent(IntentOp),                    // lowered server-side to TextEdit(s)
}
enum IntentOp {                          // addressed by stable semantic IDs, not bytes
    SetParam   { node: NodeName, param: ParamId, value: f64 },
    SetStep    { track: TrackId, section: SectionId, step: u16, state: StepState },
    SetNote    { seq: SeqId, index: u16, pitch: Midi, vel: f32, dur: Beats },
    MoveClip   { clip: ClipId, start: Beats },
    InsertFx   { chain: NodeName, at: u16, fx: FxKind },
    RenameNode { from: NodeName, to: NodeName },
    // ...one variant per lens mutation that already exists in crates/tonalang/src/lens/
}
struct ClientCommit { client_id: ClientId, client_seq: u64, base_rev: u64, ops: Vec<CommittedOp> }
struct ServerAck    { client_seq: u64, rev: u64, lowered: Vec<TextEdit> }
struct ServerOps    { rev: u64, author: ClientId, lowered: Vec<TextEdit>, sha256: Sha256 }

enum Ephemeral {                         // never logged; latest-value-wins; 30–60 Hz cap
    Presence  { client: ClientId, cursor: Anchor, selection: Option<(Anchor, Anchor)>, focus: Focus },
    ParamDrag { client: ClientId, node: NodeName, param: ParamId, value: f64, gesture: GestureId },
    Transport { epoch: u64, playing: bool, bpm: f64, beat_at: (ServerTimeUs, Beats) },
    Ping { t0: ClientTimeUs } / Pong { t0, t_server: ServerTimeUs },
}
```

- **Lowering.** `IntentOp`s map 1:1 to the existing `TonaDocumentLens` surgical edits (`lens/`). The server resolves `node/param` to a byte span against the _current_ revision. Two users changing different params, or one changing a param while another inserts code above it, never conflict. The same param edited by two users resolves last-writer-wins at the intent level, which is musically correct.
- **Text ops** come only from the code editor. The client keeps `pending` (sent, unacked) and `buffer` (unsent) queues and transforms incoming `ServerOps` against them. This is the classic central-server OT protocol, about 200 lines in Dart. Use char offsets (or UTF-16 for Flutter) consistently; today's byte offsets differ from Dart string indices for non-ASCII text.
- **Anchors.** Cursors and comment pins use `(rev, offset)` and are transformed like ops, or by semantic anchor (`NodeName`) for UI focus.
- **Slider drags.** While dragging, send `Ephemeral::ParamDrag`. Every client applies it **directly to its local engine** via `set_node_parameter` (already in `WasmAudioRuntime`, `crates/tonband_wasm/src/lib.rs:202`), with no recompile, and draws a halo. On release, send one `IntentOp::SetParam` commit. A stale drag times out after 500 ms without frames and reverts to the committed value.
- **Undo per user.** Each client keeps its own committed ops plus inverses. Undo = inverse transformed over all later ops, sent as a normal commit. Intent inverses are trivial: the previous value is stored with the op.
- **Offline.** The client queues commits with `base_rev`. On reconnect the server transforms them over the gap. Intents almost always survive; text conflicts surface as an inline diff.

**Transport and clock**

- NTP-style ping/pong runs on the ephemeral channel. Keep the minimum-RTT sample over a sliding window and get `offset = t_server - (t0 + rtt/2)`. The Rust `clock_sync` module can do this if it is fed real 4-timestamp samples.
- The **conductor** is the server (or a designated "host" client). Transport is stated as `(epoch, server_time_us, beat, bpm, playing)`. Each client computes `local_beat(now)` from its clock offset and its _audio-context_ time, and slews the playback rate by at most ±0.5 % to converge. It hard-seeks only if the error is above ¼ beat.
- **Quantized join.** A joiner gets `session_state` plus transport, picks the next bar boundary at least 1 s ahead, pre-rolls with `seek_to_beat_warm` (exists), and unmutes at that boundary. That uses `plan_quantized_peer_join` (exists in Rust).
- **Edits during playback.** Clients apply hot reload at the next quantum (`hot_reload_quantized(graph, bars)`), so every peer swaps on the same musical boundary.

**jj's role**

- jj is **not** realtime. The session op log is the realtime history.
- Every N revisions, or on explicit "snapshot", the server writes the tree (main plus tracks plus meta) as a jj commit. Bookmarks give named versions. **Fork** = new session seeded from a jj commit. **Remix PR** = jj merge of two forks, with conflicts resolved via the existing conflict-audition UI.
- Long-term, back this with real `jj-lib` or git so projects can be cloned outside the app.

**Security**

- Signed share links per role (`#s=<hash>&k=<capability token>`), enforced server-side on every message. Reuse `handle_role_checked_client_message` and make it the only entry point.

### 2.3 Phased plan

| Phase                          | Scope                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                | Exit criterion (test)                                                                                                                                                    |
| ------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **P0: stop the bleeding**      | Fix the Flutter `surgical_edit` schema (wrap in `op`, `replacement_text`). Send _minimal_ diffs (lens edits already know their span). Fix the blocking WS read in `tona-server` (split reader and writer threads, or move to tokio/axum with a ws split). Remove peers on disconnect. Route the WS through the role-checked handler. Delete the hardcoded Sarah/Alex/Mia/Zoe/ping fallbacks (show an empty state). Use one `CollabSessionManager` shared by the studio instance and the WS. **Give each web client its own studio state** (keyed by session/client), not one global. | Two-browser integration test: A edits a drum step, B gets `edit_applied` within 100 ms without sending anything, and B's text equals A's (SHA match).                    |
| **P1: real audio everywhere**  | Web: load `tona_rust_worklet.js` via `audioWorklet.addModule`, instantiate the wasm-bindgen module inside the worklet (pass compiled `WebAssembly.Module` bytes over `port`), and replace `tona_audio.js` scheduling. Param edits call `set_node_parameter`; structure edits call `load_script` with quantized hot reload. Desktop: add a cpal output thread in the FFI instance with an SPSC ring and a lock-free command queue, and stop rendering in Dart timers.                                                                                                                 | Null test: the web worklet render of a preset equals `tona-render` offline render within -90 dBFS. Desktop produces audible output, verified by a loopback capture test. |
| **P2: intent ops + OT client** | `IntentOp` enum mapped onto the existing lens mutations, server lowering, client pending/buffer transform, per-user undo, ephemeral channel split (coalesce to 30 Hz), anchors for cursors. Server stops shipping the full source and lens per edit.                                                                                                                                                                                                                                                                                                                                 | Randomized concurrency test (LibAFL-driven op sequences on 3 simulated clients) converges to an identical SHA. Concurrent `SetParam` on different nodes never errors.    |
| **P3: transport sync**         | Real NTP ping/pong, server conductor, rate-slew PLL, quantized join with warm pre-roll, quantized hot-swap on all peers.                                                                                                                                                                                                                                                                                                                                                                                                                                                             | Two clients on emulated 80 ms RTT ±20 ms jitter stay within 5 ms beat alignment over 10 min (measured from audio-clock timestamps).                                      |
| **P4: offline + jj**           | Offline op queue with rebase-on-reconnect, periodic jj commits, fork-from-commit sessions, remix merge flow, signed role links.                                                                                                                                                                                                                                                                                                                                                                                                                                                      | Offline edit on A for 5 min plus concurrent edits on B merges without loss; fork, edit, merge round-trip test.                                                           |

---

## 3. Audio runtime actually used by Flutter

### 3.1 Web (served by `tona-server --static-dir dist-playground` at `:3000`)

- `dist-playground/` currently holds the **Flutter web build**: `main.dart.js` and `index.html` loading `tona_audio.js` plus `flutter_bootstrap.js`, timestamps 2026-10-05 20:02. It is not the TS/Vite playground. Note that `npm run build` writes Vite output plus `playground.html → index.html` into the same dir (`package.json:8`), so the two web apps clobber each other.
- `web/index.html:53` loads only **`tona_audio.js`**. `tona_rust_worklet.js` is copied into the build but **never loaded**: no `audioWorklet.addModule` anywhere in `lib/` or `web/`. Even if it were loaded, it waits for `globalThis.TonaWasmAudioRuntimeFactory` (`web/tona_rust_worklet.js:33-35`), which nothing defines, so it would output silence.
- **`tona_audio.js` is a JS approximation.** About 1,060 lines of Web Audio code: oscillators (`createOscillator`, e.g. `:369, :447, :520, :633`) and a noise/drum synth, one global LP filter, one reverb. It uses a well-built Worker-ticked lookahead scheduler (20 ms tick, 160 ms horizon, `:59-62, :780-815`).
- Dart builds the schedule JSON from the **lens only** (drum patterns plus melodic sequences of the active section) in `buildLookaheadScheduleJson` (`web_audio/web_audio_driver.dart:216+`). The user's actual module graph, FX chains, modulation, sampler engine, and mastering are **not** rendered.
- Param handling is lossy: _every_ `inCodeValue` whose name contains `cutoff` sets the **one global** filter, and the last one wins (`web_audio_driver.dart:195-203`).
- **How edits reach it:** each `document_updated` calls `syncLensParameters` (`ctrl:968-973`), which calls `setSchedule` (a full schedule replace, `tona_audio.js:874-891`). This doesn't restart the audio graph, so it doesn't click by itself. Notes already scheduled inside the 160 ms horizon keep the old values, and a BPM change re-anchors the clock.
- **Glitch and click sources (web):**
  - Oscillator voices started and stopped per note; whether they are ramped is set per voice in JS.
  - A single shared filter jumps on every scrub; check for `setTargetAtTime` vs `setValueAtTime` (the latter is used for master and filter init, `:308-317`).
  - Section changes trigger a full reschedule (`web_audio_driver.dart:517-524`).
  - The UI beat is derived from the audio clock (good, `ctrl:868-873`).
  - Main-thread jank affects only scheduling via the Worker tick → main-thread `scheduleLookahead`, so long Flutter frames (>160 ms) can still drop notes.

### 3.2 Native desktop (FFI `libtonalang`)

- The FFI runs the **real Rust `AudioRuntime`**: `load_script`, `render_live_block`, quantized hot reload with wire crossfade (`crates/tonalang/src/runtime/mod.rs:341-345, 538-575`).
- **No audio device output exists:**
  - `WebAudioDriverStub` is a no-op on non-web (`web_audio/web_audio_driver_stub.dart:3-40`).
  - The Flutter `pubspec.yaml` has no audio plugin.
  - `crates/tonalang` has no cpal or other backend; cpal appears only for wasm32 in `audio_engine` (`crates/audio_engine/Cargo.toml:221`) and in `crates/tona` (Bevy app).
  - `AudioRouteManager` is a state model, not a device.
- In realtime mode, `startSixtyFpsTelemetry` sets `_useRealtimeClock = true` (`ctrl:413`), so `stepAudioAndCaptureTelemetry` takes the **local Dart simulation path** and returns before the FFI `step_audio_and_capture_telemetry` (`ctrl:845-884`). Rust renders only 512-frame blocks on mutations for scope/telemetry.
- **Net effect: the desktop Flutter studio is silent.** Live playback hasn't been confirmed by running it, but no output path exists in code.

### 3.3 Server

- The `tona-server` studio instance and each collab session also hold an `AudioRuntime`. They call `load_graph` on every edit inside the lock and render 512 frames for telemetry only (`collab/mod.rs:488-494`, `ffi_studio_state.rs:668-673`). That is wasted CPU, and it adds latency to every edit for all sessions.

### 3.4 Recommended audio target

- **One engine, three hosts.**
  - Web: `tonband_wasm` in an AudioWorklet. Main thread → worklet over `port` / SharedArrayBuffer command ring; worklet → UI telemetry ring at 60 Hz. This needs COOP/COEP headers from `tona-server` for SAB; fall back to `postMessage`.
  - Desktop/mobile: a cpal thread inside the FFI instance with a lock-free command queue (`set_param`, `load_graph_quantized`, `seek_warm`, `transport`).
  - Server: no audio, except offline renders and exports.
- **Edit routing.**
  - Param-only changes (the lens knows they are param-only) → `set_node_parameter`, smoothed in-node, no recompile.
  - Structural changes → compile _off_ the audio thread, then quantized swap with the existing wire crossfade.
- **Delete `tona_audio.js`** once the worklet passes the null test (Phase P1).

---

## 4. Persistence and projects

| Where                   | What                                                                                                                                                                                                                                                                                                           | Evidence                                                                       |
| ----------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------ |
| Native desktop          | FFI instance storage dir: explicit path, or `${systemTemp}/tona_studio_default_project` (or a per-PID test dir). Writes `workspace/main.tona`, `workspace/tracks/*.tona`, metadata, and the in-process jj state JSON.                                                                                          | `tona_native_executor_io.dart:120-145`, `ffi_studio_state.rs:432-460, 554-600` |
| Web (via `tona-server`) | **Server-side, global**: `TONA_STUDIO_STORAGE_DIR`, default `.tmp/tona_studio_workspace`, one project for _all_ browser clients. There is no browser persistence (no localStorage or IndexedDB in `lib/` or `web/`).                                                                                           | `tona_server.rs:602-613`                                                       |
| Collab sessions         | `TONA_SESSION_STORAGE_DIR` (default `.tmp/tona_sessions`): WAL, snapshot JSON, CAS `.tona`; optional cloud PUT                                                                                                                                                                                                 | `collab/mod.rs:260-274`, `collab/storage.rs`                                   |
| Multi-file              | `TonaWorkspace` with `main.tona` plus `tracks/*.tona` exists in the FFI. Collab has a separate `MultiFileRevisionDag` (`span_ot_dag.rs`), not wired from Flutter (no `multi_file_edit` sender in Dart).                                                                                                        | `ffi_workspace_ext.rs`, `span_ot_dag.rs:56+`                                   |
| Import/export           | Rust FFI commands exist for `.tona` v3 bundle, `.als` / `.mid` export, WAV sample load (`ffi_extended_commands.rs`; `workspace/export_*.rs`, `tona_bundle_v3.rs`). On web these produce files server-side; I found no browser download/upload plumbing apart from `pickAndUploadAudioFile` in `tona_audio.js`. | —                                                                              |

**Recommendation:**

- A project is a directory (`main.tona`, `tracks/`, `samples/` CAS, `project.json`).
- On desktop the canonical copy is local disk. On web it is IndexedDB (OPFS) as the local cache plus the server session as the shared copy.
- A collab session is _bound to_ a project ID, not the reverse.
- Export and import as a `.tona` bundle (zip via the `zip` crate) with browser download/upload through `package:web`.
- jj snapshots live next to the project on the server, and on desktop locally.

---

## Top 10 concrete defects (fix order)

1. Flutter `surgical_edit` schema mismatch, and the whole-doc replace (`ctrl:1024-1034`).
2. `tona-server` WS loop blocks on read, so passive peers get no pushes (`ws.rs:247-256`, `ws.rs:632-639`).
3. Single global `TonaNativeStudioInstance` for all web clients (`tona_server.rs:602-622`).
4. Two `CollabSessionManager`s (studio instance vs server), so the broadcast target is split (`ffi.rs:426-428` vs `tona_server.rs:586`).
5. Native desktop has no audio output (`web_audio_driver_stub.dart`, no backend in `tonalang/Cargo.toml`, `ctrl:845-884`).
6. Web audio is a JS lens approximation; the Rust worklet is unloaded and its factory undefined (`web/index.html:53`, `tona_rust_worklet.js:33`).
7. RBAC bypassed on the WS path (`ws.rs:278`).
8. Rebase is wrong past 256 revisions, and overlap rejects with no retry (`span_ot_dag.rs:29-50`, `types.rs:24`).
9. Compile plus `load_graph` inside the global sessions mutex on every edit (`collab/mod.rs:488-494`).
10. Hardcoded demo peers and pings (`live_sync_transport_panel.dart:115-145`, `collab_part:42-56`, `live_studio_app_shell.dart:385-390`); no peer removal on disconnect.
