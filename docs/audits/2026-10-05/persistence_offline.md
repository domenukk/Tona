# Tona audit: persistence, durability and offline operation

Read-only audit, 2026-10-05, git `HEAD 26bd295c` plus the uncommitted working tree
(`ffi.rs` and `ffi_studio_state.rs` carry large local diffs; line numbers below refer to the
working tree). Paths are repo-relative. Abbreviations:

| Short             | Path                                                           |
| ----------------- | -------------------------------------------------------------- |
| `ctrl`            | `tona/lib/src/core/bridge/tona_studio_controller.dart`         |
| `collab_part`     | `tona/lib/src/core/bridge/tona_studio_collab_tracks_part.dart` |
| `sampler_part`    | `tona/lib/src/core/bridge/tona_studio_sampler_part.dart`       |
| `exec_io`         | `tona/lib/src/core/bridge/tona_native_executor_io.dart`        |
| `bridge`          | `tona/lib/src/core/bridge/tona_rust_bridge.dart`               |
| `fss`             | `crates/tonalang/src/ffi_studio_state.rs`                      |
| `fse`             | `crates/tonalang/src/ffi_studio_events.rs`                     |
| `fec`             | `crates/tonalang/src/ffi_extended_commands.rs`                 |
| `server`          | `crates/tonalang/src/bin/tona_server.rs`                       |
| `cmod` / `cstore` | `crates/tonalang/src/collab/mod.rs` / `collab/storage.rs`      |

## TL;DR

- **Web loses work on every page load.** `initialize()` on web always sends
  `load_script` with the built-in starter script to the server (`ctrl:374-381`). The
  server's single global project is overwritten. Verified by experiment: after a
  "page load" the user's last edit is no longer the current source (only reachable
  through the in-process jj op log).
- **Web does not work offline at all.** Every command is `POST /api/vibe/command` with a
  3.5 s timeout (`bridge:84-106`). There is no Rust/wasm core in the browser, no
  IndexedDB/OPFS/localStorage, and the service worker is Flutter's self-unregistering stub.
  Offline edits live only in Dart memory and are gone on refresh.
- **Desktop persists, but fragile.** Native FFI writes everything on every edit to
  `$HOME/.local/share/tona_studio/default_project/studio_state.json` (`exec_io:121-134`).
  That survived `kill -9` in the experiment. But:
  - no `fsync` anywhere in `crates/tonalang` (power loss can lose or zero files);
  - a corrupt or truncated `studio_state.json` is **silently** treated as "no project".
    Startup then writes the starter project over it and over `workspace/main.tona`
    (verified: 43 revisions and the jj history were gone, with no log line);
  - write errors are swallowed. The UI gets `document_updated` even when nothing reached
    disk (verified with a read-only dir).
- **Write amplification grows without bound.** Every edit rewrites a pretty-printed JSON
  holding the whole in-process jj repo. jj commits are never pruned and each one stores
  the full file tree. Measured: about 23.5 KB per edit for a 4-line script, 1.1 MB after
  44 edits. Command responses grow too (74 KB → 121 KB after 3 edits), because
  `latest_sync_bundle` ships every commit.
- **Collab server storage** (WAL plus snapshot) exists, but:
  - it broadcasts _before_ the WAL append;
  - the WAL is appended outside the session lock, so it can be written out of order;
  - the WAL is never replayed on load (only `<hash>.json` is read);
  - there is no fsync;
  - snapshot failure returns an error _after_ peers already saw the edit.
- **Nothing UI-side is persisted:** preferences (46 fields), keymap, layout/panel sizes,
  selection, AI chat history, uploaded-sample catalog. Web sample uploads stay in JS memory
  only; the server upload fire-and-forgets with `.catch(() => {})`.
- **There is no outbox, reconnect, or rebase.** The WS has no `onDone` and no reconnect,
  and offline edits have no queue.

The proposed target model (§4) is local-first and Rust-only:

- A `ProjectStore` trait has two implementations, native fs and web OPFS (wasm in a Worker).
- An edit is acked to the UI only after its op-log record is durable.
- Recovery replays the log over the last snapshot.
- An outbox of `Commit{client_id, client_seq, base_rev}` is rebased via server OT on reconnect.
- Long divergence falls back to a jj fork plus merge UI.
- On web, a Web Lock elects a single writer per project.
- A visible save-state machine shows: Saved locally / Synced / Offline N pending / Error.

---

## 1. State inventory

Legend: **Mem** = in memory only. **Restore?** = read back at startup.

### 1.1 Project content (Rust-owned)

