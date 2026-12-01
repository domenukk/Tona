# Offline-First Operation, Configurable Server Backends, User/Role Management & Read-Only / Comment-Only Modes

**Status:** Canonical Specification (`Track Group AP` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `crates/tonalang/src/collab/`, `crates/tonalang/src/bin/tona_server.rs`, `tona/lib/src/core/models/studio_preferences_models.dart`, `tona/lib/src/features/preferences/preferences_modal.dart`
**Related Docs:** [`realtime_collaboration_presence_comments_and_agent.md`](./realtime_collaboration_presence_comments_and_agent.md), [`jujutsu_version_control_project_forking_and_deep_link_sharing.md`](./jujutsu_version_control_project_forking_and_deep_link_sharing.md), [`ui_usability_patterns_and_configuration_system.md`](./ui_usability_patterns_and_configuration_system.md)

---

## 1. Executive Overview: Local-First Freedom + Enterprise-Grade Access Control

A professional DAW must never hold a producer's music hostage to a cloud connection—nor allow an uninvited guest or mix reviewer to accidentally overwrite a master arrangement or trigger autonomous AI edits.

Tona enforces two complementary architectural guarantees:

1. **100% Offline-First Operation with Switchable Server Backends**:
   - Every Desktop, Mobile, and Browser (PWA + OPFS) instance runs the complete Rust DSP engine, Tona compiler, 44 `stdlib` instruments, 16 GPU visualizers, and embedded Jujutsu (`jj`) revision store **100% locally offline**.
   - When collaboration or remote AI co-production is desired, the producer can switch seamlessly between **Local Offline Mode**, **Embedded 1-Click Self-Hosted LAN Server**, or **Any Custom Self-Hosted Remote Server (`http(s)://` / `ws(s)://`)**.
2. **Cryptographic Role-Based Access Control (`Owner`, `Producer`, `CommentOnly`, `ReadOnlyViewer`) & Strict `@Agent` Non-Execution Guards**:
   - Share links carry HMAC-SHA256 signed capability tokens encoding the recipient's exact role.
   - In **`CommentOnly`** and **`ReadOnlyViewer`** modes, all workspace writes are rejected, and **`@Agent` is strictly prohibited from automatically replying to comments or executing AST tool calls** unless an authenticated `Owner` or `Producer` explicitly clicks `[🤖 Run @Agent on Suggestion]`.

```
+--------------------------------------------------------------------------------------------------------------------+
|                          OFFLINE-FIRST BACKEND TOPOLOGIES & CAPABILITY ACCESS CONTROL                              |
+-----------------------------------+----------------------------------------+---------------------------------------+
| 1. 3 BACKEND MODES (Switchable)   | 2. 4 CRYPTOGRAPHIC SESSION ROLES       | 3. `@AGENT` SAFETY & TRIGGER POLICY   |
| - `LocalOfflineOnly`: 100% air-   | - `Owner`: Full admin, role minting,   | - `CommentOnly` / `ReadOnlyViewer`    |
|   gapped in-process Rust + `.jj`  |   branch locking & `.tona` export      |   can NEVER trigger `@Agent` LLM      |
| - `EmbeddedLanHost`: Spawns       | - `Producer`: Full track/knob/clip     |   replies or AST mutations!           |
|   in-app `tona-server` + mDNS     |   editing, `jj` commits & `@Agent`     | - Room `AgentPolicy` toggle:          |
| - `CustomRemoteServer`: User-set  | - `CommentOnly`: Cue Solo (🎧) +       |   `AutoDraftForProducers` vs          |
|   `http(s)://` + `ws(s)://` URL   |   Timeline/Device Pins (0 AST writes!) |   `ManualExplicitButtonOnly` vs       |
|   with auto-reconnect `jj` sync   | - `ReadOnlyViewer`: Listen + `⑂ Fork`  |   `AgentCompletelyDisabled`           |
+-----------------------------------+----------------------------------------+---------------------------------------+
```

---

## 2. 100% Offline-First Operation & Configurable Backend Topologies

### 2.1 The Three Backend Topologies (`StudioBackendMode`)

Producers configure their active backend in **`Preferences -> Collaboration & Cloud`** (`Ctrl+,` / `⌘,`) or directly from the top-bar **Session Status Pill**:

| Backend Mode                               | Network Behavior                                                                                                                     | Audio, AST & `jj` Storage                                                                                      | Ideal Producer Scenario                                                                                         |
| :----------------------------------------- | :----------------------------------------------------------------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------------- |
| **`LocalOfflineOnly`**                     | Zero network sockets opened; 100% air-gapped.                                                                                        | Native in-process `libtonalang.so` (Desktop/Mobile) or cached WASM + OPFS (Browser) with local `.jj/` commits. | Composing on an airplane, in a studio without internet, or working on confidential unreleased tracks.           |
| **`EmbeddedLanHost`** _(Desktop & Tablet)_ | Spawns `tona-server` inside the app process on `0.0.0.0:<port>` + mDNS (`_tona._tcp.local.`) + Ableton Link (`224.0.0.1:20808`).     | Host machine's local workspace + `.jj/` store acts as the authoritative room hub for LAN peers.                | In-room studio jam session with multiple laptops, iPads, and phones on studio Wi-Fi with zero cloud dependency. |
| **`CustomRemoteServer`**                   | Connects to user-configured `server_url` / `ws_url` (e.g. `https://studio.example.com:3000` or studio server) with Bearer/HMAC auth. | Local working copy + `.jj/` op-log synced continuously with the remote `CollabSessionManager`.                 | Distributed internet collaboration, cloud session backup, and remote Beyond/OpenAI LLM proxy routing.           |

### 2.2 Seamless Offline $\leftrightarrow$ Online Reconnection via `jj` Commit Sync

What happens if a producer is collaborating on a `CustomRemoteServer` and their Wi-Fi drops (or they close their laptop and edit on a train)?

1. **Zero Interruption**: `TonaStudioController` switches status to `[⚡ Offline Working Copy — Edits Saved Locally in jj]` and continues running 100% locally.
2. **Local `jj` Commit Accumulation**: Every knob edit, clip cut, and recorded take is committed to the local `TonaJjRepo` (`@` working-copy commit + `op_log`).
3. **Automatic Reconnect & 3-Way `jj` Rebase**: When the server becomes reachable again, the client pushes its offline `JjCommit`s, runs the AST-aware 3-way `jj` merge against any remote commits, and converges without losing a single note!

---

## 3. User Management, Identity & Role-Based Access Control (RBAC)

### 3.1 Zero-Friction Ed25519 Identity + Optional SSO / Account Linking

Web and desktop DAW users hate mandatory login walls before they can make a beat, yet collaborative rooms need verifiable authorship and permission enforcement:

1. **Automatic Local Cryptographic Keypair (`ed25519-dalek`)**:
   - On first launch, Tona generates a persistent `Ed25519` keypair stored in the OS Keychain / browser `localStorage`.
   - The user's `peer_id` is derived from their public key fingerprint (`pk_<blake3_8bytes>`), paired with their chosen `display_name` and `avatar_color`.
2. **Optional Web / Studio Account Authentication**:
   - When connecting to a shared `tona-server`, users can authenticate via:
     - **Signed Capability Invite Link** (`#s=<hash>&cap=<hmac_token>` — zero login required!).
     - **Colleague / Studio Bearer Token** (HMAC-SHA256 bearer token minted by the server administrator).
     - **OAuth2 / OIDC / SSO Header** (for example an OIDC or corporate SSO identity header when hosted behind an authenticated reverse proxy).

### 3.2 The 4 Canonical Session Roles (`SessionRole`)

```rust
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionRole {
    /// Listen, view waveforms/code, solo stems locally in headphones, or Fork to a separate copy.
    /// Zero write, zero comment, zero @Agent trigger permissions on the session.
    ReadOnlyViewer = 0,
    /// Can play back in FreeCueSolo (Outputs 3/4) and post/reply to Timeline/Device Comment Pins.
    /// Zero AST/parameter write permissions; @Agent WILL NOT auto-reply or act on their comments!
    CommentOnly = 1,
    /// Full collaborative producer: edit tracks, scrub knobs, record takes, create jj branches, and invoke @Agent.
    Producer = 2,
    /// Session creator/admin: all Producer rights + mint/revoke capability links, lock tracks, and set AgentRoomPolicy.
    Owner = 3,
}
```

### 3.3 Capability-Scoped Share Links (`CapabilityToken`)

When the `Owner` clicks **`[🔗 Share / Invite]`**, the modal offers **3 distinct Share Link presets**:

1. **`[🎛 Invite Co-Producer (Read / Write / Agent)]`**: Mints `role = Producer` capability token.
2. **`[💬 Share for Mix Feedback (Comment-Only — Safe Review Mode)]`**: Mints `role = CommentOnly` token.
3. **`[🎧 Share Listen & Fork Link (Read-Only / Embed)]`**: Mints `role = ReadOnlyViewer` token.

Each token is a compact URL-safe payload signed with the session's 256-bit `owner_secret`:
$$\text{token} = \text{Base64Url}\!\left(\text{session\_hash} \;\|\; \text{role\_u8} \;\|\; \text{expires\_unix\_s} \;\|\; \text{HMAC-SHA256}_{K_{\text{owner}}}(\dots)\right)$$

---

## 4. Strict Read-Only / Comment-Only Enforcement & `@Agent` Non-Execution Guard

### 4.1 Why `@Agent` Must Never Auto-Trigger in `CommentOnly` or `ReadOnly` Modes

Suppose a producer sends a **`CommentOnly`** link of their nearly finished master track to 5 clients or bandmates for mix notes, and a reviewer writes a comment pin:

> _"The vocals feel buried at Bar 17—maybe @Agent or someone could boost the 3 kHz presence?"_

If the server blindly ran `@Agent` on every comment containing `@Agent`:

- A `CommentOnly` reviewer could accidentally (or maliciously via prompt injection) cause the AI to rewrite the producer's `.tona` files or burn LLM API quota!
- Even worse, in a busy review session, an over-eager bot replying to every human-to-human feedback thread creates unwanted noise.

### 4.2 The Two-Layer `@Agent` Safety Gate (`CollabSession` & `AgentRoomPolicy`)

```mermaid
flowchart TD
    InMsg["Incoming Chat or Comment Message in `CollabSession`"] --> RoleCheck{"1. Author `SessionRole` >= `Producer`?"}
    RoleCheck -->|"No (`ReadOnlyViewer`)"| RejectMsg["Reject Write (`403 ReadOnlyViewer`)"]
    RoleCheck -->|"No (`CommentOnly` Reviewer)"| SaveCommentOnly["Save Comment Pin & Render 1-Bar Preview ONLY\n(NEVER invoke `@Agent` LLM or AST tools!)"]
    SaveCommentOnly --> TagSuggestion{"Contains `@Agent`?"}
    TagSuggestion -->|Yes| QueueForProducer["Attach Passive `[💡 Reviewer Agent Request]` Badge\n(Only `Owner`/`Producer` sees `[🤖 Run @Agent]` button)"]
    RoleCheck -->|"Yes (`Producer` or `Owner`)"| PolicyCheck{"2. Room `AgentRoomPolicy`?"}
    PolicyCheck -->|"`Disabled`"| NoAgent["Save Message Only (`@Agent` Offline)"]
    PolicyCheck -->|"`ManualExplicitOnly`"| ManualBtn["Show `[🤖 Draft A/B Diff]` Button (Wait for Explicit Click)"]
    PolicyCheck -->|"`AutoDraftOnProducerMention`"| MentionCheck{"Contains `@Agent`?"}
    MentionCheck -->|Yes| DraftCueDiff["Run `@Agent` in Sandbox -> Attach Non-Destructive Cue-Bus (`Outputs 3/4`) A/B Diff"]
```

1. **Server-Side Enforcement (`crates/tonalang/src/collab/ws.rs` & `comments.rs`)**:
   - Every incoming WebSocket frame is checked against the connection's verified `SessionRole`:
     - `ReadOnlyViewer`: Rejects `SurgicalEdit`, `TouchStart`/`TouchMove`, `CreateCommentPin`, `ReplyCommentThread`, and `InvokeAgent` with `WsServerMessage::PermissionDenied`. Allows `ForkSession` (which clones the state into a new independent session owned by the caller).
     - `CommentOnly`: Allows `CreateCommentPin` and `ReplyCommentThread` (rendering the read-only 1-bar warm audio preview), **rejects** all AST/parameter edits (`SurgicalEdit`, `TouchMove`, `CommitAgentProposal`), and **never** dispatches `@Agent` LLM turns automatically.
2. **UI Adaptation for `CommentOnly` & `ReadOnlyViewer`**:
   - When a user opens a session with a `CommentOnly` or `ReadOnlyViewer` link:
     - Top bar displays a clear mode pill: **`[💬 COMMENT-ONLY REVIEW MODE · Cue Solo 🎧 Active]`** or **`[👁 READ-ONLY MODE · Click ⑂ Fork to Edit]`**.
     - Knobs, faders, piano roll notes, and the code editor are locked against upstream mutation (turning a knob or soloing a track operates purely in local ephemeral `FreeCueSolo` headphone audition mode with a `[Reset Local Audition]` button!).
     - Clicking **`[⑂ Fork to My Workspace]`** immediately promotes the user to `Owner` of their own newly forked `jj` branch!

---

## 5. Verification & Quality Gates

1. `test_offline_mode_full_daw_and_jj_snapshot_without_network`: Initialize `TonaStudioController` with `StudioBackendMode::LocalOfflineOnly` and unreachable server URL; edit notes, scrub knobs, record a `jj` snapshot, and render audio; assert `0` network errors, `0` dropped frames, and `100%` local functionality.
2. `test_custom_server_url_and_offline_to_online_jj_rebase_convergence`: Make 3 offline edits in `LocalOfflineOnly` mode while a remote peer makes 2 edits on `CustomRemoteServer`; switch backend mode to `CustomRemoteServer` and connect; assert offline `jj` commits sync and rebase cleanly with `0` lost edits.
3. `test_comment_only_role_allows_pins_blocks_ast_edits_and_never_auto_triggers_agent`: Connect Peer R with a signed `SessionRole::CommentOnly` capability token; verify Peer R can create a comment pin `"@Agent rewrite the bassline"` at Beat `16.0`, assert `@Agent` does **not** execute or mutate any track (`agent_invocations == 0`), and assert sending a `SurgicalEdit` from Peer R returns `PermissionDenied`.
4. `test_read_only_viewer_blocks_all_writes_and_allows_one_click_fork`: Connect Peer V with `SessionRole::ReadOnlyViewer`; verify both `SurgicalEdit` and `CreateCommentPin` are rejected on the upstream session, then invoke `fork_session` and verify Peer V becomes `SessionRole::Owner` of the newly forked child session.
