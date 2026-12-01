# Real-Time Collaboration, Live Presence, Comment Threads & AI Agent Integration

## 1. Overview: The Multiplayer Sound Canvas

Traditional DAWs require producers to bounce WAV stems, compress ZIP archives, or use cumbersome third-party file sync plugins (Splice, Google Drive). Feedback is scattered across WhatsApp messages, Discord channels, or email chains with vague timestamps ("the bass sounds boomy around 1:14").

**Tona Studio** introduces a true multiplayer collaborative sound canvas:

1. **Sub-Millisecond Touch Highlighting ("Live Slidies")**: When another collaborator grabs a knob, moves a fader, or tweaks an EQ curve, all connected peers see a glowing halo in the peer's assigned color with an active floating nametag ("Alice scrubbing Cutoff: 840 Hz").
2. **Spatial & Temporal Comment Pins**: Click anywhere on the multi-track timeline or on any device/parameter in the rack to drop a comment pin. Each pin anchors to an exact bar/beat position or device parameter, records threaded replies, and automatically renders a 1-bar audio preview snippet so collaborators can hear the exact musical context.
3. **Multi-User Real-Time Chat**: Persistent chat drawer with Markdown, inline audio voice notes, code diff proposals, and presence indicators.
4. **Autonomous AI Co-Producer as an Active Peer**: The AI Agent is not a cold chatbot in an isolated tab; it is an active collaborator in the session with its own avatar and presence, participating in chat, answering @mentions on comment pins, auditing mix quality, and executing AST tool calls with 1-click preview and audition diffs.

---

## 2. Peer Presence & Live Touch Highlighting Protocol

```mermaid
sequenceDiagram
    autonumber
    actor Alice as Alice (Peer A - Cyan)
    participant FlutterA as Flutter Studio (Alice)
    participant RustServer as Rust Collab Server (tona-server)
    participant FlutterB as Flutter Studio (Bob)
    actor Bob as Bob (Peer B - Pink)

    Alice->>FlutterA: Drag Filter Cutoff Knob (420Hz -> 840Hz)
    FlutterA->>FlutterA: Instant local DSP update (0.05ms)
    FlutterA->>RustServer: WS Msg: `TouchStart { param: "cutoff", value: 420.0 }`
    FlutterA->>RustServer: WS Msg: `TouchMove { param: "cutoff", value: 840.0 }`
    RustServer->>FlutterB: Broadcast: `PeerTouchState { peer: "Alice", color: "#38BDF8", param: "cutoff", value: 840.0 }`
    FlutterB->>Bob: Renders glowing Cyan Halo on Cutoff Knob + Nametag "Alice: 840Hz"
    Alice->>FlutterA: Release Knob
    FlutterA->>RustServer: WS Msg: `SurgicalEditApplied { base_rev: 42, track: "02_sub_bass.tona", span: [120..126], new: "840.hz" }`
    RustServer->>RustServer: Apply Span OT & increment revision (rev: 43)
    RustServer->>FlutterB: Broadcast: `EditCommitted { rev: 43, track: "02_sub_bass.tona" }`
    FlutterB->>Bob: Halo fades out, knob settles at 840Hz, audio hot-swapped
```

