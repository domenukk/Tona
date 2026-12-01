use alloc::{string::String, vec::Vec};
use core::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    ids::{ClientSeq, OpId, Rev},
    intent::StudioIntent,
};

/// 6-state sync lifecycle enum governing local-first offline/online transitions.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    /// Disconnected or local-only mode; commits accumulate into the outbox.
    #[default]
    LocalOffline,
    /// Transport connection attempt in flight.
    Connecting,
    /// Exchanging `Hello` handshake and awaiting catch-up payload from server.
    Handshaking,
    /// Transforming local outbox operations against concurrent server operations.
    RebasingOutbox,
    /// Fully caught up and synchronized with the authoritative server session.
    OnlineSynced,
    /// Rebase encountered conflicting mutations on the same AST node/span.
    ConflictPending,
}

impl fmt::Display for SyncState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LocalOffline => write!(f, "local_offline"),
            Self::Connecting => write!(f, "connecting"),
            Self::Handshaking => write!(f, "handshaking"),
            Self::RebasingOutbox => write!(f, "rebasing_outbox"),
            Self::OnlineSynced => write!(f, "online_synced"),
            Self::ConflictPending => write!(f, "conflict_pending"),
        }
    }
}

/// Committed operation log record stored in the local outbox or server log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpLogRecord {
    /// Globally unique or session-scoped monotonic operation identifier.
    pub op_id: OpId,
    /// Base revision this operation was authored against.
    pub base_rev: Rev,
    /// Client-local sequence number for idempotency and ACK tracking.
    pub client_seq: ClientSeq,
    /// Domain mutation intent.
    pub intent: StudioIntent,
    /// Optional diff or patch representation for text edits.
    #[serde(default)]
    pub patch: Option<String>,
    /// Milliseconds since Unix epoch when authored or committed.
    #[serde(default)]
    pub timestamp_ms: u64,
}

impl OpLogRecord {
    /// Constructs a new [`OpLogRecord`].
    #[must_use]
    pub const fn new(
        op_id: OpId,
        base_rev: Rev,
        client_seq: ClientSeq,
        intent: StudioIntent,
        patch: Option<String>,
    ) -> Self {
        Self {
            op_id,
            base_rev,
            client_seq,
            intent,
            patch,
            timestamp_ms: 0,
        }
    }

    /// Attaches an epoch timestamp in milliseconds.
    #[must_use]
    pub const fn with_timestamp(mut self, timestamp_ms: u64) -> Self {
        self.timestamp_ms = timestamp_ms;
        self
    }
}

/// Initial handshake message sent from client to server upon reconnect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// Unique collaboration session identifier.
    pub session_id: String,
    /// Connecting peer or client identifier.
    pub client_id: String,
    /// Highest revision confirmed and applied on the client before reconnect.
    pub last_seen_server_rev: Rev,
    /// Number of un-ACKed operations queued in the client's outbox.
    pub outbox_len: u32,
}

impl Hello {
    #[must_use]
    pub const fn new(
        session_id: String,
        client_id: String,
        last_seen_server_rev: Rev,
        outbox_len: u32,
    ) -> Self {
        Self {
            session_id,
            client_id,
            last_seen_server_rev,
            outbox_len,
        }
    }
}

pub type HelloMessage = Hello;

/// Handshake catch-up message sent from server to client with missed operations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerCatchUp {
    /// Current authoritative revision on the server.
    pub current_rev: Rev,
    /// Authoritative operations missed by the client since `last_seen_server_rev`.
    pub missed_ops: Vec<OpLogRecord>,
    /// Server session epoch timestamp for clock skew verification.
    pub server_epoch: u64,
}

impl ServerCatchUp {
    #[must_use]
    pub const fn new(current_rev: Rev, missed_ops: Vec<OpLogRecord>, server_epoch: u64) -> Self {
        Self {
            current_rev,
            missed_ops,
            server_epoch,
        }
    }
}

pub type ServerCatchUpMessage = ServerCatchUp;

/// Handshake ACK sent by client after rebasing outbox operations over missed ops.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientCatchUpAck {
    /// Rebased operations ready for server commit and peer broadcast.
    pub rebased_ops: Vec<OpLogRecord>,
}

impl ClientCatchUpAck {
    #[must_use]
    pub const fn new(rebased_ops: Vec<OpLogRecord>) -> Self {
        Self { rebased_ops }
    }
}

pub type ClientCatchUpAckMessage = ClientCatchUpAck;

/// Policy for resolving an AST node / span conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolution {
    /// Favor the local offline modification, overwriting or rebasing over remote.
    KeepMine,
    /// Discard local offline mutation and accept authoritative remote state.
    KeepRemote,
    /// Retain bookmark and surface diff UI for non-destructive visual resolution.
    OpenDiff,
}

impl fmt::Display for ConflictResolution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KeepMine => write!(f, "keep_mine"),
            Self::KeepRemote => write!(f, "keep_remote"),
            Self::OpenDiff => write!(f, "open_diff"),
        }
    }
}

/// Diverged fork bookmark preserving offline state when merge cannot be cleanly automated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkBookmark {
    /// Human and machine readable bookmark name (e.g. `offline-clientA-1718000000`).
    pub name: String,
    /// Originating client / peer identifier.
    pub peer_id: String,
    /// Creation timestamp in milliseconds since epoch.
    pub timestamp_ms: u64,
    /// Server revision at which divergence occurred.
    pub base_rev: Rev,
}

impl ForkBookmark {
    #[must_use]
    pub fn new(peer_id: impl Into<String>, timestamp_ms: u64, base_rev: Rev) -> Self {
        let peer_str = peer_id.into();
        let name = alloc::format!("offline-{peer_str}-{timestamp_ms}");
        Self {
            name,
            peer_id: peer_str,
            timestamp_ms,
            base_rev,
        }
    }
}

/// Conflict record capturing both competing versions of a mutated AST node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConflictRecord {
    /// Unique conflict identifier.
    pub conflict_id: String,
    /// Fork bookmark automatically generated to preserve offline branch.
    pub bookmark: ForkBookmark,
    /// Local operation that diverged while offline.
    pub local_op: OpLogRecord,
    /// Remote authoritative operation committed concurrently on the server.
    pub remote_op: OpLogRecord,
    /// Active resolution disposition.
    pub resolution: ConflictResolution,
    /// Key identifying the collided AST node, parameter, or span.
    pub target_key: String,
}

/// Envelope grouping any sync handshake message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncMessage {
    Hello(Hello),
    ServerCatchUp(ServerCatchUp),
    ClientCatchUpAck(ClientCatchUpAck),
}
