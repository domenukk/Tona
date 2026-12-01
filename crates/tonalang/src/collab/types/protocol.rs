use alloc::{boxed::Box, string::String, vec::Vec};

use serde::{Deserialize, Serialize};
pub use tona_studio_protocol::server::ServerEnvelope as ProtocolServerEnvelope;

use super::{
    ChatMessage, OpLogRecord, PeerPresence, ServerOpCommitted, SessionRejectReason,
    SessionRevisionEntry, SurgicalSpanEditOp, default_relative_path,
};
use crate::{
    collab::{
        comments::CommentThread,
        presence::{
            ActiveTouchState, PeerPresenceFrame, TouchTarget, TransportKeyframe, TransportSyncMode,
        },
        rbac_and_offline::SessionRole,
        span_ot_dag::MultiFileSurgicalEdit,
    },
    lens::TonaDocumentLens,
    morph::MorphCurve,
    runtime::{PunchInFxKind, RuntimeTelemetryFrame},
};

/// Authoritative server response and broadcast envelope from [`crate::collab::SessionActor`] (`M8.2`, `M8.5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "envelope", rename_all = "snake_case")]
pub enum SessionOpEnvelope {
    /// Operation was authorized, rebased, persisted, and committed at `rev`.
    OpCommitted(ServerOpCommitted),
    /// Operation was rejected by RBAC, track ownership lock, or validation; `server_rev` did not advance.
    Reject {
        op_id: String,
        reason: SessionRejectReason,
        message: String,
    },
    /// Track lock or peer role updated by an authorized peer.
    GovernanceUpdated {
        op_id: String,
        author: String,
        server_rev: u64,
        peer_roles: alloc::collections::BTreeMap<String, SessionRole>,
        track_locks: alloc::collections::BTreeMap<String, String>,
    },
    /// Local-only `Independent Audition` solo state updated without mutating shared `.tona` state.
    LocalAuditionUpdated {
        op_id: String,
        peer_id: String,
        track_id: String,
        solo: bool,
        server_rev: u64,
    },
}

/// Compatibility alias for [`SessionOpEnvelope`] while canonical wire `ServerEnvelope` lives in `tona_studio_protocol::server::ServerEnvelope` (`M8.2`).
pub type ServerEnvelope = SessionOpEnvelope;

#[inline]
const fn decode_hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[inline]
fn try_parse_decimal_u128(bytes: &[u8]) -> Option<u128> {
    if bytes.is_empty() || bytes.len() > 39 {
        return None;
    }
    let mut acc: u128 = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add(u128::from(b - b'0'))?;
    }
    Some(acc)
}

#[inline]
fn try_parse_uuid_or_hex_u128(bytes: &[u8]) -> Option<u128> {
    let raw = if bytes.len() >= 2 && bytes[0] == b'0' && (bytes[1] == b'x' || bytes[1] == b'X') {
        &bytes[2..]
    } else {
        bytes
    };
    match raw.len() {
        32 => {
            let mut acc: u128 = 0;
            for &b in raw {
                let nib = decode_hex_nibble(b)?;
                acc = (acc << 4) | u128::from(nib);
            }
            Some(acc)
        }
        36 => {
            if raw[8] != b'-' || raw[13] != b'-' || raw[18] != b'-' || raw[23] != b'-' {
                return None;
            }
            let mut acc: u128 = 0;
            for (idx, &b) in raw.iter().enumerate() {
                if idx == 8 || idx == 13 || idx == 18 || idx == 23 {
                    continue;
                }
                let nib = decode_hex_nibble(b)?;
                acc = (acc << 4) | u128::from(nib);
            }
            Some(acc)
        }
        _ => None,
    }
}

#[inline]
fn client_seq_from_op_id(raw_op_id: &str) -> Option<tona_studio_protocol::ids::ClientSeq> {
    use tona_studio_protocol::ids::ClientSeq;
    let bytes = raw_op_id.trim().as_bytes();
    if bytes.is_empty() {
        return None;
    }
    if let Some(n) = try_parse_decimal_u128(bytes)
        && let Ok(seq) = u64::try_from(n)
    {
        return Some(ClientSeq::new(seq));
    }
    let mut suffix_start = bytes.len();
    while suffix_start > 0 && bytes[suffix_start - 1].is_ascii_digit() {
        suffix_start -= 1;
    }
    if suffix_start < bytes.len()
        && suffix_start > 0
        && matches!(bytes[suffix_start - 1], b'_' | b'-' | b':')
        && let Some(n) = try_parse_decimal_u128(&bytes[suffix_start..])
        && let Ok(seq) = u64::try_from(n)
    {
        return Some(ClientSeq::new(seq));
    }
    None
}

