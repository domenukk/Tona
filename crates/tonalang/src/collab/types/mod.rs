//! Strongly-typed DTOs and protocol messages for Hash-Addressed Collaborative
//! `Tona` Sessions (`#s=<hash>`), Span-Rebasing OT, and WebSocket sync.

mod protocol;

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

pub use self::protocol::*;
pub use super::presence::{
    ActiveKnobScrub, ClockPing, ClockPong, EphemeralPresenceChannel, NTP_CLOCK_WINDOW_SIZE,
    NtpClockSyncEstimator, PRESENCE_BROADCAST_INTERVAL_MS, PeerFocus, PeerPresenceFrame,
    PeerTransportSyncController, SessionTransportSyncState, TransportKeyframe, TransportSyncMode,
    TransportSyncState,
};
/// Default starter `Tona` composition when a session is created without initial code.
pub use crate::DEFAULT_INITIAL_SCRIPT;

/// Default human-readable title for newly created collaborative sessions.
pub const DEFAULT_SESSION_TITLE: &str = "Untitled Tona Session";

/// Generic placeholder session titles that should yield to a real song header or explicit title.
pub const PLACEHOLDER_SESSION_TITLES: &[&str] = &[
    "",
    DEFAULT_SESSION_TITLE,
    "Untitled Vibe Session",
    "Untitled Session",
    "Live Tona Session",
    "Live Studio Session",
    "Untitled Project",
];

/// Maximum character length accepted when inferring a song title from a top header comment.
const MAX_INFERRED_SONG_TITLE_CHARS: usize = 64;
/// Maximum number of leading source lines inspected when inferring a song title comment.
const MAX_SONG_TITLE_HEADER_LINES: usize = 6;

/// Returns `true` when `title` is empty or one of the generic placeholder session titles.
#[must_use]
pub fn is_placeholder_session_title(title: &str) -> bool {
    let trimmed = title.trim();
    PLACEHOLDER_SESSION_TITLES
        .iter()
        .any(|placeholder| trimmed.eq_ignore_ascii_case(placeholder))
}

/// Extracts a clean human-readable song title from the leading header comment (`// Title — ...`).
#[must_use]
pub fn extract_song_title_from_source(source: &str) -> Option<String> {
    for raw_line in source.lines().take(MAX_SONG_TITLE_HEADER_LINES) {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(rest) = line.strip_prefix("//") else {
            break;
        };
        let mut comment = rest.trim();
        if comment.is_empty() || comment.starts_with("===") || comment.starts_with("---") {
            continue;
        }
        if let Some((head, _)) = comment.split_once('—') {
            comment = head.trim();
        } else if let Some((head, _)) = comment.split_once(" - ") {
            comment = head.trim();
        }
        if !comment.is_empty() && comment.chars().count() <= MAX_INFERRED_SONG_TITLE_CHARS {
            return Some(String::from(comment));
        }
    }
    None
}

/// Resolves the best display title from an optional explicit title and `.tona` source code.
#[must_use]
pub fn resolve_session_display_title(explicit: Option<&str>, source: &str) -> String {
    if let Some(clean) = explicit
        .map(str::trim)
        .filter(|t| !is_placeholder_session_title(t))
    {
        return String::from(clean);
    }
    extract_song_title_from_source(source).unwrap_or_else(|| String::from(DEFAULT_SESSION_TITLE))
}

/// Canonical length in hex characters of a URL-safe session hash (`#s=<12 hex chars>`).
pub const SESSION_HASH_HEX_LEN: usize = 12;

/// Maximum number of revisions retained in memory per session for OT span rebasing.
pub const MAX_REVISION_HISTORY: usize = 256;

/// Maximum number of chat messages retained per collaborative session (`M8.8`).
pub const MAX_CHAT_MESSAGES: usize = 200;

