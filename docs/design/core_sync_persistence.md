# Core, Sync and Persistence

How state moves between the Rust core, the Flutter UI, the disk and the server, and
how we make sure no work is ever lost, online or offline.

- Parent concept: [`studio_concept.md`](./studio_concept.md) (§3 architecture, §6 collab)
- Evidence: [`rust_core_boundary.md`](../audits/2026-10-05/rust_core_boundary.md),
  [`persistence_offline.md`](../audits/2026-10-05/persistence_offline.md),
  [`collab_engine.md`](../audits/2026-10-05/collab_engine.md)
- Work items: `TODO.md` milestones M0 (data-loss bugs), C (core extraction), M1, M8

## 1. Requirements (from the user)

1. **All business logic in Rust.** Flutter renders state and sends intents. Source
   rewriting, derivation of tracks/clips/devices, undo, sync (WebSocket and jj),
   persistence, settings, scheduling: Rust.
2. **Same Rust engine on every platform.** Native (desktop, mobile) via FFI + `cpal`;
   web via wasm (core in a Web Worker, audio in an AudioWorklet). No JS imitation.
3. **Never lose progress.** Every edit is on disk before the UI calls it saved, and on
   the server when online.
4. **Works offline.** Editing, playing and saving continue without a network, on web
   too. Work syncs when the connection returns.

## 2. Where we are (short)

| Problem                                                                                                                         | Evidence         |
| ------------------------------------------------------------------------------------------------------------------------------- | ---------------- |
| ~8,400 LOC of business logic in Dart + 1,060 LOC in `web/tonband.js`; ~42 % duplicates existing Rust                            | boundary §1      |
| Stringly-typed JSON RPC; every call returns full state (one `get_lens` measured at **72 MB**, 71.6 MB of it the jj sync bundle) | boundary §2.4    |
| 12 Dart↔Rust contract mismatches; every WS edit is rejected; UTF-16 offsets sent as UTF-8 bytes                                | boundary §2.3    |
| Web page load overwrites the server project with the starter                                                                    | persistence §2.1 |
| A truncated `studio_state.json` silently resets the project to the starter and overwrites `main.tona`                           | persistence §2.1 |
| Storage errors swallowed; read-only disk still answers "200 saved"                                                              | persistence §2.3 |
| No fsync anywhere; non-atomic `.tona`/WAL/blob writes; collab broadcasts before WAL append; WAL never replayed                  | persistence §2.3 |
| Web has zero local persistence and no offline mode; Dart keeps all UI state in memory                                           | persistence §3   |
| One global server project shared by every browser; CWD-relative storage dirs                                                    | persistence §1.4 |
| Studio core is gated behind the native-only `server` feature; `tonband_wasm` does not build at HEAD (4 small fixes, B1–B4)      | boundary §3      |

## 3. Target architecture

```mermaid
flowchart LR
  subgraph Native["Desktop / mobile app"]
    FN["Flutter UI"] -- "ClientMsg (bytes)" --> NH["tona_studio_native<br/>core thread"]
    NH -- "CoreEvent push (NativePort)" --> FN
    NH --> FS[("FsStore<br/>project dir")]
    NH --> CP["cpal audio thread"]
  end
  subgraph Web["Browser"]
    FW["Flutter UI (main thread)"] -- postMessage --> WW["tona_studio_wasm<br/>Core Worker"]
    WW -- postMessage --> FW
    WW --> OP[("OpfsStore / IdbStore")]
    WW -- MessagePort --> AW["AudioWorklet<br/>tonband_wasm"]
  end
  subgraph Server["tona-server"]
    SA["Session actor per project<br/>same tona_studio_core"] --> SS[("FsStore<br/>--data-dir")]
  end
  NH <-- "WS: commits, ops, ephemeral" --> SA
  WW <-- "WS: commits, ops, ephemeral" --> SA
```

The same `tona_studio_core` runs in all three places. Hosts only provide IO.

### 3.1 Crates