/// Deterministically resolves a client operation identifier string into a 128-bit [`tona_studio_protocol::ids::OpId`]
/// with zero heap allocations.
///
/// - Decimal integer strings (e.g. `"42"`) parse losslessly to `OpId(42)`.
/// - 32-nibble hexadecimal or standard hyphenated UUID strings (e.g. `"550e8400-e29b-41d4-a716-446655440000"`)
///   parse losslessly in a single pass on the stack to their 128-bit integer value.
/// - Arbitrary human-readable operation strings (e.g. `"op-alice-1"`) map to the upper 128 bits of their
///   RFC 6234 SHA-256 digest (`sha2::Sha256::digest`), preserving unique operation identity across OT acks.
#[must_use]
pub fn op_id_from_client_str(raw_op_id: &str) -> tona_studio_protocol::ids::OpId {
    use sha2::{Digest, Sha256};
    use tona_studio_protocol::ids::OpId;

    let trimmed = raw_op_id.trim().as_bytes();
    if let Some(decimal_id) = try_parse_decimal_u128(trimmed) {
        return OpId::new(decimal_id);
    }
    if let Some(hex_or_uuid_id) = try_parse_uuid_or_hex_u128(trimmed) {
        return OpId::new(hex_or_uuid_id);
    }
    let digest = Sha256::digest(trimmed);
    let mut upper_128 = [0u8; 16];
    upper_128.copy_from_slice(&digest[..16]);
    OpId::new(u128::from_be_bytes(upper_128))
}

impl SessionOpEnvelope {
    /// Bridges this session operation envelope to the canonical `tona_studio_protocol::server::ServerEnvelope` (`M8.2`).
    #[must_use]
    pub fn to_protocol_server_envelope(&self) -> ProtocolServerEnvelope {
        use tona_studio_protocol::ids::{ClientSeq, Rev};
        match self {
            Self::OpCommitted(committed) => ProtocolServerEnvelope::Delta {
                rev: Rev(committed.rev),
                op_id: op_id_from_client_str(&committed.op_id),
                client_seq: client_seq_from_op_id(&committed.op_id),
                description: alloc::format!("op {} by {}", committed.op_id, committed.author),
                patch: committed.patch.replacement_text.clone(),
            },
            Self::Reject {
                op_id,
                reason,
                message,
            } => {
                let code = match reason {
                    SessionRejectReason::PermissionDenied
                    | SessionRejectReason::TrackLockedByPeer { .. } => 403,
                    SessionRejectReason::InvalidOperation { .. } => 400,
                };
                ProtocolServerEnvelope::Reject {
                    client_seq: client_seq_from_op_id(op_id).unwrap_or(ClientSeq(0)),
                    code,
                    reason: message.clone(),
                }
            }
            Self::GovernanceUpdated {
                op_id,
                author,
                server_rev,
                ..
            } => ProtocolServerEnvelope::Delta {
                rev: Rev(*server_rev),
                op_id: op_id_from_client_str(op_id),
                client_seq: client_seq_from_op_id(op_id),
                description: alloc::format!("governance updated by {author}"),
                patch: String::new(),
            },
            Self::LocalAuditionUpdated {
                op_id,
                peer_id,
                track_id,
                solo,
                server_rev,
            } => ProtocolServerEnvelope::Delta {
                rev: Rev(*server_rev),
                op_id: op_id_from_client_str(op_id),
                client_seq: client_seq_from_op_id(op_id),
                description: alloc::format!("local audition {track_id}={solo} by {peer_id}"),
                patch: String::new(),
            },
        }
    }
}

/// Compact summary of an active or persisted session for directory listings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollabSessionSummary {
    /// 12-character URL-safe session hash (`8f4a2c1e9b03`).
    pub session_hash: String,
    /// Browser URL hash fragment (`#s=8f4a2c1e9b03`).
    pub share_url_fragment: String,
    /// Session title.
    pub title: String,
    /// Latest committed revision number.
    pub revision: u64,
    /// SHA-256 hex digest of the current script.
    pub sha256_hex: String,
    /// Number of currently connected peers.
    pub peer_count: usize,
    /// Last updated timestamp in Unix milliseconds.
    pub updated_at_unix_ms: u64,
}