/// Real-time chat message in a collaborative session (`M8.8`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    pub session_hash: String,
    pub author_peer_id: String,
    pub author_name: String,
    pub author_color: String,
    pub text: String,
    pub timestamp_ms: u64,
    #[serde(default)]
    pub referenced_line: Option<u32>,
    #[serde(default)]
    pub referenced_track_id: Option<String>,
}

/// Real-time cursor, section, and instrument presence of a connected collaborator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerPresence {
    /// Unique client identifier for the collaborator.
    pub peer_id: String,
    /// Human-readable display name shown in the studio top bar and gutter badges.
    pub display_name: String,
    /// Hex color assigned to this peer (e.g. `"#38BDF8"`).
    pub color_hex: String,
    /// Current 0-indexed byte offset of the peer's cursor in the `.tona` document.
    pub cursor_byte: usize,
    /// Name of the song section currently focused by this peer, if any.
    pub active_section: Option<String>,
    /// Identifier of the instrument currently selected by this peer, if any.
    pub active_instrument: Option<String>,
    /// Unix timestamp in milliseconds when this peer last sent an event.
    pub last_seen_unix_ms: u64,
}

/// Default workspace relative path (`"main.tona"`) when omitted on single-file operations (`M13.7`).
#[must_use]
pub fn default_relative_path() -> String {
    String::from("main.tona")
}

const SURGICAL_OP_PATH_PREFIX: &str = "\x00path:";
const SURGICAL_OP_PATH_SEP: char = '\x00';

fn encode_surgical_op_description(relative_path: &str, description: &str) -> String {
    let (_, clean_desc) = split_surgical_op_description(description);
    let trimmed_path = relative_path.trim();
    if trimmed_path.is_empty() || trimmed_path == "main.tona" {
        String::from(clean_desc)
    } else {
        alloc::format!("{SURGICAL_OP_PATH_PREFIX}{trimmed_path}{SURGICAL_OP_PATH_SEP}{clean_desc}")
    }
}

fn split_surgical_op_description(raw_description: &str) -> (&str, &str) {
    if let Some(rest) = raw_description.strip_prefix(SURGICAL_OP_PATH_PREFIX)
        && let Some(sep_idx) = rest.find(SURGICAL_OP_PATH_SEP)
    {
        let path = &rest[..sep_idx];
        let desc = &rest[sep_idx + 1..];
        let resolved_path = if path.is_empty() { "main.tona" } else { path };
        return (resolved_path, desc);
    }
    ("main.tona", raw_description)
}

#[derive(Serialize, Deserialize)]
struct SurgicalSpanEditOpWire {
    peer_id: String,
    base_revision: u64,
    #[serde(default = "default_relative_path")]
    relative_path: String,
    start_byte: usize,
    end_byte: usize,
    replacement_text: String,
    description: String,
}

impl From<SurgicalSpanEditOpWire> for SurgicalSpanEditOp {
    fn from(wire: SurgicalSpanEditOpWire) -> Self {
        Self {
            peer_id: wire.peer_id,
            base_revision: wire.base_revision,
            start_byte: wire.start_byte,
            end_byte: wire.end_byte,
            replacement_text: wire.replacement_text,
            description: encode_surgical_op_description(&wire.relative_path, &wire.description),
        }
    }
}

impl From<SurgicalSpanEditOp> for SurgicalSpanEditOpWire {
    fn from(op: SurgicalSpanEditOp) -> Self {
        let relative_path = String::from(op.relative_path());
        let description = String::from(op.clean_description());
        Self {
            peer_id: op.peer_id,
            base_revision: op.base_revision,
            relative_path,
            start_byte: op.start_byte,
            end_byte: op.end_byte,
            replacement_text: op.replacement_text,
            description,
        }
    }
}