| State                                                                                                 | Owner                                                                                                                                                                                         | Persisted where / format                                                                                                                                                                                                                                       | When                                                                                                                 | Restore?                                                                                        | Evidence                                                |
| ----------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------- | ------------------------------------------------------- |
| `main.tona` source                                                                                    | Rust `StudioInnerState.source` (FFI instance; on web the single global server instance)                                                                                                       | (a) `<storage>/studio_state.json` field `source`; (b) mirror `<storage>/workspace/main.tona`; (c) every jj commit tree inside `studio_state.json`; (d) if a collab session is active: `<storage>/sessions/<hash>.json` + `.wal.jsonl` + `snapshots/<sha>.tona` | **every** mutation (`apply_new_source_and_persist` → `record_mutation_and_persist` → `persist_studio_state_to_disk`) | yes, from `studio_state.json` only (`ffi.rs:438-448`); the `.tona` mirror is **never read**     | `fss:438-478, 554-602, 649-685`                         |
| `tracks/*.tona`                                                                                       | Rust `workspace.track_sources`                                                                                                                                                                | `studio_state.json.workspace` + mirror `workspace/tracks/<id>.tona` + jj tree                                                                                                                                                                                  | every mutation                                                                                                       | yes (`studio_state.json`)                                                                       | `fss:450-458, 560-569`                                  |
| Arrangement clip edits                                                                                | `.tona` text (`.clip(...)` statements) + derived `metadata.arrangement_clips` (re-derived from source, `fss:660-664`) + Dart `_trackArrangementClips` (Mem)                                   | as source / metadata in `studio_state.json`                                                                                                                                                                                                                    | every event                                                                                                          | yes for Rust; Dart cache is rebuilt                                                             | `fse:205+`, `ctrl:189`                                  |
| Device/mixer params                                                                                   | `.tona` literals (scrub, `set_track_mix` statements); Dart `_activeDeviceDrive/...` (`ctrl:157-168`) are **Mem** literals                                                                     | source                                                                                                                                                                                                                                                         | every tick (each knob tick = full persist)                                                                           | source yes; Dart rack values no                                                                 | `fse:462`, `ctrl:157-168`                               |
| Project metadata (tempo map, comment pins, clips, `preferences_json`, `sample_cas_refs`, track files) | Rust `StudioProjectMetadata`                                                                                                                                                                  | `studio_state.json.metadata` and jj tree file `project_meta.json`                                                                                                                                                                                              | every mutation                                                                                                       | yes (`studio_state.json`); `project_meta.json` itself is never read back as the source of truth | `fss:20, 170-185, 416-418, 570-572`                     |
| jj snapshots / bookmarks / op log                                                                     | Rust in-process `TonaJjRepo` (not real jj; `workspace/jj_vcs.rs:143-153`)                                                                                                                     | serialised whole inside `studio_state.json.jj_repo`                                                                                                                                                                                                            | every mutation creates a commit + op (`jj_vcs.rs:526-562`); never pruned                                             | yes                                                                                             | `fss:573-578`                                           |
| Undo history                                                                                          | jj op log (global, not per user); `JjUndo`                                                                                                                                                    | in `studio_state.json`                                                                                                                                                                                                                                         | per mutation                                                                                                         | yes (op log), but "undo" = jj op undo for everyone                                              | `fse:907`, Dart `tona_studio_deeplink_jj_part.dart:124` |
| Event log (last 128)                                                                                  | Rust `event_log`                                                                                                                                                                              | `studio_state.json`                                                                                                                                                                                                                                            | per mutation                                                                                                         | yes                                                                                             | `fss:586-599`                                           |
| Revision counter / sha                                                                                | Rust                                                                                                                                                                                          | `studio_state.json`                                                                                                                                                                                                                                            | per mutation                                                                                                         | yes; but `collab_create_or_join` then overwrites `guard.revision` with the _session_ revision   | `ffi_workspace_ext.rs:321-333`                          |
| Uploaded samples (`LoadCustomSampleWav`, `RegisterSampleCasAsset`)                                    | Rust `runtime.sample_bank` + `metadata.sample_cas_refs`                                                                                                                                       | blob `<storage>/assets/cas/<sha256>` (plain `fs::write`, error only `eprintln!`)                                                                                                                                                                               | on upload                                                                                                            | refs yes; **decoded `sample_bank` is not re-hydrated from CAS at startup** (no loader found)    | `fec:90-140`, `fse:774-798`                             |
| Web sample upload                                                                                     | JS `sampleBuffers` map in `web/tona_audio.js`; best-effort `POST /api/samples/upload` (`.catch(() => {})`) → `save_uploaded_sample` into the server's global samples dir, not the project CAS | Mem (browser) / server disk (not project-linked)                                                                                                                                                                                                               | on pick                                                                                                              | no (browser); not linked to the project                                                         | `web/tona_audio.js:995-1030`, `server:348-410`          |
| Comment pins                                                                                          | Rust `metadata.comment_pins` (+ pins derived from `@pin` in source); collab `comment_threads` in the session record; Dart `_timelineCommentPins` (Mem)                                        | `studio_state.json`, `sessions/<hash>.json`                                                                                                                                                                                                                    | per event                                                                                                            | Rust yes; Dart user-created pin ids (`_userCreatedPinIds`) no                                   | `fse:640`, `ctrl:199-201`, `cstore` record              |
| Presets                                                                                               | built-in Rust tables (`presets.rs:37`); no user presets                                                                                                                                       | n/a                                                                                                                                                                                                                                                            | n/a                                                                                                                  | n/a                                                                                             | `crates/tonalang/src/presets.rs`                        |

### 1.2 Collaboration state

| State                                                                              | Where                                                                                                                                                                                               | Persisted                                                                                                                                      | Restore?                                               | Evidence                                          |
| ---------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------ | ------------------------------------------------- |
| Session source / revision / history (≤256, each entry with full `source_snapshot`) | `ActiveCollabSession` in a `CollabSessionManager`                                                                                                                                                   | `sessions/<hash>.json` (atomic tmp+rename, **no fsync**), `sessions/<hash>.wal.jsonl` (append, no fsync), `snapshots/<sha>.tona` (plain write) | lazily from `<hash>.json` only; **WAL never replayed** | `cstore:94-140, 199-221, 266-309`, `cmod:752-775` |
| Two managers                                                                       | FFI instance has its own manager rooted at the _studio_ storage dir (`ffi.rs:427-428`); `tona-server` has a second one at `TONA_SESSION_STORAGE_DIR` (default `.tmp/tona_sessions`, `cmod:260-274`) | two separate trees                                                                                                                             | —                                                      | —                                                 |
| Peers / presence / role                                                            | Mem (server); Dart `_activeSessionRole = owner` (`ctrl:175`)                                                                                                                                        | no                                                                                                                                             | no                                                     | `cmod:171` (`peers: Vec::new()` on hydrate)       |
| Session membership (which hash)                                                    | Dart `_sessionHash = 'live8f4a2c1e'` constant default (`ctrl:117`), deep link `#s=`                                                                                                                 | no                                                                                                                                             | from URL only                                          | `ctrl:117`                                        |

### 1.3 Client/UI state (Dart, all in memory)

| State                                   | Evidence                                                                                                                                                  | Persisted?                       |
| --------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------- |
| `StudioPreferences` (46 fields, 9 tabs) | `ctrl:88`; `updatePreferences` `sampler_part:421-440` sends 4 fields as `save_preferences` → `metadata.preferences_json` (project scope, never read back) | no (except that write-only copy) |
| Keymap profile / custom bindings        | `KeymapController` (`core/input/keymap_controller.dart:55`), always starts on `abletonLive12`                                                             | no                               |
| Theme                                   | `StudioThemeManager` (`features/preferences/theme_manager.dart:275`)                                                                                      | no                               |
| Layout / panel sizes / docking          | `DockingLayoutEngine` (`features/studio/docking_layout_engine.dart:52`), `ctrl:89-91`                                                                     | no                               |
| Selected track/view/tab/clip/cursor     | `ctrl:101-108, 188`; Rust has `active_track_id`/`active_track_file` (Mem, `ffi.rs:401-403`, not in `PersistedStudioState`)                                | no                               |
| AI chat history                         | `_agentHistory` (`ctrl:113`, inserts `ctrl:1108`, `collab_part:440`); Rust side is stateless per turn                                                     | no                               |
| Uploaded sample catalog                 | `_uploadedSamples` (`ctrl:81`, `sampler_part:261-284`)                                                                                                    | no                               |
| Backend mode                            | `preferences.collab.backendMode` default `localOfflineOnly` (`studio_preferences_models.dart:493-504`), read once at boot on web only (`ctrl:398-402`)    | no                               |