/// Complete client-facing view of a collaborative session including AST lens and live telemetry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollabSessionView {
    /// 12-character URL-safe session hash.
    pub session_hash: String,
    /// Browser URL hash fragment (`#s=<session_hash>`).
    pub share_url_fragment: String,
    /// Session title.
    pub title: String,
    /// Current revision number.
    pub revision: u64,
    /// SHA-256 hex digest of `source`.
    pub sha256_hex: String,
    /// Current `.tona` source code.
    pub source: String,
    /// Multi-file lane workspace sources (`relative_path -> source`, `M13.7`).
    #[serde(default)]
    pub files: alloc::collections::BTreeMap<String, String>,
    /// Content-addressed room sample manifest (`logical_path -> sha256_hex`, `P0-2`).
    #[serde(default)]
    pub sample_cas_refs: alloc::collections::BTreeMap<String, String>,
    /// Direct-AST surgical lens extracted from `source`.
    pub lens: TonaDocumentLens,
    /// Active collaborators in this session.
    pub peers: Vec<PeerPresence>,
    /// Revision history entries.
    pub history: Vec<SessionRevisionEntry>,
    /// Active spatial/temporal and `.tona`-line-mapped comment threads in this session (`M8.7`, `M8.8`).
    #[serde(default)]
    pub comment_threads: Vec<CommentThread>,
    /// Real-time peer chat messages in this session (`M8.8`).
    #[serde(default)]
    pub chat_messages: Vec<ChatMessage>,
    /// Latest 60 FPS audio engine telemetry frame for this session.
    pub telemetry: RuntimeTelemetryFrame,
}

/// Inbound WebSocket message sent from a browser or Flutter client to `tona-server`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CollabClientMessage {
    /// Announces or updates peer presence upon joining `#s=<hash>`.
    Join {
        peer_id: String,
        display_name: String,
        color_hex: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// Submits a surgical byte-span code mutation with automatic OT span rebasing.
    SurgicalEdit { op: SurgicalSpanEditOp },
    /// Submits an [`OpLogRecord`] (`CollabIntentOp` or `TextSpanPatch`) to the session's [`crate::collab::SessionActor`] (`M8.2`, `M8.5`).
    SubmitOp { record: OpLogRecord },
    /// Submits a multi-file surgical edit into the branching `MultiFileRevisionDag` (`Track T.2`).
    MultiFileEdit { edit: MultiFileSurgicalEdit },
    /// Begins an ephemeral 60 Hz touch/drag gesture (`Track T.1`).
    TouchStart {
        peer_id: String,
        target: TouchTarget,
        param_name: String,
        value: f64,
        unit: String,
    },
    /// Streams an ephemeral 60 Hz touch/drag frame without appending a WAL entry (`Track T.1`).
    TouchMove {
        peer_id: String,
        target: TouchTarget,
        param_name: String,
        value: f64,
        unit: String,
    },
    /// Releases a touch/drag gesture and commits a single atomic WAL revision (`Track T.1`).
    TouchEnd { op: SurgicalSpanEditOp },
    /// Creates a spatial/temporal comment pin with a warm 1-bar audio preview (`Track U.1`).
    CreateCommentPin { thread: Box<CommentThread> },
    /// Appends a reply message to an existing comment thread (`Track U.1`).
    ReplyCommentThread {
        thread_id: String,
        reply_id: String,
        author_peer_id: String,
        author_name: String,
        content_markdown: String,
        timestamp_ms: u64,
    },
    /// Marks a comment thread as resolved (`Track U.1`).
    ResolveCommentThread { thread_id: String },
    /// Sends a real-time peer chat message in the collaborative session (`M8.8`).
    SendChatMessage { message: ChatMessage },
    /// Sends a remote VST3/CLAP GUI interaction or parameter command (`Track AF.2`).
    RemoteVstCommand {
        plugin_id: String,
        command_json: String,
    },
    /// Updates the peer's live cursor byte offset and focused section/instrument.
    UpdateCursor {
        peer_id: String,
        cursor_byte: usize,
        active_section: Option<String>,
        active_instrument: Option<String>,
    },
    /// Seeks the shared session `AudioRuntime` playhead to `target_beat`.
    LiveSeek { peer_id: String, target_beat: f64 },
    /// Quantized or immediate jump to a named song section.
    JumpToSection {
        peer_id: String,
        section_name: String,
        quantized_beats: f64,
    },
    /// Morphs the shared session from the playhead into a named section over N bars.
    MorphToSection {
        peer_id: String,
        section_name: String,
        morph_bars: f64,
        #[serde(default)]
        curve: MorphCurve,
        quantized_beats: f64,
    },
    /// Engages or releases a momentary live punch-in performance effect.
    PunchInFx {
        peer_id: String,
        fx: PunchInFxKind,
        active: bool,
        intensity: f32,
    },
    /// Saves a named content-addressed snapshot to local disk and optional cloud storage.
    CreateSnapshot { peer_id: String, label: String },
    /// Restores the session code or multi-file DAG to a previous revision.
    RestoreRevision {
        peer_id: String,
        target_revision: u64,
    },
    /// Advances the session audio engine by one frame and requests a `TelemetryTick`.
    RequestTelemetry,
    /// Live slider or parameter adjustment ("slider slidie") streamed in real time to peers.
    SliderSlidie {
        peer_id: String,
        param_name: String,
        value: f64,
        unit: String,
    },
    /// Periodic timing and keyframe synchronization message.
    TimingSync {
        peer_id: String,
        current_beat: f64,
        bpm: f64,
        client_timestamp_ms: u64,
    },
    /// Ephemeral 30 Hz peer presence frame (`M8.3`, never persisted to WAL).
    PresenceFrame { frame: PeerPresenceFrame },
    /// Client-initiated NTP clock synchronization ping (`M8.4`).
    ClockPing { t0_client_ms: i64 },
    /// Broadcasts a shared room transport keyframe when in `FollowSessionTransport` mode (`M8.4`).
    BroadcastTransportKeyframe { keyframe: TransportKeyframe },
    /// Switches a peer between `FollowSessionTransport` and `IndependentAudition` modes (`M8.4`).
    SetTransportSyncMode {
        peer_id: String,
        mode: TransportSyncMode,
    },
    /// Announces a newly uploaded content-addressed sample blob (`/api/vibe/blobs/<sha256>`) to session peers (`M39.4`, `M40.1`, `M40.9`).
    SampleCasPublished {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        logical_path: String,
        sha256_hex: String,
        #[serde(default)]
        byte_len: usize,
        #[serde(default)]
        peer_id: String,
    },
}