/// Surgical byte-span edit operation submitted by a peer against `base_revision`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SurgicalSpanEditOpWire", into = "SurgicalSpanEditOpWire")]
pub struct SurgicalSpanEditOp {
    /// Originating collaborator peer ID.
    pub peer_id: String,
    /// Session revision number on which `start_byte..end_byte` was computed.
    pub base_revision: u64,
    /// Inclusive 0-indexed start byte offset in `base_revision`.
    pub start_byte: usize,
    /// Exclusive 0-indexed end byte offset in `base_revision`.
    pub end_byte: usize,
    /// Replacement `Tona` code snippet.
    pub replacement_text: String,
    /// Short description of the surgical edit (e.g. `"Scrub lead.cutoff -> 840.hz"`).
    pub description: String,
}

impl SurgicalSpanEditOp {
    /// Creates a [`SurgicalSpanEditOp`] targeting a specific workspace `relative_path` (`M13.7`).
    #[must_use]
    pub fn for_file(
        peer_id: impl Into<String>,
        base_revision: u64,
        relative_path: impl Into<String>,
        start_byte: usize,
        end_byte: usize,
        replacement_text: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        let rel = relative_path.into();
        let desc = description.into();
        Self {
            peer_id: peer_id.into(),
            base_revision,
            start_byte,
            end_byte,
            replacement_text: replacement_text.into(),
            description: encode_surgical_op_description(&rel, &desc),
        }
    }

    /// Returns a copy targeting `relative_path` (`M13.7`).
    #[must_use]
    pub fn with_relative_path(mut self, relative_path: impl Into<String>) -> Self {
        let rel = relative_path.into();
        self.description = encode_surgical_op_description(&rel, &self.description);
        self
    }

    /// Relative workspace path targeted by this operation (`"main.tona"` by default, `M13.7`).
    #[must_use]
    pub fn relative_path(&self) -> &str {
        split_surgical_op_description(&self.description).0
    }

    /// Human-readable description without internal file-routing metadata (`M13.7`).
    #[must_use]
    pub fn clean_description(&self) -> &str {
        split_surgical_op_description(&self.description).1
    }
}

/// Immutable log entry for a single committed revision in a collaborative session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRevisionEntry {
    /// Monotonically increasing 1-indexed revision number.
    pub revision: u64,
    /// Full SHA-256 hex digest of the `.tona` document at this revision.
    pub sha256_hex: String,
    /// Peer ID of the author who committed this revision.
    pub author_peer_id: String,
    /// Unix timestamp in milliseconds when this revision was committed.
    pub timestamp_unix_ms: u64,
    /// Human-readable summary of the mutation.
    pub description: String,
    /// Relative workspace path of the file modified in this revision (`M13.7`).
    #[serde(default = "default_relative_path")]
    pub relative_path: String,
    /// Rebased inclusive start byte offset applied to the prior revision.
    pub edit_start_byte: usize,
    /// Rebased exclusive end byte offset applied to the prior revision.
    pub edit_end_byte: usize,
    /// Byte length of the replacement snippet inserted at `edit_start_byte..edit_end_byte`.
    pub replacement_len: usize,
    /// Full `.tona` source snapshot at this revision so any historical revision can be restored.
    pub source_snapshot: String,
    /// Jujutsu (`jj`) Change ID (`JjChangeId`) for this revision (`M9.3`).
    #[serde(default)]
    pub jj_change_id: String,
    /// Jujutsu (`jj`) Commit ID (`JjCommitId`) for this revision (`M9.3`).
    #[serde(default)]
    pub jj_commit_id: String,
    /// Unified diff (`--- a/main.tona\n+++ b/main.tona\n...`) produced by `TonaJjRepo::diff_commits` (`M9.3`).
    #[serde(default)]
    pub jj_unified_diff: String,
}