| Crate                  | Contents                                                                                                                                                                                                                                                                                                                       | Targets                |
| ---------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------- |
| `tona_studio_protocol` | Wire types only: `ClientMsg`, `CoreEvent`, `StudioIntent`, slices, deltas, `SaveState`, errors. `serde` + `schemars`.                                                                                                                                                                                                          | all                    |
| `tona_studio_core`     | IO-free state machine: workspace texts, revision log, intent validation and lowering to text edits, derived lenses, per-user undo, slice diffing, sync engine (outbox, rebase), `VersionStore` (jj), settings model, project replica with recovery. IO through traits: `ProjectStore`, `Clock`, `SyncTransport`, `EngineSink`. | native, wasm32, server |
| `tona_studio_native`   | `cdylib`: core thread, non-blocking `tona_core_send`, push via `NativeCallable.listener`, `FsStore` (fsync + flock), tungstenite WS client, `cpal` host fed by an `rtrb` ring                                                                                                                                                  | desktop, mobile        |
| `tona_studio_wasm`     | Dedicated Worker: `OpfsStore` (`FileSystemSyncAccessHandle`), `IdbStore` fallback, `web_sys::WebSocket` client, MessagePort to the worklet, Web Lock leader election                                                                                                                                                           | web                    |
| `tonband_wasm`         | `tonband` in an `AudioWorkletProcessor`                                                                                                                                                                                                                                                                                        | web                    |
| `tona-server`          | One actor per project running `tona_studio_core` with `FsStore`; WS only; agent sessions; offline renders                                                                                                                                                                                                                      | server                 |

`tonalang` keeps the language (lexer, parser, evaluator, formatter, lenses, compiler).
`tona_studio_core` depends on it and must not depend on `axum`, `tokio`, `agy-bridge`,
`cpal` or `std::fs`. A CI gate builds `tona_studio_core`, `tonalang` and
`tonband_wasm` for `wasm32-unknown-unknown`.

### 3.2 Protocol and code generation

- One Rust source of truth. `cargo xtask gen-dart-protocol` turns the `schemars` JSON
  Schema into Dart sealed classes, enhanced enums and (de)serialisers, plus golden
  fixtures. CI fails if generated code is stale.
- Rejected: `flutter_rust_bridge` v2 (needs a wasm threads build plus COOP/COEP, its
  per-call RPC model doesn't fit one long-lived core actor that owns OPFS, and it
  doesn't cover the server leg); protobuf (makes `.proto` the source of truth and needs
  a mapping layer).
- Unknown messages are errors on both sides. Text positions are always UTF-8 byte
  offsets computed in Rust; Dart never computes offsets for the protocol (the code
  editor sends `TextEdit` with UTF-16 positions tagged as such; Rust converts).

```rust
enum ClientMsg {
    Commit { client_seq: ClientSeq, intent: StudioIntent },  // durable, undoable
    Ephemeral(EphemeralMsg),        // param drag, cursor, selection: not logged
    Undo, Redo,
    Query(Query),                   // read-only (e.g. render preview, module catalog)
    Subscribe { slices: SliceSet },
    Session(SessionMsg),            // open/create project, join/leave, set role
}

enum CoreEvent {
    Snapshot { core_rev: Rev, slices: Slices },
    Delta { core_rev: Rev, caused_by: Option<ClientSeq>, deltas: Vec<SliceDelta> },
    Ack { client_seq: ClientSeq, save: SaveState },
    Rejected { client_seq: ClientSeq, reason: RejectReason },
    QueryResult { id: QueryId, result: QueryResult },
    SyncStatus(SaveState),
    RemoteEphemeral(EphemeralMsg),
    Recovery(RecoveryReport),
}
```

`StudioIntent` is the enum from concept §3.3 (clips, tracks, devices, params, steps,
markers, loop, tempo, text) plus Perform intents (`LaunchSection`, `LaunchClip`,
`StopTrack`, `SetLaunchQuantize`, `RecordPerformance`). Intents address stable IDs;
only `TextEdit` from the code editor carries spans, and always with `base_rev`.