### 1.4 Storage locations by host

| Host                                         | Storage root                                                                                                                                                                                                        | Evidence                                |
| -------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------- |
| Desktop FFI                                  | `TONA_STUDIO_STORAGE_DIR` → else `$HOME/.local/share/tona_studio/default_project` → else `systemTemp/tona_studio_default_project` (Windows has no `HOME`, so it lands in `%TEMP%`); tests use `systemTemp/..._$pid` | `exec_io:121-134`                       |
| FFI with null path                           | `std::env::temp_dir()/tona_studio_sessions`                                                                                                                                                                         | `ffi.rs:772-773`                        |
| `tona-server` studio (all browsers share it) | `TONA_STUDIO_STORAGE_DIR` else **CWD-relative** `.tmp/tona_studio_workspace`                                                                                                                                        | `server:602-613`                        |
| `tona-server` collab                         | `TONA_SESSION_STORAGE_DIR` else CWD-relative `.tmp/tona_sessions`; optional HTTP PUT replica (synchronous, 2.5 s timeout, on every save)                                                                            | `cmod:260-274`, `cstore:22-23, 126-137` |
| Web browser                                  | nothing (no persistence packages in `pubspec.yaml`; no IndexedDB/OPFS/localStorage in `lib/` or `web/`)                                                                                                             | `tona/pubspec.yaml`                     |

There is exactly **one project per storage root**. The server keeps one global project, not
one per project or per client. There is no project-directory concept, and the
`defaultProjectDirectory` preference is dead.

---

## 2. Failure-mode analysis

### 2.1 Experiment

Setup: `target/debug/tona-server` (built 19:57 today), port 3917, both storage env vars
pointed at a temp dir, a scratch Python driver, and the REST collab edit endpoint (it is the
same `apply_surgical_edit` path the WS uses).

| Step                                                                        | Result                                                                                                                                                            |
| --------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Fresh boot                                                                  | `studio_state.json` = 58,687 B (starter + initial jj repo)                                                                                                        |
| 3× `load_script` (4-line script)                                            | rev 2/3/4; `studio_state.json` 77,540 → 101,712 → 125,884 B (**+~23.5 KB per edit**); response size 74,358 → 97,868 → 121,378 B (**grows per edit**)              |
| Collab session `persisttest1` + 2 edits                                     | snapshot rev 3, WAL 3 lines                                                                                                                                       |
| `kill -9` server, restart                                                   | studio rev 4 with `USER_EDIT_3` ✔; session rev 3 ✔ (page cache survives a process kill; a power loss is not covered, see §2.3)                                  |
| Simulate web page load (`load_script` with starter, as `ctrl:374-381` does) | rev 5; user edit **no longer current source** ✘                                                                                                                   |
| 40 more edits                                                               | `studio_state.json` = **1,116,930 B** after 44 commits                                                                                                            |
| Truncate `studio_state.json` to 5,000 B, restart                            | studio comes up at **rev 1 with the starter**; `workspace/main.tona` overwritten (`GROWTH_39` gone); `studio_state.json` rewritten to 58,687 B; **no log line** ✘ |
| Make storage dir read-only, send edit                                       | HTTP 200 `document_updated` rev 2; disk unchanged; only stderr `write main.tona failed: Permission denied` ✘                                                      |

The test server was stopped afterwards, and all files stayed under the temp dir.

### 2.2 Scenario table

| Scenario                                                | What is lost today                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             | Why (evidence)                                                                                                                                       |
| ------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| **(a) Web tab refresh/close**                           | All Dart UI state (prefs, layout, selection, chat, sample catalog, uploaded sample audio). **Worse: the reload's `initialize` overwrites the server project with the starter script** (prior source only recoverable via jj op restore). Edits still in flight (3.5 s timeout) are lost.                                                                                                                                                                                                                       | `ctrl:374-381`, `bridge:84-106`, no browser storage                                                                                                  |
| **(b) Desktop crash / kill -9**                         | Since the last completed persist: nothing, _if_ the OS survives (every edit is persisted synchronously before the response, `fss:601`). UI-only state is all lost. Power loss / kernel panic: no `fsync` on files or directories, so the rename can land before the data. On ext4 `auto_da_alloc` usually helps for rename-over, but with no guarantee; `workspace/*.tona` uses plain truncate+write. A torn `studio_state.json` leads to a **silent full reset** (see the truncation experiment).             | `fss:432-436` (`.ok()?` swallows parse errors), `ffi.rs:449-456, 499` (persist starter immediately), no `sync_all` anywhere (`rg sync_all` = 0 hits) |
| **(c) tona-server restart/crash**                       | Studio: same as (b), and then the **next browser load resets it** (a). Collab: `<hash>.json` restored. A revision whose WAL append succeeded but snapshot write did not is lost (WAL not replayed, `cmod:765-769`). Peers, presence and roles are lost. Clients aren't told: no WS `onDone` and no reconnect (`collab_part:374-405`).                                                                                                                                                                          | as cited                                                                                                                                             |
| **(d) Network loss on web**                             | The app keeps "working" only in Dart memory. Each command returns `{'status':'error','message':'HTTP bridge transport error…'}` → banner (`ctrl:1110-1111`). `loadScript` has already set `_sourceCode` optimistically (`ctrl:559-561`), so the UI shows text the server never got. There is no queue: on refresh it's gone, and on reconnect nothing re-sends. Lens/compile/completions are server-only, so the UI degrades. Audio (JS `tona_audio.js`) keeps playing the last schedule.                      | `bridge:78-107`, `ctrl:936-941`                                                                                                                      |
| **(e) Two tabs / two desktop instances on one project** | Web: both tabs hit the same global instance (`server:602-622`). Each tab's init resets to starter. Edits are last-writer-wins full-source `load_script` (stale responses overwrite). Desktop: two FFI instances on one dir each hold full in-memory state and both write the fixed tmp name `studio_state.json.tmp` (`fss:470`), so the whole file is last-writer-wins and a tmp can be clobbered mid-write. There is no lock file.                                                                            | as cited                                                                                                                                             |
| **(f) Disk full / write error**                         | Swallowed. `persist_studio_state_to_disk` returns `()`. Directory/track write errors are only `eprintln!`, a tmp-write failure is silently ignored (`if fs::write(tmp).is_ok() && …`, `fss:472`), and a serialisation failure is silent (`if let Ok`, `fss:469`). The UI receives success. Collab `sync_authoritative_source` uses `let _ =` for both WAL and snapshot (`cmod:393-394`). CAS sample write failure → `eprintln!`, response still success (`fec:105-107`). Web sample upload `.catch(() => {})`. | as cited; confirmed by the read-only experiment                                                                                                      |