#[derive(Serialize, Deserialize)]
struct SessionSnapshotRecordWire {
    session_hash: String,
    title: String,
    revision: u64,
    sha256_hex: String,
    source: String,
    #[serde(default)]
    files: alloc::collections::BTreeMap<String, String>,
    updated_at_unix_ms: u64,
    history: Vec<SessionRevisionEntry>,
    #[serde(default)]
    comment_threads: alloc::collections::BTreeMap<String, super::comments::CommentThread>,
    #[serde(default)]
    chat_messages: Vec<ChatMessage>,
    #[serde(default)]
    revision_dag: Option<super::span_ot_dag::MultiFileRevisionDag>,
    #[serde(default)]
    sample_cas_refs: alloc::collections::BTreeMap<String, String>,
    #[serde(default)]
    track_locks: alloc::collections::BTreeMap<String, String>,
    #[serde(default)]
    peer_roles: alloc::collections::BTreeMap<String, super::rbac_and_offline::SessionRole>,
    #[serde(default)]
    agent_room_policy: crate::agent_tools::SharedRoomAgentPolicy,
}

impl From<SessionSnapshotRecordWire> for SessionSnapshotRecord {
    fn from(mut wire: SessionSnapshotRecordWire) -> Self {
        if !wire.files.is_empty() {
            if let Some(ref mut dag) = wire.revision_dag {
                if let Some(head) = dag.nodes.get_mut(&dag.head_rev_id) {
                    for (k, v) in wire.files {
                        head.files_snapshot.insert(k, v);
                    }
                    head.tree_hash = super::span_ot_dag::compute_tree_sha256(&head.files_snapshot);
                }
            } else {
                wire.revision_dag = Some(super::span_ot_dag::MultiFileRevisionDag::new(wire.files));
            }
        }
        Self {
            session_hash: wire.session_hash,
            title: wire.title,
            revision: wire.revision,
            sha256_hex: wire.sha256_hex,
            source: wire.source,
            updated_at_unix_ms: wire.updated_at_unix_ms,
            history: wire.history,
            comment_threads: wire.comment_threads,
            chat_messages: wire.chat_messages,
            revision_dag: wire.revision_dag,
            sample_cas_refs: wire.sample_cas_refs,
            track_locks: wire.track_locks,
            peer_roles: wire.peer_roles,
            agent_room_policy: wire.agent_room_policy,
        }
    }
}

impl From<SessionSnapshotRecord> for SessionSnapshotRecordWire {
    fn from(rec: SessionSnapshotRecord) -> Self {
        let files = rec.files();
        Self {
            session_hash: rec.session_hash,
            title: rec.title,
            revision: rec.revision,
            sha256_hex: rec.sha256_hex,
            source: rec.source,
            files,
            updated_at_unix_ms: rec.updated_at_unix_ms,
            history: rec.history,
            comment_threads: rec.comment_threads,
            chat_messages: rec.chat_messages,
            revision_dag: rec.revision_dag,
            sample_cas_refs: rec.sample_cas_refs,
            track_locks: rec.track_locks,
            peer_roles: rec.peer_roles,
            agent_room_policy: rec.agent_room_policy,
        }
    }
}

/// Serializable record persisted to disk (`<dir>/sessions/<hash>.json`) and cloud storage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "SessionSnapshotRecordWire", into = "SessionSnapshotRecordWire")]
pub struct SessionSnapshotRecord {
    /// 12-character URL-safe session hash.
    pub session_hash: String,
    /// Human-readable session title.
    pub title: String,
    /// Current revision counter.
    pub revision: u64,
    /// SHA-256 hex digest of `source`.
    pub sha256_hex: String,
    /// Canonical `.tona` source code.
    pub source: String,
    /// Last modification timestamp in Unix milliseconds.
    pub updated_at_unix_ms: u64,
    /// Committed revision log entries.
    pub history: Vec<SessionRevisionEntry>,
    /// Persisted spatial/temporal comment threads (`Track U.1`).
    #[serde(default)]
    pub comment_threads: alloc::collections::BTreeMap<String, super::comments::CommentThread>,
    /// Persisted session chat messages (`M8.8`).
    #[serde(default)]
    pub chat_messages: Vec<ChatMessage>,
    /// Persisted multi-file branching revision DAG (`Track T.2`).
    #[serde(default)]
    pub revision_dag: Option<super::span_ot_dag::MultiFileRevisionDag>,
    /// Persisted content-addressed room sample manifest (`logical_path -> sha256_hex`, `P0-2`).
    #[serde(default)]
    pub sample_cas_refs: alloc::collections::BTreeMap<String, String>,
    /// Persisted per-track `@user` ownership locks (`track_id -> "@user"`).
    #[serde(default)]
    pub track_locks: alloc::collections::BTreeMap<String, String>,
    /// Persisted per-peer RBAC [`super::rbac_and_offline::SessionRole`] assignments.
    #[serde(default)]
    pub peer_roles: alloc::collections::BTreeMap<String, super::rbac_and_offline::SessionRole>,
    /// Persisted room-level AI Co-Producer policy (`everyone`, `owner_only`, `disabled`).
    #[serde(default)]
    pub agent_room_policy: crate::agent_tools::SharedRoomAgentPolicy,
}