### 3.3 UI sync model

- State is split into versioned **slices**: `Transport`, `Tracks`, `Arrangement`,
  `Devices`, `Params`, `Patterns`, `Code` (only while the editor is open), `History`,
  `Presence`, `Settings`, `Catalog`, `Sync`, `Perform` (only while the Perform view is
  open), `Chat`.
- On subscribe the UI gets a `Snapshot`; afterwards only `Delta`s (keyed diffs: about
  100 B for a param change, about 300 B for a clip move). No full-source or full-lens
  responses.
- Push, not poll: native via a Dart `NativePort`, web via Worker `postMessage`. The core
  is never called synchronously on the UI isolate.
- Telemetry (meters, scope, playhead) uses its own ring buffer and `ValueNotifier`s at
  frame rate, not `notifyListeners` on the whole controller.
- **Gestures**: a drag is a view-only preview in Dart (pure geometry from
  `TimelineViewport`). Parameter drags also send `Ephemeral(ParamDrag)` straight to the
  engine (latest value wins, one in flight). Release sends one `Commit`.
- **Stale suppression**: every `Delta` carries `core_rev` and `caused_by`; the client
  store ignores anything older than what it has.

### 3.4 What Dart is allowed to contain

- Generated protocol types and a generated client store (slices + selectors).
- Widgets, layout, painters, hit-testing, gesture previews, animations, focus/keyboard
  plumbing that maps keys to `StudioAction`s (the keymap itself is a Rust setting).
- Nothing else. Lint gate (in `scripts/lint_hygiene.py`) under `lib/src/core` and
  `lib/src/features`: no `RegExp` over Tona, no string interpolation that builds
  `.tona` code, no `'cmd':` literals, no `dart:io` file writes, no `SharedPreferences`.

## 4. Sync engine (in `tona_studio_core`)

- **Replica state** = `confirmed` (last server rev) + `pending` (outbox) →
  `speculative` (what the UI sees).
- **Commit path**: validate → lower to text edits against the current AST → append to
  the local log → durable flush → `Ack{SavedLocally}` → enqueue to the outbox.
- **Server ack** → `Synced`. Incoming remote ops are written to the local log
  **before** they are applied, then pending intents are **re-lowered** on the new
  confirmed state (intents survive concurrent edits far better than spans); code-editor
  text ops are transformed with span OT. If an intent no longer applies (e.g. its clip
  was deleted), the user sees a typed `Rejected`, never silent loss.
- **Reconnect**: `Hello{project_id, client_id, server_rev_acked, last_client_seq_acked}`
  → server `Catchup{ops}` + highest committed `client_seq` (re-sends are idempotent by
  `(client_id, client_seq)`). Gap beyond the history window → `SnapshotReset` plus the
  divergence policy below.
- **Divergence after long offline**: local line kept as jj bookmark
  `offline/<client>/<date>`, fast-forward to the server head, open the merge UI with A/B
  audition. Nothing is discarded.
- **Ephemeral channel** (not logged, ≤ 30–60 Hz): presence, live parameter drags,
  transport state, Perform-view launches (a launch is a performance action; it becomes
  durable only via `RecordPerformance`).
- **Undo** is per user and semantic: each local log record stores `(intent, inverse)`;
  undo is a normal commit of the inverse. The stack is rebuilt from the log on open
  (500 steps). jj restore is for the History drawer, not for Ctrl+Z.
- **Server session actor**: validate → transform → assign `rev` → append + fsync →
  apply → broadcast. No global lock, no global studio instance, no audio compile on the
  request path.

## 5. Persistence

### 5.1 Project layout (identical on native and OPFS)