### 2.3 Durability details

| Concern                    | Finding                                                                                                                                                                                                                                                                                                                                                                                                             | Evidence                                                  |
| -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------- |
| Atomic rename              | `studio_state.json` and `sessions/<hash>.json`: yes (tmp+rename). `workspace/*.tona`, WAL, CAS `.tona`, sample CAS blobs: no.                                                                                                                                                                                                                                                                                       | `fss:447-476`, `cstore:100-121, 157-163, 213-219`         |
| fsync                      | none (files or parent dirs)                                                                                                                                                                                                                                                                                                                                                                                         | `rg "sync_all\|sync_data"` over `crates/tonalang/src` → 0 |
| CAS blob correctness       | `write_content_addressed_snapshot` skips writing if the file `exists()`. A torn blob is therefore permanent and never verified against its hash on read.                                                                                                                                                                                                                                                            | `cstore:157-165, 182-191`                                 |
| WAL vs snapshot ordering   | In-memory apply and **broadcast under the lock** (`cmod:531`). Then WAL append **outside** the lock (`cmod:535`): concurrent requests can append rev N+1 before rev N. Then the snapshot, whose `?` error returns HTTP 409 even though peers already applied the edit (`cmod:541`).                                                                                                                                 | `cmod:462-543`                                            |
| WAL use                    | write-only: read only by `GET /api/sessions/<h>/snapshots` and tests, never for recovery                                                                                                                                                                                                                                                                                                                            | `ws.rs:562`, `cmod:752-775`                               |
| WAL/snapshot size          | each WAL line and each of ≤256 history entries embeds the full `source_snapshot`, so the snapshot JSON is rewritten at O(256·size) per edit                                                                                                                                                                                                                                                                         | `cmod:503-519`, `types.rs:24`                             |
| Long rebase                | a stale `base_revision` older than the 256 window is rebased against incomplete history and silently gives wrong offsets                                                                                                                                                                                                                                                                                            | `collab_engine.md` §1.2                                   |
| jj timing                  | a jj commit per mutation (per knob tick), not debounced; `autoSnapshotJjWorkingCopy` pref ignored                                                                                                                                                                                                                                                                                                                   | `fss:573-578`, prefs audit                                |
| `studio_state.json` growth | O(edits × project size): the jj repo with full trees is never pruned; pretty-printed; rewritten synchronously on the UI isolate on desktop (FFI is sync)                                                                                                                                                                                                                                                            | `jj_vcs.rs:526-562`, experiment                           |
| Corrupt state handling     | parse error leads to a silent fresh starter, which immediately overwrites disk (data destroyed rather than quarantined)                                                                                                                                                                                                                                                                                             | `fss:432-436`, `ffi.rs:438-456, 499`                      |
| Reset command              | `reset_project_to_starter` deletes every `*.json` in the storage dir and `sessions/`                                                                                                                                                                                                                                                                                                                                | `fse:177-203`                                             |
| Desktop startup            | `main.dart:38-43` passes `restoreFromDisk: true`, so the restore path runs. If `restoreFromDisk` were false and no explicit dir was given, `initialize` dispatches `reset_project_to_starter` (`ctrl:332-345`), a dangerous default for any other entry point. Afterwards `collab_create_or_join` replaces `guard.source/revision` with the FFI session's copy (`ffi_workspace_ext.rs:321-333`) without persisting. | as cited                                                  |

---

## 3. Offline behaviour today

| Area                               | Current behaviour                                                                                                                                                                                                                                                                                                                                                 | Evidence                                                               |
| ---------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------- |
| Backend modes                      | `localOfflineOnly` (default), `embeddedLanHost` (label only), `customRemoteServer`. Read once at boot, web only. Prefs are never loaded before boot, so the mode is always `localOfflineOnly`. On web "offline only" still means **every command goes to the server over HTTP**; it only suppresses the WS.                                                       | `studio_preferences_models.dart:493-504`, `ctrl:398-402`, prefs audit  |
| Web: service worker / manifest     | `web/index.html` has no manifest link (removed for SSO CORS; `web/manifest.json` still exists). The built `flutter_service_worker.js` is Flutter's self-unregistering stub (784 B). No app-shell caching, so a cold offline load fails entirely.                                                                                                                  | `web/index.html:44-55`, build output                                   |
| Web: compute                       | No Rust in the browser for the studio. `collab`, `ffi*`, `workspace` studio state are behind feature `server`, which pulls `tiny_http`/`agy-bridge` (not wasm-compatible), and they use `std::fs` directly. `wasm.rs` exposes only compile/completions/analysis. `tonband_wasm` links `tonalang` without `server`.                                                | `crates/tonalang/src/lib.rs:14-29`, `Cargo.toml [features]`, `wasm.rs` |
| Desktop offline                    | Fully local FFI instance; persists to the single default project dir (§1.4). Works offline. Collab is the in-process manager (no network).                                                                                                                                                                                                                        | `exec_io:121-145`, `ctrl:308-373`                                      |
| Edits made offline, then reconnect | No outbox, no `client_seq`, no rebase. WS: no `onDone`, no reconnect loop (`collab_part:374-405`). Flutter's WS edit is a whole-document replace with the wrong schema (`collab_engine.md` §1.3). Server receive overwrites local un-acked text (`collab_part:535-549`). **Offline work on web is unrecoverable; offline work on desktop never syncs to anyone.** | as cited                                                               |