impl SessionSnapshotRecord {
    /// Returns the multi-file lane workspace map (`relative_path -> source`, `M13.7`).
    #[must_use]
    pub fn files(&self) -> alloc::collections::BTreeMap<String, String> {
        let mut map = self
            .revision_dag
            .as_ref()
            .and_then(|dag| dag.nodes.get(&dag.head_rev_id))
            .map_or_else(alloc::collections::BTreeMap::new, |n| {
                n.files_snapshot.clone()
            });
        if !self.source.is_empty() {
            map.entry(default_relative_path())
                .or_insert_with(|| self.source.clone());
        }
        map
    }
}

/// UTF-8 byte-span replacement patch on a `.tona` document (`M8.2`, `M13.7`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextSpanPatch {
    /// Relative workspace file path targeted by this patch (`"main.tona"` by default, `M13.7`).
    #[serde(default = "default_relative_path")]
    pub relative_path: String,
    /// Inclusive 0-indexed UTF-8 start byte offset.
    pub start_byte: usize,
    /// Exclusive 0-indexed UTF-8 end byte offset.
    pub end_byte: usize,
    /// Replacement `Tona` snippet inserted at `start_byte..end_byte`.
    pub replacement_text: String,
}

impl TextSpanPatch {
    /// Creates a new [`TextSpanPatch`] on `"main.tona"` replacing `start_byte..end_byte` with `replacement_text`.
    #[must_use]
    pub fn new(start_byte: usize, end_byte: usize, replacement_text: impl Into<String>) -> Self {
        Self {
            relative_path: default_relative_path(),
            start_byte,
            end_byte,
            replacement_text: replacement_text.into(),
        }
    }

    /// Creates a new [`TextSpanPatch`] targeting `relative_path` (`M13.7`).
    #[must_use]
    pub fn for_file(
        relative_path: impl Into<String>,
        start_byte: usize,
        end_byte: usize,
        replacement_text: impl Into<String>,
    ) -> Self {
        Self {
            relative_path: relative_path.into(),
            start_byte,
            end_byte,
            replacement_text: replacement_text.into(),
        }
    }

    /// Applies this byte-span patch to `source`, returning the updated `.tona` string.
    ///
    /// # Errors
    ///
    /// Returns an error string if `start_byte..end_byte` is out of bounds or not on UTF-8 character boundaries.
    pub fn apply(&self, source: &str) -> Result<String, String> {
        crate::lens::apply_surgical_replacement(
            source,
            self.start_byte,
            self.end_byte,
            self.replacement_text.clone(),
        )
        .map(|res| res.new_source)
    }
}