```
<project_root>/                 native: <data dir>/tona/projects/<id>/ or a chosen folder
  project.json                  manifest {id, title, format_version, server_url?, session?}
  workspace/main.tona, tracks/    materialised text (atomic replace) for export and tooling
  log/<segment>.oplog           append-only records: [len u32][crc32c u32][kind u8][postcard]
  snapshots/<rev>.snap          compacted state, last 3 kept; snapshots/CURRENT points at newest
  sync.json                     sync cursor {server_rev_acked, last_client_seq_acked}
  vcs/objects/<sha256>          jj trees as content-addressed blobs (no 72 MB bundles)
  blobs/sha256/<ab>/<rest>      samples and media (tmp → verify hash → rename)
  chat/<chat_id>.jsonl          AI chat transcript (same record framing)
  ui/session.json               per-project UI: selection, zoom, scroll, open view
  quarantine/                   corrupt files moved aside with a reason file
  LOCK                          native flock; web Web Lock "tona:<project_id>"
```

Device settings live in `<config dir>/tona/device.json` (web: OPFS `/device.json`);
user settings in `user.json`. Native data dir comes from `dirs::data_dir()`; never
`%TEMP%`, never CWD-relative. The server requires `--data-dir`.

### 5.2 Durability rules

| Rule                                                                  | Native                                                                                                                      | Web (OPFS sync handle in the Worker)                |
| --------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------- |
| Log append                                                            | `write_all` + `sync_data` per group commit                                                                                  | `write` + `flush()`                                 |
| New file                                                              | create → write → `sync_all(file)` → `sync_all(dir)`                                                                         | `flush()`                                           |
| Replace (snapshot, `CURRENT`, `sync.json`, `.tona` mirrors, settings) | tmp → `sync_all` → `rename` → `sync_all(dir)`                                                                               | write new → `flush` → move; keep old until verified |
| Group commit                                                          | gesture end flushes immediately; typing batches ≤ 10 ms / 32 records; drag frames never logged                              | same                                                |
| Integrity                                                             | `len + crc32c` per record; first bad record truncates the tail into `quarantine/`                                           | same                                                |
| Ack                                                                   | "Saved locally" only after the flush returned Ok                                                                            | same                                                |
| Errors                                                                | typed `StoreError::{DiskFull, QuotaExceeded, PermissionDenied, Corrupt, Io}` → `SaveState::Error`; never logged-and-ignored | same                                                |

### 5.3 Snapshots and recovery

- Checkpoint every 500 records, 2 s idle, or explicit save. Never delete log segments
  that hold unsynced records.
- Open: take lock → read `CURRENT` (fall back to the newest snapshot that decodes, then
  to `workspace/*.tona` + full log) → replay → truncate a torn tail → report
  `RecoveryReport` to the UI → rebuild outbox and undo stack.
- **A project is never replaced by the starter because something failed to load.**
  Creating a starter is only the explicit `CreateProject` intent. Web startup sends
  `OpenProject{id}`, never `load_script`.

### 5.4 State → guarantee → location

| State                                                                               | Guarantee                                                | Location                                  |
| ----------------------------------------------------------------------------------- | -------------------------------------------------------- | ----------------------------------------- |
| Workspace text, arrangement, devices, mixer, steps, markers, comments, project meta | durable before "Saved locally"; on server after "Synced" | op log + snapshots (+ `.tona` mirrors)    |
| Live drag values, presence, Perform launches                                        | ephemeral                                                | — (release / `RecordPerformance` commits) |
| Undo stack                                                                          | durable (inverse stored per record)                      | op log                                    |
| Outbox                                                                              | durable                                                  | op log + `sync.json`                      |
| jj snapshots, bookmarks, forks                                                      | durable on create; auto after 2 s idle and per AI turn   | `vcs/`                                    |
| Samples and media                                                                   | durable on import; uploaded via the outbox               | `blobs/` (+ server CAS)                   |
| AI chat                                                                             | durable per turn                                         | `chat/`                                   |
| Per-project UI (selection, zoom, scroll, view)                                      | debounced 1 s                                            | `ui/session.json`                         |
| Device settings (audio device, rate, buffer, MIDI, UI scale)                        | durable on change                                        | `device.json`                             |
| User settings (theme, keymap, agent endpoint/model, name, server URL, layout)       | durable on change                                        | `user.json`                               |
| Role / membership                                                                   | server-assigned, cached for display                      | `project.json`                            |

