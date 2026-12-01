# Jujutsu (`jj`) Version Control, Algebraic Conflict Auditioning, 1-Click Project Forking, Deep Links & Interactive Web Embeds

**Status:** Canonical Specification (`Track Group AO` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `crates/tonalang/src/workspace/`, `crates/tonalang/src/collab/span_ot_dag.rs`, `tona/lib/src/features/visualizers_and_collab/`
**Related Docs:** [`multi_file_modular_tonalang_workspace.md`](./multi_file_modular_tonalang_workspace.md), [`session_management_and_import_export.md`](./session_management_and_import_export.md), [`os_platform_integrations_spatial_audio_and_web_workers.md`](./os_platform_integrations_spatial_audio_and_web_workers.md)

---

## 1. Executive Overview: Why Jujutsu (`jj`) Is the Ideal VCS for a Collaborative DAW

Because Tona's musical Single Source of Truth is a clean multi-file text workspace (`main.tona`, `tracks/01_drums.tona`, `tracks/02_sub_bass.tona`, `project.json`, `comments/threads.json`) paired with content-addressed 24-bit audio blobs (`samples/<blake3>.flac`, `vstems/<blake3>.vstem`), version control is not an external bolt-on—it is the backbone of **undo/redo, arrangement variations, collaborative branching, and project remixing/forking**.

However, traditional **Git** is fundamentally hostile to music producers:

- Git requires manual staging (`git add`) and commit messages before switching branches.
- Git aborts merges when two branches edit the same file and injects `<<<<<<< HEAD` conflict markers directly into source text, which immediately breaks the Tona parser and kills audio playback!
- Git's `reflog` is local-only and easy to corrupt during rebases.

**Jujutsu (`jj` / pure-Rust `jj-lib` model)** solves every single one of these problems natively:

| Capability                   | Legacy DAW Linear Undo                        | Raw Git                                           | **Tona Embedded Jujutsu (`jj`) Engine**                                                                                   |
| :--------------------------- | :-------------------------------------------- | :------------------------------------------------ | :------------------------------------------------------------------------------------------------------------------------ |
| **Working Copy Model**       | Ephemeral RAM stack (lost on close or branch) | Dirty working tree + index staging ceremony       | **Working-Copy-Is-A-Commit (`@`)**: Every edit automatically snapshots into `@` with zero ceremony.                       |
| **Revision Identity**        | Integer index `0..N`                          | Mutable branch names + changing SHA-1             | **Stable 12-Char `ChangeId` (`kpqxywon`)** that survives rebases and edits + immutable `CommitId` (`blake3`).             |
| **Operation Log (`op_log`)** | None                                          | Fragile local `reflog`                            | **Atomic Transactional `op_log`**: Every snapshot, undo, rebase, or merge is 1-click reversible (`jj op restore`).        |
| **Merge Conflicts**          | Impossible (overwrites)                       | Inserts `<<<<<<<` syntax errors that break audio! | **First-Class Algebraic `Merge<Tree>`**: Never breaks compilation; surfaces an **[🎧 Audition A vs. B]** card in the DAW! |
| **Audio Sample Storage**     | Copies WAVs per project                       | Slow `git-lfs` external server                    | **Zero-Copy CAS Pointers**: `jj` trees store `<blake3>` sample descriptors; 1,000 snapshots add `0` sample bytes!         |
| **Forking & Remix PRs**      | Manual `.zip` copy                            | Complex CLI `git remote`                          | **1-Click Copy-on-Write Fork (`jj new <change_id>`)** + **Musical Pull Requests** with Cue-Bus A/B diffing!               |

```
+--------------------------------------------------------------------------------------------------------------------+
|                              TONA JUJUTSU (`jj`) REVISION, FORK & SHARING ENGINE                                 |
+-----------------------------------+----------------------------------------+---------------------------------------+
| 1. EMBEDDED `jj` WORKSPACE STORE  | 2. ALGEBRAIC MUSICAL MERGE & AUDITION  | 3. DEEP LINKS, SHARE SHEETS & EMBEDS  |
| - Working-copy commit `@` auto-   | - AST-aware 3-way merge across modular | - `tona://s/<hash>?rev=kpqxywon&`   |
|   snapshotted on `TouchEnd`/slice |   `main.tona` and `tracks/*.tona`          |   `track=02_bass&bar=17.1&fork=1`     |
| - Stable `ChangeId` (`k..z` base16)| - First-class `Merge<Tree>` conflicts | - Native iOS/Android/Web Share Sheets |
|   + immutable `CommitId` (`blake3`)|   never inject `<<<<<<<` syntax errors | - Interactive `<iframe>` / Web        |
| - Transactional `jj op log` for   | - Overlapping knob/note edits open a   |   Component player with stem mutes,   |
|   crash recovery & `op restore`   |   Cue-Bus (`Outputs 3/4`) A/B Audition |   60fps GPU visuals & `[⑂ Fork]` CTA  |
+-----------------------------------+----------------------------------------+---------------------------------------+
```

---

## 2. Embedded Pure-Rust `jj` Architecture (`crates/tonalang/src/workspace/jj_vcs.rs`)

### 2.1 Core Data Structures: `ChangeId`, `CommitId`, `Merge<Tree>` & `OpLogEntry`

To run identically across **Linux/macOS/Windows Desktop**, **iOS/Android Mobile**, and **`wasm32-unknown-unknown` Web Browsers** (where POSIX subprocesses do not exist), Tona implements the Jujutsu data model in pure Rust (`no_std` + `alloc` core with pluggable `FsStore` / `OpfsStore` / `TonaBundleStore` persistence):

```rust
/// Jujutsu reverse-hex Change ID using letters `'k'..='z'` (e.g. `"kpqxywonmtvr"`),
/// remaining stable across rebases, amends, and conflict resolutions.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct JjChangeId(pub CompactIdent);

/// Immutable 256-bit BLAKE3 / SHA-256 content digest of a `JjCommit`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct JjCommitId(pub CompactIdent);

/// First-class algebraic value (`Merge<T>` in `jj-lib`):
/// - `Resolved(T)`: Clean single state.
/// - `Conflicted { base, sides }`: Algebraic $N$-way conflict $(A - B + C)$ stored cleanly without corrupting `.tona` syntax!
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum JjMerge<T> {
    Resolved(T),
    Conflicted {
        base: Box<T>,
        sides: Vec<T>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjTreeEntry {
    pub files: BTreeMap<String, JjMerge<String>>,
    /// Content-addressed audio sample pointers (`"samples/amen.flac" -> "<blake3_hex>"`).
    pub sample_cas_refs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjCommit {
    pub commit_id: JjCommitId,
    pub change_id: JjChangeId,
    pub parent_ids: Vec<JjCommitId>,
    pub author_peer_id: String,
    pub author_name: String,
    pub description: String,
    pub timestamp_ms: u64,
    pub tree: JjTreeEntry,
    /// Optional fork attribution if this commit or branch was forked from an upstream session.
    pub fork_origin: Option<ForkOriginMetadata>,
}
```

### 2.2 Automatic Working-Copy Snapshotting (`@`) & Named Musical Bookmarks

1. **Zero-Ceremony Working Copy (`@`)**:
   - Whenever a producer finishes a parameter drag (`TouchEnd`), splits an audio clip, records a take, or accepts an `@Agent` diff, `TonaJjRepo::snapshot_working_copy` amends `@` (or creates a child commit when crossing a musical milestone such as adding a track, recording a take, or clicking `[📸 Snapshot Variation]`).
2. **Named Arrangement Bookmarks (Branches)**:
   - Producers can create named bookmarks in 1 click from the top header (`main`, `drop_v1_acid`, `drop_v2_reese`, `radio_edit_3min`):
   - Switching bookmarks hot-swaps the audio graph in `< 150 µs` over a `2 ms` equal-power `WireCrossfadeRamp` (`Track O.2`) so producers can **A/B compare two completely different song arrangements live on the downbeat without stopping playback!**
3. **Transactional Operation Log (`jj op log` & `jj op restore`)**:
   - Every repository state transition (`OpId`, active working-copy `commit_id`, bookmark map, timestamp, description) is appended to `history/jj_op_log.jsonl`.
   - `TonaJjRepo::undo_last_operation()` or `restore_operation(op_id)` restores the exact repository state at any point in history without ever losing future redo operations.

---

## 3. AST-Aware 3-Way Merge & First-Class Algebraic Conflict Auditioning

When merging two branches (`jj new drop_v1_acid drop_v2_reese`) or rebasing a collaborator's offline edits onto the latest room head:

```mermaid
flowchart TD
    MergeReq["3-Way Merge: `Base` vs `Side A (Alice)` vs `Side B (Bob)`"] --> FileCheck{"Same `.tona` File Modified?"}
    FileCheck -->|"No (e.g. `01_drums.tona` vs `02_bass.tona`)"| CleanTree["`JjMerge::Resolved`: Automatic $O(1)$ Tree Merge"]
    FileCheck -->|"Yes (Both edited `02_bass.tona`)"| AstMerge["Run `TonaWorkspaceLens` AST Span-Level 3-Way Merge"]
    AstMerge --> SpanCheck{"Do Modified AST Spans Overlap?"}
    SpanCheck -->|"Disjoint Spans (e.g. `cutoff` vs `#drop` notes)"| CleanSpan["`JjMerge::Resolved`: Merge Both Spans Cleanly"]
    SpanCheck -->|"Same Parameter/Bar Edited Differently"| Algebraic["Store `JjMerge::Conflicted { base, sides: [A, B] }` in Commit"]
    Algebraic --> PlayableDefault["Compile `Side A` as Active Audio + Surface `[⚡ Musical Conflict Card]`"]
    PlayableDefault --> CueAudition["Producer Taps `[🎧 Cue Side A]` / `[🎧 Cue Side B]` on `Outputs 3/4` & Picks Winner"]
```

1. **Why Audio Never Breaks on Conflict**:
   - Unlike Git (which writes `<<<<<<<` into `tracks/02_bass.tona` and causes a syntax error), `JjTreeEntry` stores `JjMerge::Conflicted { base, sides: [source_a, source_b] }` as a structured enum!
   - The compiler evaluates `sides[0]` by default (so the track keeps playing cleanly!) while illuminating an amber **`[⚡ 1 Musical Conflict on 02_bass — Audition A / B]`** pill on the track header.
2. **Interactive Cue-Bus Conflict Resolution**:
   - Clicking the conflict pill opens a side-by-side AST + Waveform comparison card with three 1-click buttons routed to the producer's private `CueMonitorStereo (Outputs 3/4)` headphones:
     - **`[🎧 Audition Version A (Alice: cutoff 420.hz)]`**
     - **`[🎧 Audition Version B (Bob: cutoff 1280.hz)]`**
     - **`[✔ Keep A]` / `[✔ Keep B]` / `[🎛 Keep Both as Parallel Layer]`**
   - Resolving the conflict updates `@` in place, and `jj` automatically propagates the resolution to any descendant commits (`jj` descendant auto-rebase)!

---

## 4. Mobile & Web Export, Share Sheets, Deep Links & Interactive Web Embeds

### 4.1 Native OS Share Sheets & Zero-Copy Export (`ShareAndExportService`)

| Platform         | Native Export & Share Mechanism                                                                                                                                        | Supported Payloads                                                                                                                     |
| :--------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------- |
| **iOS / iPadOS** | `UIActivityViewController` (AirDrop, iMessage, Files, iCloud Drive) + `UIDocumentPickerViewController`                                                                 | `.tona` bundle (with embedded `.jj/` history), mastered `.wav`/`.flac`, 60 FPS `.mp4` (`tona-video`), `.als`, `.mid`, or Deep Link URL |
| **Android**      | `Intent.ACTION_SEND` / `ACTION_CREATE_DOCUMENT` with `FileProvider` `content://` URI & MIME `application/vnd.tona.project`                                             | `.tona` bundle, `.wav`/`.flac`, `.mp4`, `.als`, `.mid`, or Deep Link URL                                                               |
| **Web Browser**  | **Web Share API Level 2** (`navigator.canShare({ files }) -> navigator.share({ title, text, url, files })`) + **File System Access API** (`window.showSaveFilePicker`) | Instant 1-tap mobile browser share sheet or direct desktop file save                                                                   |
| **Desktop**      | Native OS File Dialog (`rfd`) + Drag-Out-of-Window (`Draggable` file URI to Finder/Explorer/Other DAWs)                                                                | Direct drag-and-drop of rendered `.wav` stems or `.mid` clips straight into Ableton/Logic/Desktop!                                     |

### 4.2 Universal Deep Links & Exact State Addressing (`TonaDeepLink`)

Every state in Tona is addressable by a compact, human-readable URI that works identically as a custom scheme (`tona://`) and an HTTPS Universal Link / Android App Link (`https://` self-hosted studio domain):

```
tona://s/<session_hash>?rev=<jj_change_id>&track=<track_id>&bar=<beat_or_bar>&pin=<comment_id>&mode=<view_or_fork>
```

- **Examples**:
  - **Open Live Session at Exact `jj` Revision & Bar**:
    `tona://s/live8f4a2c1e?rev=kpqxywonmtvr&track=02_bass&bar=17.1`
  - **Instant 1-Click Fork Deep Link**:
    `tona://s/live8f4a2c1e?rev=kpqxywonmtvr&mode=fork`
  - **Embed Player Mode (for `<iframe>`s)**:
    `https://.../studio?embed=1&s=live8f4a2c1e&rev=kpqxywonmtvr`

### 4.3 Interactive Web Page Embeds (`<iframe src=".../?embed=1&s=<hash>">` & `<tona-player>`)

When a producer shares a Tona link in a blog post, documentation page, forum, or Discord/Slack (via OpenGraph + oEmbed headers), or pastes the `<iframe src="...?embed=1&s=<hash>">` snippet into any web page:

```
┌────────────────────────────────────────────────────────────────────────────────────────────┐
│ ▶  "Neon Velvet Odyssey" — by Alice & @Agent (Rev: kpqxywon · 128 BPM · F Minor)  [⑂ Fork] │
├────────────────────────────────────────────────────────────────────────────────────────────┤
│   [ 60 FPS GPU Audio-Reactive Visualizer (`#cyberpunk_spectrum` / Waveform Scrub Bar) ]    │
│   01:14 / 03:42  ━━━━━━━━━━━━━━━●━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━  -11.4 LUFS       │
├────────────────────────────────────────────────────────────────────────────────────────────┤
│ Stems: [🔊 Drums] [🔊 Sub Bass] [🔊 Chords] [🔊 Vocals]  │  [<> Inspect Code] [🚀 Open DAW]│
└────────────────────────────────────────────────────────────────────────────────────────────┘
```

1. **Compact Embed Mode (`?embed=1`)**:
   - Automatically boots `TonaLiveStudioApp` in a streamlined, zero-clutter **Interactive Embed Card** (`height: 220..360 px`) that runs even inside cross-origin `<iframe>`s without COOP/COEP (automatically using the single-threaded WebAudio/WASM path!).
   - Readers on the web page can press **Play**, solo/mute individual stems (`Drums`, `Bass`, `Chords`, `Vocals`), scrub the 60 FPS GPU visualizer, click **`[<> Inspect Code]`** to view the live highlighted Tona, or click **`[⑂ Fork & Remix]`** to open a forked copy in the full DAW!

---

## 5. 1-Click Project Forking & Musical Pull Requests ("Remix Proposals")

### 5.1 Copy-on-Write Forking (`TonaJjRepo::fork_project`)

When User B clicks **`[⑂ Fork & Remix]`** on User A's project (from a deep link, web embed, or read-only session):

1. `TonaJjRepo::fork_project` creates a new session workspace rooted at User A's `JjCommitId` / `JjChangeId`, generating a new working-copy child commit (`parent_ids: [upstream_commit_id]`) with `fork_origin = Some(ForkOriginMetadata { upstream_session_hash, upstream_change_id, upstream_author })`.
2. All audio sample references (`sample_cas_refs`) point to the **same content-addressed `<blake3>` sample blobs**—forking a 500 MB project takes **`< 1 ms` and `0` bytes of extra disk/network storage**!

### 5.2 "Propose Remix to Upstream" (Musical Pull Request)

Once User B finishes adding a new lead synth or re-grooving the drums in their fork:

1. User B clicks **`[📤 Propose Remix to Original Session]`**.
2. User A receives a non-intrusive notification badge in the Collab & Revision Hub:
   `[⑂ Remix Proposal from Bob (Change: ztuvwxpq): "Added acid 303 counter-melody in #drop"]`.
3. User A clicks **`[🎧 Audition Remix on Cue (Outputs 3/4)]`** to hear Bob's branch in their headphones while the main session keeps playing, inspects the per-track AST diff, and clicks **`[✔ Merge Track Only]`** or **`[✔ Merge Full Arrangement]`** (powered by `TonaJjRepo::merge_commits`)!

---

## 6. Verification & Quality Gates

1. `test_jj_repo_working_copy_auto_snapshot_stable_change_id_and_op_log_restore`: Create a `TonaJjRepo`, apply 3 surgical edits to `tracks/02_bass.tona` (amending working-copy `@`), assert `change_id` (`kpqxy...`) remains invariant while `commit_id` updates on each snapshot, create a new revision (`jj_new`), and invoke `restore_operation(op_id_1)` to verify exact bit-for-bit state restoration.
2. `test_jj_three_way_merge_disjoint_ast_auto_resolves_and_overlapping_creates_playable_algebraic_conflict`: Branch `Side A` and `Side B` from `Base`; in Case 1, edit `01_drums.tona` on A and `02_bass.tona` on B -> assert `merge_commits` returns `JjMerge::Resolved`; in Case 2, edit the same `cutoff` literal to `400.hz` on A and `1600.hz` on B -> assert `merge_commits` stores `JjMerge::Conflicted` without injecting `<<<<<<<` syntax errors, compiles `Side A` cleanly, and resolves when `resolve_conflict_choose_side(1)` is called.
3. `test_deep_link_parse_and_fork_lineage_zero_sample_duplication`: Parse `tona://s/live8f4a2c1e?rev=kpqxywonmtvr&track=02_bass&bar=17.1&mode=fork`, execute `fork_project`, and assert the forked repo records `fork_origin`, shares 100% of `sample_cas_refs` hashes with 0 byte copies, and produces a valid `RemixProposal` diff back to upstream.