/// Structured studio intent or surgical code-span operation sequenced by [`super::SessionActor`] (`M8.2`, `M8.5`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CollabIntentOp {
    /// Direct surgical UTF-8 byte-span edit on the `.tona` document.
    EditCodeSpan {
        patch: TextSpanPatch,
        #[serde(default)]
        target_track_id: Option<String>,
    },
    /// Updates a device or synth parameter on `track_id` (e.g. `cutoff: 1200.hz`, `punch: 0.90`).
    SetDeviceParam {
        track_id: String,
        #[serde(default)]
        device_name: Option<String>,
        param_name: String,
        value_expr: String,
    },
    /// Updates a clip or pattern body on `track_id` (optionally within `section_name`).
    EditClip {
        track_id: String,
        #[serde(default)]
        section_name: Option<String>,
        pattern_expr: String,
    },
    /// Updates a single step token in a track's pattern grid (`[x . . .]`).
    SetStep {
        track_id: String,
        #[serde(default)]
        section_name: Option<String>,
        step_index: usize,
        step_token: String,
    },
    /// Updates a track's row in the `mix { ... }` block (`gain_db`, `pan`, `mute`).
    SetMixRow {
        track_id: String,
        gain_db: Option<f32>,
        pan: Option<f32>,
        mute: Option<bool>,
    },
    /// Adds a new track declaration (`<track_id> = <declaration_expr>`) to the project.
    AddTrack {
        track_id: String,
        declaration_expr: String,
    },
    /// Deletes `track_id` and its pattern/mix references from the project (`Producer` only).
    DeleteTrack { track_id: String },
    /// Locks or unlocks `track_id` to an `@user` handle (`owner: Some("@alice")` or `None`).
    SetTrackLock {
        track_id: String,
        owner: Option<String>,
    },
    /// Changes a collaborator's session role (`Producer` only).
    SetPeerRole {
        target_peer_id: String,
        role: super::rbac_and_offline::SessionRole,
    },
    /// Toggles local-only `Independent Audition` solo on `track_id` (allowed for `Viewer`, `Jammer`, `Producer`).
    SetTrackSolo { track_id: String, solo: bool },
    /// Launches a live performance scene / section (`Jammer` and `Producer`).
    LaunchScene {
        section_name: String,
        quantize_beats: f64,
    },
}

/// Canonical alias for collaborative studio intents (`M8.2`, `M8.5`).
pub type StudioIntent = CollabIntentOp;

/// Sequenced operation log record submitted by a client and committed by [`super::SessionActor`] (`M8.2`, `M13.7`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpLogRecord {
    /// Unique client-assigned operation ID.
    pub op_id: String,
    /// Collaborator peer ID or `@handle` (e.g. `"@alice"`).
    pub author: String,
    /// Authoritative server revision that the client computed this op against.
    pub base_rev: u64,
    /// Relative workspace file path targeted by this operation (`"main.tona"` by default, `M13.7`).
    #[serde(default = "default_relative_path")]
    pub relative_path: String,
    /// Authoritative revision assigned by `SessionActor` upon commit (`0` prior to commit).
    #[serde(default)]
    pub committed_rev: u64,
    /// High-level studio intent or surgical code-span operation.
    pub op: CollabIntentOp,
    /// Rebased surgical text patch applied to transition from `committed_rev - 1` to `committed_rev`.
    #[serde(default)]
    pub committed_patch: Option<TextSpanPatch>,
    /// Full SHA-256 hex digest of the `.tona` document after applying `committed_patch`.
    #[serde(default)]
    pub full_source_hash: String,
    /// Unix timestamp in milliseconds when committed.
    #[serde(default)]
    pub timestamp_unix_ms: u64,
}

impl OpLogRecord {
    /// Creates an uncommitted [`OpLogRecord`] wrapping a [`CollabIntentOp`].
    #[must_use]
    pub fn new(
        op_id: impl Into<String>,
        author: impl Into<String>,
        base_rev: u64,
        op: CollabIntentOp,
    ) -> Self {
        Self::new_intent(op_id, author, base_rev, op)
    }