### 5.5 Web specifics

- Core in a dedicated Worker (OPFS sync handles only exist there). `IdbStore` fallback
  with `durability: "strict"` when OPFS is missing; if neither works, fail loudly with
  "this browser cannot save offline".
- Call `navigator.storage.persist()` on first project; warn when not granted; warn at
  80 % quota; `QuotaExceeded` offers export.
- Multi-tab: Web Lock elects one writer tab; other tabs forward commits over
  `BroadcastChannel`; the next tab takes over when the leader closes.
- Real app-shell service worker (precache Flutter JS, CanvasKit, wasm, worklet, fonts)
  and a same-origin manifest, so a cold start works offline.

## 6. Save status in the UI

One `SaveState` enum from Rust; Dart only renders it as a small badge next to the
avatars:

| State                    | Badge                                                             |
| ------------------------ | ----------------------------------------------------------------- |
| Recovering               | "Recovering… (n ops)"                                             |
| Saved locally, no server | "Saved locally"                                                   |
| Offline with pending     | "Offline · N pending"                                             |
| Syncing                  | "Syncing N…"                                                      |
| Synced                   | "Synced"                                                          |
| Diverged                 | "Offline changes need merge" (opens merge UI)                     |
| Error                    | "Not saved: <reason>" in red, with Retry / Export / Choose folder |

The state machine is in [`persistence_offline.md` §4.9](../audits/2026-10-05/persistence_offline.md).

## 7. Verification

| Test                                                                                       | What it proves                                                 |
| ------------------------------------------------------------------------------------------ | -------------------------------------------------------------- |
| kill -9 / simulated power loss (`FaultyStore`) at every write step                         | every acked edit survives; torn tails quarantined              |
| Corrupt snapshot / state file                                                              | project restored from older snapshot or log, never the starter |
| Read-only dir, 1 MiB tmpfs, OPFS quota                                                     | UI shows "Not saved", no fake success                          |
| Server kill -9 mid-session                                                                 | clients re-send, no lost or duplicated edits                   |
| 3 replicas + server over a lossy, reordering transport (LibAFL/Nautilus)                   | identical final text hash; no silent drops                     |
| Playwright: edit → refresh; offline → edit → reload → online; two tabs; cold offline start | web persistence and offline work end-to-end                    |
| Contract: every `ClientMsg`/`CoreEvent` fixture round-trips Rust ↔ Dart                   | no protocol drift                                              |
| Size: response/delta after 100 edits                                                       | no full-state responses (delta < 1 KB for a clip move)         |
| FFI timing                                                                                 | no call on the UI isolate takes > 1 ms                         |
| wasm32 build gate                                                                          | core and audio engine build for the web                        |

## 8. Migration order

1. **Stop data loss now** (M0): web init must not overwrite the project; never reset to
   starter on parse failure; surface storage errors; atomic writes + fsync; drop
   `latest_sync_bundle` from responses and stop per-edit `studio_state.json` rewrites;
   fix collab WAL ordering and replay it; require `--data-dir`.
2. **wasm builds** (B1–B4) + CI gate.
3. **Protocol crate + Dart codegen**; fix all contract mismatches through it.
4. **Extract `tona_studio_core`** from the `server`-gated `ffi_*` / `collab` modules
   behind the IO traits; `ProjectStore` conformance suite.
5. **Native host** with a core thread and push channel; `FsStore`.
6. **Intents replace Dart rewriting**, worst first (arrangement → devices/params →
   key/tempo → sampler → comments → deep links/conflicts → undo). Delete the Dart
   duplicates as each lands.
7. **Web host**: Core Worker, OPFS, service worker, multi-tab.
8. **Sync engine + server session actors** (outbox, reconnect, divergence).
9. **Audio everywhere**: `cpal` native, worklet fed by the core; delete `web/tonband.js`.
10. **Settings and keymap** in the core with device/user/project scopes.
11. **Cleanup**: delete the legacy `main.dart` tree; enable the Dart lint gate (§3.4).