### 2.1 Wire Protocol Data Structures (`crates/tonalang/src/collab/types.rs`)

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerPresence {
    pub peer_id: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub color_hex: String,          // e.g. "#38BDF8"
    pub role: PeerRole,             // Producer, Mixer, Vocalist, Agent, Viewer
    pub active_track_id: Option<String>,
    pub active_section_name: Option<String>,
    pub cursor_timeline_beat: Option<f64>,
    pub active_touch: Option<ActiveTouchState>,
    pub last_heartbeat_unix_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveTouchState {
    pub target: TouchTarget,
    pub parameter_name: String,
    pub current_value: f64,
    pub display_unit: String,
    pub is_dragging: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum TouchTarget {
    TrackFader { track_id: String },
    TrackPan { track_id: String },
    DeviceKnob { track_id: String, device_id: String, param_name: String },
    PianoRollNote { track_id: String, note_id: String },
    ClipBoundary { track_id: String, clip_id: String },
}
```

---

## 3. Timeline & Device Comment Pins

### 3.1 Anchor Types

Comment pins in Tona Studio can be attached in two distinct modes:

1. **Timeline Spatial-Temporal Pin**:
   - Anchored to `(start_beat: f64, end_beat: f64, track_id: Option<String>)`.
   - Appears as a physical marker bubble directly on the Arrangement ruler or inside a track lane.
   - Example: _"The bass drop at Bar 33 needs more sub-bass energy and less 400 Hz boxiness."_
2. **Device / Parameter Pin**:
   - Anchored to `(track_id: String, device_id: String, param_name: Option<String>)`.
   - Appears as a glowing indicator badge on the top-right corner of the device card in the Bottom Rack.
   - Example: _"Can we slow down the Tape Delay feedback rate here?"_

```
Timeline View:
BAR 31           BAR 32           BAR 33 (Drop)             BAR 34
──┬────────────────┬────────────────┬─────────────────────────┬──
  │                │          💬 [Alice] "Sidechain harder?"  │
  │ [Kick Clip]    │ [Snare Build]  │ [Drop Kick Pattern]     │
──┴────────────────┴────────────────┴─────────────────────────┴──
```

### 3.2 Automated 1-Bar Audio Preview Snippets

When a collaborator creates a comment pin, the Rust backend automatically captures and renders a 1-bar FLAC/WAV preview snippet centered around the pin location. When another user clicks the comment pin:

- The comment popover displays an instant **Audition Snippet** button (`▶ Play 1-Bar Context`).
- Collaborators can listen to the exact audio excerpt on mobile, tablet, or web without moving their main DAW playhead!

### 3.3 Comment Thread Data Model

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommentThread {
    pub id: String,
    pub session_hash: String,
    pub author_peer_id: String,
    pub author_name: String,
    pub author_color: String,
    pub created_at_ms: u64,
    pub anchor: CommentAnchor,
    pub audio_preview_id: Option<String>,
    pub status: CommentStatus, // Open, InProgress, Resolved
    pub messages: Vec<CommentMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CommentAnchor {
    Timeline {
        start_beat: f64,
        end_beat: f64,
        track_id: Option<String>,
    },
    Device {
        track_id: String,
        device_id: String,
        parameter_name: Option<String>,
    },
    CodeSpan {
        relative_file_path: String,
        start_line: u32,
        end_line: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommentMessage {
    pub id: String,
    pub author_peer_id: String,
    pub author_name: String,
    pub content_markdown: String,
    pub attachments: Vec<CommentAttachment>,
    pub timestamp_ms: u64,
    pub mentioned_peer_ids: Vec<String>, // e.g. ["agent", "peer_bob"]
}
```

---

## 4. Multi-User Chat Room & Voice Notes

The right-hand collapsible Studio Hub hosts the multi-user chat room:

- **Rich Markdown Formatting**: Supports code snippets (`tona ... `), chord symbols, and parameter tags (`#cutoff: 840Hz`).
- **Interactive Code Cards**: When a user or the AI Agent pastes a proposed Tona block, it renders as a visual interactive widget with **Audition (`Cue Outputs 3/4`)** and **Apply to Track** action buttons.
- **Microphone Voice Notes**: Integrated voice message recording (`audio/mp4` / AAC / Opus) with waveform playback so producers can hum melodies or explain complex arrangement ideas verbally.

---

## 5. The AI Co-Producer Agent as a First-Class Collaborator

### 5.1 Persona, Identity & Autonomous Presence

The AI Agent appears in the session as a distinguished team member with an emerald avatar badge (`@Agent`, `#10B981`):

- **Auto-Join**: When enabled in project settings, the Agent joins the session room, reads the `TonaWorkspaceLens`, and listens to chat and comments.
- **Proactive Health & Mix Topology Auditing**: After significant arrangement edits or when requested, the Agent analyzes the mix topology in the background (`lint_mix_topology`) and reports actionable warnings (e.g., _"Warning: Track 2 Sub Bass has overlapping frequencies with Track 1 Kick at 60 Hz without sidechain ducking"_).

### 5.2 Direct Comment Participation & @Mentions

When a human collaborator comments:

> _"@Agent can you create a smooth 4-bar filter riser for the synth lead into the drop at Bar 33?"_

The Agent automatically:

1. Receives the WebSocket event and renders the prompt via `crates/tonalang/prompts/coproducer_user_turn.tmpl.md` (`md-tmpl` with `untrusted str` sanitization).
2. Identifies the target track (`tracks/04_acid_lead.tona`) and temporal region (`[112.0..128.0] beats`).
3. Invokes AST tools (`search_dsp_modules`, `lint_mix_topology`, `surgical_edit_param`, `render_ab_audition_diff`).
4. Generates a continuous section-level exponential curve:
   ```tona
   #build(local_bars: 4, bpm: 128) {
     lead_filter.cutoff(from: 350.hz, to: 12000.hz, curve: #exp, dur: 4.bars)
     lead_reverb.mix(from: 0.15, to: 0.65, dur: 4.bars)
   }
   ```
5. Replies directly inside the comment thread with an `AgentAuditionProposal` (`⏮ Audition Before` / `⏭ Audition After` routed to the producer's private `CueMonitorStereo (Outputs 3/4)` bus) and a 1-click **Commit to Session** button.

### 5.3 Agent Tool Calling Architecture (`crates/tonalang/src/agent_tools.rs`)

All Agent capabilities are exposed through strictly-typed Rust `#[llm_tool]` definitions (single-paragraph caveman descriptions `<= 700` bytes with all required parameters backticked):

```
┌────────────────────────────────────────────────────────────────────────────┐
│                        AI CO-PRODUCER TOOL REGISTRY                        │
├────────────────────────────┬───────────────────────────────────────────────┤
│ Tool Name                  │ Single-Paragraph Caveman Description          │
├────────────────────────────┼───────────────────────────────────────────────┤
│ `search_dsp_modules`       │ Search DSP modules and `stdlib` by `query`    │
│ `inspect_studio_graph`     │ Parse workspace `code` nodes, wires, sections │
│ `get_scale_notes`          │ Compute diatonic pitches/chords for `root`    │
│ `lint_mix_topology`        │ Audit `code` masking, sidechains, phase traps │
│ `compile_tonalang`       │ Compile candidate `code` and return diags     │
│ `surgical_edit_param`      │ Update `param_name` on `node_id` in `code`    │
│ `render_ab_audition_diff`  │ Render warm 2-bar `before`/`after` Cue buffers│
│ `submit_composition`       │ Submit verified `code`, `summary`, `thought`  │
└────────────────────────────┴───────────────────────────────────────────────┘
```

---

## 6. Optimistic Concurrency & Span-OT

When multiple users edit simultaneously:

- **Disjoint Tracks**: Edits on `tracks/01_drums.tona` and `tracks/02_sub_bass.tona` never conflict; they are committed independently to the project WAL ledger.
- **Same Track Disjoint Spans**: If Alice edits filter cutoff at bytes `120..126` and Bob edits a piano roll note at bytes `340..352` of `tracks/02_sub_bass.tona`, the server rebases Bob's byte span by `replacement_len - (end_byte - start_byte)` and applies both surgeries cleanly.
- **Continuous Parameter Drag (Slidies)**: Real-time slider drags bypass the full AST parser during the gesture, streaming lightweight float values directly to peer audio engines for instant hearing, then committing a single atomic text edit on touch release (`TouchEnd`).