/// Outbound WebSocket event broadcast from `tona-server` to connected session peers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CollabServerEvent {
    /// Full session state sent upon join or revision restore.
    SessionState { session: Box<CollabSessionView> },
    /// Broadcast when [`crate::collab::SessionActor`] sequences and commits an operation (`M8.2`).
    ServerOpCommitted(ServerOpCommitted),
    /// Returned when [`crate::collab::SessionActor`] rejects an operation due to RBAC or track lock (`M8.5`).
    Reject {
        op_id: String,
        reason: SessionRejectReason,
        message: String,
    },
    /// Broadcast when [`crate::collab::SessionActor`] updates role assignments or per-track `@user` locks (`M8.5`).
    GovernanceUpdated {
        op_id: String,
        author: String,
        server_rev: u64,
        peer_roles: alloc::collections::BTreeMap<String, SessionRole>,
        track_locks: alloc::collections::BTreeMap<String, String>,
    },
    /// Returned when a peer updates their local-only `Independent Audition` solo state (`M8.5`).
    LocalAuditionUpdated {
        op_id: String,
        peer_id: String,
        track_id: String,
        solo: bool,
        server_rev: u64,
    },
    /// Broadcast when a surgical edit is committed (after OT span rebasing).
    EditApplied {
        #[serde(default = "default_relative_path")]
        relative_path: String,
        revision: u64,
        sha256_hex: String,
        author_peer_id: String,
        description: String,
        rebased_start_byte: usize,
        rebased_end_byte: usize,
        replacement_text: String,
        source: String,
        lens: Box<TonaDocumentLens>,
        #[serde(default)]
        jj_change_id: String,
        #[serde(default)]
        jj_commit_id: String,
        #[serde(default)]
        jj_unified_diff: String,
    },
    /// Broadcast when a multi-file DAG edit is committed (`Track T.2`).
    MultiFileEditApplied { rev_id: u64, tree_hash: String },
    /// Broadcast when a peer begins or moves an ephemeral 60 Hz touch halo (`Track T.1`).
    PeerTouchHalo {
        peer_id: String,
        touch_state: ActiveTouchState,
    },
    /// Broadcast when a peer joins, leaves, or moves their cursor.
    PeerPresenceUpdated { peers: Vec<PeerPresence> },
    /// Broadcast when a peer emits a 30 Hz ephemeral [`PeerPresenceFrame`] (`M8.3`).
    PresenceFrameBroadcast { frame: PeerPresenceFrame },
    /// Server response to [`CollabClientMessage::ClockPing`] carrying timestamps for 4-timestamp NTP offset estimation (`M8.4`, `P1-3`).
    ClockPong {
        t0_client_ms: i64,
        server_ts_ms: i64,
        #[serde(default)]
        t1_client_ms: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        t1_server_recv_ms: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        t2_server_send_ms: Option<i64>,
    },
    /// Broadcast when a peer in `FollowSessionTransport` mode triggers Play, Stop, Pause, or Seek (`M8.4`).
    TransportKeyframeBroadcast { keyframe: TransportKeyframe },
    /// Broadcast when a peer switches between `FollowSessionTransport` and `IndependentAudition` (`M8.4`).
    TransportSyncModeUpdated {
        peer_id: String,
        mode: TransportSyncMode,
    },
    /// Broadcast when a peer seeks the playhead or jumps to a section.
    TransportUpdated {
        current_beat: f64,
        active_section: Option<String>,
        triggered_by: String,
    },
    /// Broadcast when a peer starts a live morph into a section; the playhead keeps running.
    SectionMorphStarted {
        section_name: String,
        start_beat: f64,
        end_beat: f64,
        triggered_by: String,
    },
    /// Broadcast when a peer engages or releases a momentary punch-in effect.
    PunchInFxUpdated {
        fx: PunchInFxKind,
        active: bool,
        intensity: f32,
        triggered_by: String,
    },
    /// Broadcast when an explicit content-addressed snapshot is persisted.
    SnapshotSaved {
        revision: u64,
        sha256_hex: String,
        label: String,
        cloud_synced: bool,
    },
    /// 60 FPS audio engine telemetry frame (`scope_samples`, `spectrum_bins`, stereo meters).
    TelemetryTick { telemetry: RuntimeTelemetryFrame },
    /// Broadcast when a peer adjusts an in-code touch slider ("slider slidie").
    SliderSlidieUpdated {
        peer_id: String,
        param_name: String,
        value: f64,
        unit: String,
    },
    /// Periodic timing and keyframe synchronization event to lock all peers' playheads.
    TimingKeyframe {
        session_hash: String,
        leader_peer_id: String,
        master_beat: f64,
        bpm: f64,
        server_timestamp_ms: u64,
        revision: u64,
        sha256_hex: String,
    },
    /// Broadcast when a spatial or temporal comment thread pin is created, replied to, or resolved (`Track U.1`).
    CommentThreadUpdated { thread: Box<CommentThread> },
    /// Broadcast when a peer posts a real-time chat message (`M8.8`).
    ChatMessageBroadcast { message: ChatMessage },
    /// Remote VST3/CLAP audio + GUI tick bundle (`Track AF.2`).
    RemoteVstTickBundle {
        plugin_id: String,
        audio_payload_hash: String,
        gui_frame_bytes: Vec<u8>,
    },
    /// Returned when a client's [`SessionRole`] forbids an operation (`Track AP.2`).
    PermissionDenied { role: SessionRole, reason: String },
    /// Real-time streaming event emitted by the multi-turn Co-Producer session (`M7.3`, `M8.2`).
    AgentStream {
        request_id: String,
        chunk: String,
        is_done: bool,
        error: Option<String>,
    },
    /// Broadcast when a peer uploads a content-addressed sample blob for remote hydration (`M39.4`, `M40.1`, `M40.9`).
    SampleCasPublished {
        session_id: String,
        logical_path: String,
        sha256_hex: String,
        byte_len: usize,
        peer_id: String,
    },
    /// Error notification when an invalid operation is rejected.
    Error { message: String },
}

/// Canonical WebSocket client message type alias (`Tracks T.1, U.1, AF.2, AP.2`).
pub type WsClientMessage = CollabClientMessage;

/// Canonical WebSocket server message type alias (`Tracks T.1, U.1, AF.2, AP.2`).
pub type WsServerMessage = CollabServerEvent;

/// Canonical collaborative server message type alias.
pub type CollabServerMessage = CollabServerEvent;