---

## 4. Target design: durable, offline-first, Rust-only

### 4.1 Principles

1. **Local first.** Every client holds the authoritative _local replica_ of each open
   project. The server is a peer that orders and shares commits, not a remote filesystem.
2. **Write-ahead before ack.** The UI shows an edit as "saved" only after its op record is
   durable in the local store. The optimistic preview may render earlier, but the save
   badge is driven by durability.
3. **One Rust core, two storage backends.** All logic lives in Rust: op log, snapshotting,
   recovery, outbox, rebase, quota handling. Dart/JS only host it. Native uses `std::fs`;
   web uses OPFS via a wasm adapter. Both use the same crate, the same tests, and the same
   fuzz targets.
4. **Fail loudly.** Every storage error becomes a typed `StoreError`. It reaches the UI as
   `SaveState::Error`. Corrupt data is quarantined, never overwritten.

### 4.2 Crate layout (proposal)

```
crates/tona_project_store/          (no_std + alloc core, feature "native" / "web")
  src/model.rs        ProjectId, ClientId, Rev, ClientSeq, OpId (ULID), Sha256
  src/op.rs           CommittedOp { Text(TextEdit), Intent(StudioIntent) } + inverse
  src/record.rs       LogRecord framing: [len u32][crc32c u32][kind u8][payload postcard]
  src/store.rs        trait ProjectStore { append, flush_durable, read_log, write_snapshot,
                      read_snapshot, put_blob, get_blob, list, lock } -> Result<_, StoreError>
  src/engine.rs       ProjectReplica: apply, checkpoint, recover, outbox, rebase
  src/native_fs.rs    FsStore (std::fs, fsync file + dir, flock)
  src/web_opfs.rs     OpfsStore (FileSystemSyncAccessHandle in a dedicated Worker)
  src/web_idb.rs      IdbStore fallback (Safari < 17 / private mode), same trait
  fuzz/               LibAFL harnesses (record decode, recovery, rebase)
```