    /// Creates an uncommitted [`OpLogRecord`] wrapping a [`CollabIntentOp`].
    #[must_use]
    pub fn new_intent(
        op_id: impl Into<String>,
        author: impl Into<String>,
        base_rev: u64,
        op: CollabIntentOp,
    ) -> Self {
        let relative_path = match &op {
            CollabIntentOp::EditCodeSpan { patch, .. } if !patch.relative_path.is_empty() => {
                patch.relative_path.clone()
            }
            _ => default_relative_path(),
        };
        Self {
            op_id: op_id.into(),
            author: author.into(),
            base_rev,
            relative_path,
            committed_rev: 0,
            op,
            committed_patch: None,
            full_source_hash: String::new(),
            timestamp_unix_ms: 0,
        }
    }

    /// Creates an uncommitted [`OpLogRecord`] wrapping a direct [`TextSpanPatch`].
    #[must_use]
    pub fn new_span_patch(
        op_id: impl Into<String>,
        author: impl Into<String>,
        base_rev: u64,
        patch: TextSpanPatch,
    ) -> Self {
        Self::new_intent(
            op_id,
            author,
            base_rev,
            CollabIntentOp::EditCodeSpan {
                patch,
                target_track_id: None,
            },
        )
    }

    /// Returns a copy targeting `relative_path` (`M13.7`).
    #[must_use]
    pub fn with_relative_path(mut self, relative_path: impl Into<String>) -> Self {
        let rel = relative_path.into();
        if let CollabIntentOp::EditCodeSpan { ref mut patch, .. } = self.op {
            patch.relative_path.clone_from(&rel);
        }
        self.relative_path = rel;
        self
    }
}

/// Authoritative commit payload broadcast to all session peers when [`super::SessionActor`] commits an op (`M8.2`, `M13.7`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerOpCommitted {
    /// Newly assigned authoritative server revision (`server_rev`).
    pub rev: u64,
    /// Client operation ID that produced this commit.
    pub op_id: String,
    /// Author peer ID or `@handle`.
    pub author: String,
    /// Relative workspace file path modified by this commit (`"main.tona"` by default, `M13.7`).
    #[serde(default = "default_relative_path")]
    pub relative_path: String,
    /// Rebased surgical text patch applied to transition from `rev - 1` to `rev`.
    pub patch: TextSpanPatch,
    /// Full SHA-256 hex digest of the `.tona` document at `rev`.
    pub full_source_hash: String,
}

/// Structured rejection reason returned by [`super::SessionActor`] when an operation is forbidden or invalid (`M8.5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionRejectReason {
    /// Role (`Viewer` or `Jammer`) lacks permission for the operation.
    PermissionDenied,
    /// Target track is locked by another collaborator (`@user`).
    TrackLockedByPeer { track_id: String, owner: String },
    /// Operation span or target entity could not be resolved.
    InvalidOperation { details: String },
}

#[cfg(test)]
mod title_tests {
    use super::{
        DEFAULT_SESSION_TITLE, extract_song_title_from_source, is_placeholder_session_title,
        resolve_session_display_title,
    };

    #[test]
    fn resolves_song_title_from_header_over_placeholders() {
        let src = "// Neon Arcade 1994 — Slowed 4-on-the-Floor Hypnotic Vaporwave\nbpm: 76\n";
        assert_eq!(
            extract_song_title_from_source(src).as_deref(),
            Some("Neon Arcade 1994")
        );
        assert!(is_placeholder_session_title(DEFAULT_SESSION_TITLE));
        assert!(is_placeholder_session_title("Live Studio Session"));
        assert!(!is_placeholder_session_title("Neon Arcade 1994"));
        assert_eq!(
            resolve_session_display_title(Some(DEFAULT_SESSION_TITLE), src),
            "Neon Arcade 1994"
        );
        assert_eq!(
            resolve_session_display_title(Some("Custom Override"), src),
            "Custom Override"
        );
        assert_eq!(
            resolve_session_display_title(None, "bpm: 120\n"),
            DEFAULT_SESSION_TITLE
        );
    }
}