`tonalang`'s `StudioInnerState` stops calling `std::fs`. It owns a `ProjectReplica<S:
ProjectStore>`. The studio core moves out of the `server` feature, so that it builds for
`wasm32-unknown-unknown` (no `tiny_http`, no `agy-bridge`).

### 4.3 On-disk / OPFS layout (identical on both)

```
<project_root>/                       native: <user data dir>/projects/<project_id>/  (or a user-chosen dir)
  project.json                        ProjectManifest {id, title, created, format_version, server_url?, session_hash?}
  workspace/main.tona, tracks/*.tona      materialised text (atomic writes; export/interop view)
  log/00000000000000000001.oplog      segment files, append-only LogRecord stream
  log/...                             new segment every 4 MiB or at checkpoint
  snapshots/<rev>.snap                compacted ProjectSnapshot (postcard + zstd), last 3 kept
  snapshots/CURRENT                   points at newest valid snapshot (atomic replace)
  outbox/                             (logical; outbox = log records with synced=false, tracked by sync cursor)
  sync.json                           SyncCursor {server_rev_acked, last_client_seq_acked} (atomic replace)
  blobs/sha256/ab/cdef…               content-addressed samples (write tmp → verify hash → rename)
  jj/                                 jj store (snapshots/bookmarks/forks) – debounced, not per edit
  ui/session.json                     project-scoped UI (selected track, layout per project, open files)
  chat/<chat_id>.jsonl                AI chat transcript (append-only, same record framing)
  quarantine/                         corrupt files moved here with a reason file
  LOCK                                native: flock; web: Web Lock name "tona:<project_id>"
device settings:  native <config dir>/tona/device.json      web: OPFS /device.json
user settings:    native <config dir>/tona/user.json        web: OPFS /user.json (+ server sync later)
```

Native root: `dirs::data_dir()` (`~/.local/share`, `~/Library/Application Support`,
`%APPDATA%`). Never `%TEMP%`. A "project directory" chooser maps to `project_root`.

### 4.4 Write path and durability rules

```mermaid
sequenceDiagram
  participant UI as Dart UI
  participant R as Rust ProjectReplica
  participant S as ProjectStore
  participant N as Net (outbox)
  UI->>R: Commit intent (client_seq++)
  R->>R: validate + lower to TextEdit vs current AST
  R->>S: append LogRecord{op, client_seq, base_rev, local_rev}
  R->>S: flush_durable() (group commit ≤ 10 ms / per gesture end)
  S-->>R: Ok
  R-->>UI: Ack{client_seq, local_rev, text_ops, lens_delta, save=SavedLocally}
  R->>N: enqueue (outbox)
  N-->>R: ServerAck{client_seq, rev}
  R->>S: append SyncAck record; update sync.json lazily
  R-->>UI: save=Synced
```

Rules:

| Rule                                                                  | Native                                                                                                                                                            | Web (OPFS sync handle in Worker)                                                        |
| --------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| Log append                                                            | `write_all` then `File::sync_data` per group commit                                                                                                               | `SyncAccessHandle.write` then `.flush()`                                                |
| New file / segment                                                    | create → write → `sync_all(file)` → `sync_all(parent dir)`                                                                                                        | `flush()` (OPFS has no dir fsync)                                                       |
| Replace (snapshot, `CURRENT`, `sync.json`, `.tona` mirrors, settings) | write `name.tmp.<pid>.<nonce>` → `sync_all` → `rename` → `sync_all(dir)`                                                                                          | write new file → `flush` → `move()`/rename; keep previous until the new one is verified |
| Group commit                                                          | Gesture-end commits flush immediately. Text typing batches up to 10 ms or 32 records. Live drag frames are **ephemeral, never logged** (concept §2.3, TODO M1.4). | same                                                                                    |
| Record integrity                                                      | `len + crc32c` per record. On replay, the first bad CRC truncates the tail: torn-tail detection, then quarantine the tail bytes.                                  | same                                                                                    |
| Ack ordering                                                          | UI "Saved locally" only after flush returns Ok                                                                                                                    | same                                                                                    |
| Errors                                                                | `StoreError::{QuotaExceeded, DiskFull, PermissionDenied, Corrupt{path}, Io}`, propagated to the response and `SaveState::Error`; never `eprintln!`-and-continue   | same                                                                                    |

### 4.5 Snapshots, compaction, recovery

- **Checkpoint** every 500 records, every 2 s idle, or on explicit save. Write
  `snapshots/<rev>.snap`: full workspace text, metadata, comment pins, sample refs, outbox
  cursor. Then atomically update `CURRENT`. Keep the last 3 snapshots. Delete log segments
  entirely below the oldest kept snapshot **and** below `server_rev_acked` (never drop
  unsynced records).
- **Recovery** (`ProjectReplica::open`):
  1. Take the lock.
  2. Read `CURRENT`. If it is invalid, fall back to the newest snapshot that decodes; if
     none decodes, rebuild from `workspace/*.tona` and log from genesis.
  3. Replay log records with `local_rev > snapshot.rev` in order.
  4. Stop at the first CRC/decode failure, move the tail to `quarantine/`, and report
     `RecoveryReport{replayed, truncated_bytes, quarantined}` to the UI.
  5. Re-materialise the `.tona` mirrors.
  6. Rebuild the outbox (records with no `SyncAck`).
- **Never** replace a project with the starter because something failed to parse. Starter
  creation is an explicit `CreateProject` intent only. Delete the current "corrupt → starter
  → overwrite" path (`fss:432-436`, `ffi.rs:449-456, 499`) and the "web init sends
  `load_script` starter" path (`ctrl:374-381`). Web init must call `OpenProject{project_id}`.

### 4.6 Outbox, reconnect and rebase

- Every local commit carries `{client_id, client_seq (monotonic, persisted), base_rev
(last server rev the client had applied), op}`.
- **Connected:** the outbox drains as a pipeline, at most 64 in flight. The server answers
  `Ack{client_seq, rev}` or `Reject{client_seq, reason}`. Incoming `Ops{rev, author, ops}`
  are transformed against pending local ops (central-server OT, `collab_engine.md` §2.2) and
  appended to the log as `RemoteOp` records _before_ they are applied, so they are durable
  too.
- **Reconnect handshake:** client → `Hello{project_id, client_id, server_rev_acked,
last_client_seq_acked}`. The server replies with `Catchup{ops since server_rev_acked}` and
  the highest `client_seq` it has already committed for that client (so duplicate sends are
  idempotent). The client transforms its outbox over the catch-up ops, then re-sends the
  remaining records with the new `base_rev`.
- **Intents** (SetParam, MoveClips, ...) are re-lowered by the server against the current
  AST, so they almost always survive. Text ops that overlap are transformed; if a transform
  is impossible, the server returns `Conflict{client_seq, ours, theirs}`.
- **Long offline / divergence policy.** The trigger is the gap > 10 000 revs, more than 200
  conflicting ops, or a server snapshot newer than the history window. Then:
  1. The client keeps its local line as a **jj bookmark** `offline/<client>/<date>` on top
     of the last common server rev.
  2. It fast-forwards to the server head.
  3. It opens the merge UI (the existing `JjMerge::Conflicted` plus Cue-Bus A/B audition).
  4. Nothing is discarded; the fork stays until the user resolves or deletes it.

### 4.7 Server durability

| Item           | Rule                                                                                                                                                                                                                                                                              |
| -------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Ownership      | One actor per session/project (own thread/task, own store), no global mutex; no global studio instance (delete `server:602-613`). Compiling for audio is not the server's job.                                                                                                    |
| Order          | validate → transform → assign `rev` → **append to the session log + fsync** → apply in memory → **then** broadcast `Ops` and `Ack`. A crash before the fsync means the client never got the ack and will re-send (idempotent by `(client_id, client_seq)`).                       |
| Log + snapshot | Same `tona_project_store` crate (`FsStore`) and the same recovery code as clients. The snapshot holds text only, not a 256× copy of the full source per entry.                                                                                                                    |
| Retention      | Keep the full op log until a jj checkpoint (every N=200 revs or 5 min); then segments may be compacted, but `Catchup` from any client's `server_rev_acked` is guaranteed for 30 days. Beyond that a client gets `SnapshotReset{rev, snapshot}` plus the divergence policy (§4.6). |
| Replication    | Optional object-store replica of snapshots + sealed segments, done async (not inside the request path as the current `cloud_http_put` is).                                                                                                                                        |
| Storage dir    | Required explicit `--data-dir` (fail loudly if missing). No CWD-relative `.tmp/...` defaults.                                                                                                                                                                                     |

### 4.8 Web specifics (Rust core in a Worker)

- **Topology:** Flutter UI (main thread) ↔ `postMessage` ↔ **Core Worker** (wasm:
  `tonalang` core + `tona_project_store` + net client) ↔ AudioWorklet (`tonband_wasm`,
  graph/params over `MessagePort`). The core never runs on the main thread.
- **Storage:** OPFS via `createSyncAccessHandle()`, which is only available in dedicated
  Workers. That is the reason the core lives there. If it is unavailable (old Safari, some
  private modes), use the `IdbStore` with the same trait (records as IDB values keyed by
  `(segment, offset)`, transaction `durability: "strict"`).
- **Persistence request:** call `navigator.storage.persist()` on the first project creation,
  surface the result (`persisted: false` → warning badge "Browser may evict data"). Monitor
  `navigator.storage.estimate()`, warn at 80 % of quota, and at quota exceeded raise
  `SaveState::Error(QuotaExceeded)` with an export action.
- **Multi-tab:**
  - `navigator.locks.request("tona:<project_id>", {mode: "exclusive"})` elects the single
    writer tab, whose Worker owns the OPFS handles.
  - Other tabs act as followers. They send commits to the leader over `BroadcastChannel
("tona:<project_id>")`, and the leader broadcasts acks/ops.
  - On leader close, the lock is released and the next tab takes over, reopening the store
    and running recovery.
  - The OPFS sync handle is itself exclusive, which gives a second safety net.
- **App shell offline:** a real service worker (Workbox-style precache of `main.dart.js`,
  canvaskit, wasm, worklet JS, fonts; network-first for `/api`). Re-add a manifest served
  without SSO redirects (same-origin static path, or an inlined data URL). Without this, a
  cold offline start is impossible even with OPFS.
- **Desktop parity:** same crate, `FsStore`. The FFI calls into the core move off the UI
  isolate (a background isolate or Rust-side thread plus a reply port), so fsync never janks
  frames.

### 4.9 Sync/connection state machine

```mermaid
stateDiagram-v2
  [*] --> Opening
  Opening --> Recovering: store opened
  Recovering --> LocalReady: replay ok
  Recovering --> ErrorState: unrecoverable / lock held
  LocalReady --> Connecting: server configured
  LocalReady --> OfflineIdle: no server / localOnly
  Connecting --> CatchingUp: Hello accepted
  Connecting --> OfflineBackoff: net error
  CatchingUp --> Synced: outbox empty
  CatchingUp --> Syncing: outbox non-empty
  Syncing --> Synced: all acked
  Synced --> Syncing: local commit
  Syncing --> OfflineBackoff: disconnect
  Synced --> OfflineBackoff: disconnect
  OfflineBackoff --> Connecting: backoff timer / online event
  OfflineBackoff --> OfflinePending: local commit
  OfflineIdle --> OfflinePending: local commit
  OfflinePending --> Connecting: online event
  CatchingUp --> Diverged: gap beyond window / conflicts
  Diverged --> Syncing: user resolved merge
  ErrorState --> Recovering: user retry
  Synced --> ErrorState: StoreError
  Syncing --> ErrorState: StoreError
  OfflinePending --> ErrorState: StoreError
```

UI badge mapping (one typed `SaveState` enum emitted by Rust; Dart only renders it):

| State                                       | Badge                                                              |
| ------------------------------------------- | ------------------------------------------------------------------ |
| `Recovering`                                | "Recovering… (n ops)"                                              |
| `LocalReady` / `OfflineIdle` with 0 pending | "Saved locally"                                                    |
| `OfflinePending` / `OfflineBackoff`         | "Offline · N pending"                                              |
| `Syncing`                                   | "Syncing N…"                                                       |
| `Synced`                                    | "Synced · rev R"                                                   |
| `Diverged`                                  | "Offline changes need merge" (opens merge UI)                      |
| `ErrorState`                                | "Not saved: <reason>" (red; actions: retry, export, choose folder) |

Exponential backoff: 0.5 s → 30 s with jitter. `online`/`offline` events and the WS close
reason nudge the backoff timer.

### 4.10 State → durability → location → restore

| State                                                                                       | Durability guarantee                                                                                                        | Storage location                                            | Restore path                                                                   |
| ------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------- | ------------------------------------------------------------------------------ |
| Workspace text (`main.tona`, `tracks/*.tona`)                                               | durable before the "Saved locally" ack; synced after server ack                                                             | op log + snapshots (+ `.tona` mirrors)                      | snapshot + log replay at open                                                  |
| Arrangement / clips / devices / mixer / steps                                               | same (they are text via intents)                                                                                            | same                                                        | same                                                                           |
| Live drag values                                                                            | ephemeral (not persisted); only the release commit is                                                                       | —                                                           | committed value                                                                |
| Project metadata (tempo, time sig, launch quantize, render SR)                              | durable with the commit                                                                                                     | op log; `project_meta.json` in jj checkpoints               | replay                                                                         |
| Comment pins + replies                                                                      | durable commit (`IntentOp::Comment*`)                                                                                       | op log                                                      | replay                                                                         |
| Undo/redo stacks (per user)                                                                 | durable: inverse ops are stored with each local op record; the stack is rebuilt from the log on open (bounded to 500 steps) | op log                                                      | replay builds the stack                                                        |
| Outbox                                                                                      | durable (records without `SyncAck`)                                                                                         | op log + `sync.json`                                        | rebuilt at open                                                                |
| jj snapshots / bookmarks / forks                                                            | durable on create (debounced auto: 2 s idle / explicit / per AI turn)                                                       | `jj/`                                                       | jj open                                                                        |
| Sample blobs                                                                                | durable on import (hash verified before rename)                                                                             | `blobs/sha256/..` (+ server CAS upload in the outbox)       | lazy load by ref; missing blob → fetch from server or a "missing sample" error |
| AI chat history                                                                             | durable per turn (append)                                                                                                   | `chat/<id>.jsonl` (project scope)                           | load on panel open                                                             |
| Project UI state (selected track/view, open files, zoom, scroll)                            | best-effort, debounced 1 s                                                                                                  | `ui/session.json`                                           | at open (validated against the lens)                                           |
| Device settings (audio device, SR, buffer, MIDI ports, UI scale, backend mode, project dir) | durable on change (atomic replace)                                                                                          | native `<config>/tona/device.json`; web OPFS `/device.json` | before engine start                                                            |
| User settings (theme, keymap + bindings, agent endpoint/model, display name, collab URL)    | durable on change; server-synced later                                                                                      | `user.json`                                                 | before first frame                                                             |
| Layout / panel sizes (global)                                                               | debounced 1 s                                                                                                               | `user.json` (layout section)                                | before first frame                                                             |
| Session role / membership                                                                   | server-assigned; cached for display only                                                                                    | `project.json` (`session_hash`, last role)                  | re-validated on connect                                                        |

### 4.11 Migration of the existing code

1. Replace `persist_studio_state_to_disk` / `load_persisted_state` with `ProjectReplica`. The
   one-shot importer reads the old `studio_state.json`, keeps the head source plus bookmarks,
   and drops the per-edit commit spam.
2. Delete the web `load_script(starter)` init and `reset_project_to_starter` on the startup
   path. Add `CreateProject`, `OpenProject`, and `ListProjects` intents.
3. Unify the two `CollabSessionManager`s. The server session actor uses `tona_project_store`.
   Drop `source_snapshot` per revision.
4. Change `StudioBridgeResponse` to carry `save_state` and `client_seq`; responses become
   deltas (TODO M1.7).
5. Debounce jj (TODO M1.7, concept §3.4). Remove the per-mutation jj commit and the
   `latest_sync_bundle` in every response.

---

## 5. Test plan

All tests use bounded threads (`--test-threads=2..4`). The Rust ones live in
`crates/tona_project_store/tests` and `crates/tonalang/tests`.

### 5.1 Crash / kill -9 recovery (Rust, process-level)

| Test                            | Method                                                                                                                                                                       | Pass criterion                                                                                                                                            |
| ------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `kill9_during_append`           | Child process (test binary re-exec with `--child`) appends ops in a loop and prints the acked `local_rev` to a pipe; parent sends `SIGKILL` at a random time, 200 iterations | after reopen: every rev ≤ last acked is present; no rev beyond the last written; `RecoveryReport.truncated_bytes` only covers the torn tail               |
| `kill9_during_checkpoint`       | inject a pause hook between snapshot write and the `CURRENT` rename; kill                                                                                                    | reopen uses the old snapshot + log; same final sha as a reference replay                                                                                  |
| `power_loss_simulation`         | `FaultyStore` wrapper (same trait) that drops all unflushed writes and randomly tears the last page of each file at "crash"                                                  | invariant: acked ⇒ recovered; never "starter overwrite"; corrupt files moved to `quarantine/`                                                             |
| `corrupt_snapshot_never_resets` | truncate/garble `CURRENT` and the newest snapshot                                                                                                                            | open succeeds from an older snapshot or log, or fails with `StoreError::Corrupt` and **touches nothing** (regression for the truncation experiment above) |
| `tona_server_kill9_e2e`         | spawn `tona-server --data-dir <tmp>`, 2 WS clients commit; `SIGKILL` the server between WAL fsync and broadcast (fault hook); restart                                        | clients reconnect, re-send un-acked ops, server dedupes by `(client_id, client_seq)`, both converge to the same sha                                       |

### 5.2 Offline edit + reconnect convergence

| Test                                | Method                                                                                                                       | Pass criterion                                                                                                        |
| ----------------------------------- | ---------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| `offline_queue_rebase`              | in-process server + 3 replicas over a lossy in-memory transport (drop, delay, reorder, partition); random intents + text ops | all replicas and the server reach an identical sha; every acked local op is reflected exactly once                    |
| `long_offline_fork`                 | client A is offline for 20 000 server revs                                                                                   | A ends at the server head; A's work is preserved as bookmark `offline/A/...`; merge UI state is reported (`Diverged`) |
| `idempotent_resend`                 | duplicate every outbox send                                                                                                  | server rev count = unique commits                                                                                     |
| Flutter widget test (mounted shell) | fake transport toggles offline; perform a clip move + knob release                                                           | badge shows "Offline · 1 pending" → "Synced"; text equals the server's                                                |

### 5.3 Web persistence (Playwright, built web app served by `tona-server`)

| Test                     | Steps                                                                                                      | Pass                                                                      |
| ------------------------ | ---------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------- |
| `refresh_keeps_project`  | make 3 edits (clip move, param, code typing), wait for "Saved locally", `page.reload()`                    | same source sha and selected track; **server project not reset**          |
| `offline_then_online`    | `context.setOffline(true)`; edit; reload while offline (needs the SW app shell); edit; `setOffline(false)` | badge transitions; the server gets both edits; a second browser sees them |
| `two_tabs_single_writer` | open 2 tabs on one project; edit in both; close the leader tab                                             | no lost edits; the follower becomes leader (Web Lock); identical sha      |
| `persist_request`        | assert `navigator.storage.persisted()` was requested; mock a quota error via an OPFS shim                  | red "Not saved: quota" badge, export action offered                       |
| `cold_offline_start`     | load once online, then go offline and open a new page                                                      | app boots from the SW cache, opens the local project                      |

### 5.4 Disk-full / write-error surfacing

| Test                      | Method                                                                                                                                      | Pass                                                                                                                                                                                        |
| ------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `enospc_surfaces` (Linux) | mount a 1 MiB `tmpfs` (or use `FaultyStore::fail_after(bytes)`) as the project root; commit until full                                      | commit returns `StoreError::DiskFull`; the response carries `save_state: Error`; the UI badge is red; no partial record is acked; after freeing space, retry succeeds and recovery is clean |
| `readonly_dir`            | `chmod 0555` on the project root                                                                                                            | same as above (regression for the read-only experiment)                                                                                                                                     |
| Lint gate                 | `scripts/lint_hygiene.py` rule: forbid `let _ = …storage…`, `eprintln!` in persistence modules, and `std::fs::write` outside `native_fs.rs` | 0 violations                                                                                                                                                                                |

### 5.5 Fuzzing (LibAFL)

| Harness                | Input                                                                                                                                                                       | Oracle                                                                                                                       |
| ---------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| `fuzz_log_decode`      | raw bytes as a log segment (LibAFL `BytesInput`, havoc + splice)                                                                                                            | decoder never panics; `decode(encode(r)) == r`; stops at the first bad CRC                                                   |
| `fuzz_recovery`        | Autarkie-derived grammar over `enum FuzzStep { Commit(Op), Flush, Checkpoint, Crash{tear: u16}, Reopen }` (proc-macro grammar for the Rust types) run against `FaultyStore` | invariant "acked ⇒ present after reopen", replay determinism (same sha as a reference in-memory model), no starter overwrite |
| `fuzz_rebase_converge` | Autarkie grammar over `Vec<(ClientIdx, Step{Commit(Intent\|TextOp), Disconnect, Reconnect, Deliver(n)})>`                                                                   | all replicas converge to the same sha; no op lost or duplicated                                                              |
| `fuzz_vs_text_ops`     | LibAFL Nautilus grammar for Tona snippets plus random `TextEdit` spans                                                                                                      | transform(TP1) property: `apply(apply(s,a),T(b,a)) == apply(apply(s,b),T(a,b))`                                              |

---

## Appendix: top defects in fix order

1. Web `initialize` overwrites the server project with the starter (`ctrl:374-381`).
2. A corrupt `studio_state.json` triggers a silent starter that overwrites disk
   (`fss:432-436`, `ffi.rs:449-456, 499`).
3. Storage errors are swallowed, so the UI shows success (`fss:438-478`, `cmod:393-394`,
   `fec:105-107`, `tona_audio.js` upload).
4. There is no web persistence or offline core, and the service worker is a self-unregister
   stub.
5. No fsync anywhere; CAS blobs are non-atomic and never hash-verified.
6. The collab server broadcasts before the WAL, appends the WAL outside the lock, never
   replays the WAL, and returns 409 after broadcast.
7. `studio_state.json` and the response grow without bound (jj commit per edit, full trees,
   `latest_sync_bundle`).
8. A single global server project, CWD-relative default storage dirs, and no project
   concept.
9. No outbox, reconnect, or rebase (WS has no `onDone`).
10. Prefs, keymap, layout, chat, and the sample catalog are memory-only; sample audio is not
    re-hydrated from CAS.
