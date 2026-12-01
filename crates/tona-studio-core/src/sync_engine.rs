use alloc::{format, string::String, vec::Vec};
use core::fmt;

use tona_studio_protocol::{
    ids::{ClientSeq, OpId, Rev, TrackId},
    intent::StudioIntent,
    server::SaveStatus,
    sync::{
        ClientCatchUpAck, ConflictRecord, ConflictResolution, ForkBookmark, Hello, OpLogRecord,
        ServerCatchUp, SyncState,
    },
};

use crate::{
    intents::{Reject, reduce_intent},
    state::StudioState,
};

/// Magic bytes for binary framed outbox persistence: `b"VOBX"`.
pub const OUTBOX_FRAME_MAGIC: &[u8; 4] = b"VOBX";

/// Binary framing protocol version.
pub const OUTBOX_FRAME_VERSION: u16 = 1;

/// Fixed-size header for an outbox frame: 4 (magic) + 2 (version) + 4 (len) = 10 bytes.
pub const OUTBOX_FRAME_HEADER_SIZE: usize = 10;

/// Errors returned by [`SyncEngine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncEngineError {
    /// Invalid state machine transition requested.
    InvalidStateTransition {
        from: SyncState,
        to: SyncState,
        reason: &'static str,
    },
    /// Binary frame header or payload corruption.
    CorruptFrame(String),
    /// Rebase halted due to pending AST conflicts.
    ConflictHalted { conflict_count: usize },
    /// Conflict ID could not be located in pending conflicts list.
    ConflictNotFound(String),
    /// Failed to serialize record with postcard.
    SerializationError(String),
    /// Failed to apply domain intent during rebase.
    IntentRejected(Reject),
}

impl fmt::Display for SyncEngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidStateTransition { from, to, reason } => {
                write!(
                    f,
                    "Invalid sync state transition from {from} to {to}: {reason}"
                )
            }
            Self::CorruptFrame(msg) => write!(f, "Corrupt outbox frame: {msg}"),
            Self::ConflictHalted { conflict_count } => {
                write!(
                    f,
                    "Sync rebase halted due to {conflict_count} pending conflicts"
                )
            }
            Self::ConflictNotFound(id) => write!(f, "Conflict not found: {id}"),
            Self::SerializationError(msg) => write!(f, "Serialization error: {msg}"),
            Self::IntentRejected(rej) => write!(f, "Intent rejected during rebase: {rej:?}"),
        }
    }
}

/// Result of processing a [`ServerCatchUp`] payload.
#[derive(Debug, Clone, PartialEq)]
pub enum CatchUpOutcome {
    /// Rebase completed cleanly; client acknowledged rebased outbox operations.
    Synced(ClientCatchUpAck),
    /// Rebase encountered conflicting mutations; bookmark forked and resolution is pending.
    Conflict {
        conflicts: Vec<ConflictRecord>,
        bookmark: ForkBookmark,
    },
}

impl CatchUpOutcome {
    #[must_use]
    pub const fn is_synced(&self) -> bool {
        matches!(self, Self::Synced(_))
    }

    #[must_use]
    pub const fn is_conflict(&self) -> bool {
        matches!(self, Self::Conflict { .. })
    }

    #[must_use]
    pub const fn ack(&self) -> Option<&ClientCatchUpAck> {
        match self {
            Self::Synced(ack) => Some(ack),
            Self::Conflict { .. } => None,
        }
    }
}

use serde::{Deserialize, Serialize};

/// 6-state offline outbox, reconnect handshake, and OT rebase engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncEngine {
    /// Active 6-state lifecycle disposition.
    pub state: SyncState,
    /// Collaboration session identifier.
    pub session_id: String,
    /// Local peer / client identifier.
    pub client_id: String,
    /// Highest server revision acked or confirmed.
    pub last_seen_server_rev: Rev,
    /// Monotonic sequence counter for client outbox records.
    next_client_seq: u64,
    /// Queued unconfirmed local operations.
    outbox: Vec<OpLogRecord>,
    /// Active unresolved conflicts pending user resolution.
    pending_conflicts: Vec<ConflictRecord>,
    /// History of automatically forked divergence bookmarks.
    fork_bookmarks: Vec<ForkBookmark>,
    /// Clock in milliseconds since epoch (configurable for deterministic testing).
    clock_ms: u64,
    /// Base state snapshot when outbox began accumulating uncommitted local changes.
    #[serde(skip)]
    base_state: Option<StudioState>,
}

impl SyncEngine {
    /// Constructs a new [`SyncEngine`] in `LocalOffline` state.
    #[must_use]
    pub fn new(session_id: impl Into<String>, client_id: impl Into<String>) -> Self {
        Self {
            state: SyncState::LocalOffline,
            session_id: session_id.into(),
            client_id: client_id.into(),
            last_seen_server_rev: Rev(1),
            next_client_seq: 1,
            outbox: Vec::new(),
            pending_conflicts: Vec::new(),
            fork_bookmarks: Vec::new(),
            clock_ms: 0,
            base_state: None,
        }
    }

    /// Constructs a [`SyncEngine`] with an explicit base revision.
    #[must_use]
    pub fn with_rev(
        session_id: impl Into<String>,
        client_id: impl Into<String>,
        base_rev: Rev,
    ) -> Self {
        Self {
            state: SyncState::LocalOffline,
            session_id: session_id.into(),
            client_id: client_id.into(),
            last_seen_server_rev: base_rev,
            next_client_seq: 1,
            outbox: Vec::new(),
            pending_conflicts: Vec::new(),
            fork_bookmarks: Vec::new(),
            clock_ms: 0,
            base_state: None,
        }
    }

    /// Configures the engine clock timestamp in milliseconds.
    pub const fn set_clock_ms(&mut self, timestamp_ms: u64) {
        self.clock_ms = timestamp_ms;
    }

    /// Returns the engine clock timestamp in milliseconds.
    #[must_use]
    pub const fn clock_ms(&self) -> u64 {
        self.clock_ms
    }

    /// Returns the active 6-state lifecycle phase.
    #[must_use]
    pub const fn state(&self) -> SyncState {
        self.state
    }

    /// Returns the current outbox queue length.
    #[must_use]
    pub const fn outbox_len(&self) -> usize {
        self.outbox.len()
    }

    /// Returns true if the outbox is empty.
    #[must_use]
    pub const fn is_outbox_empty(&self) -> bool {
        self.outbox.is_empty()
    }

    /// Returns an immutable reference to the queued outbox operations.
    #[must_use]
    pub const fn outbox(&self) -> &[OpLogRecord] {
        self.outbox.as_slice()
    }

    /// Returns an immutable slice of active pending conflicts.
    #[must_use]
    pub fn pending_conflicts(&self) -> &[ConflictRecord] {
        &self.pending_conflicts
    }

    /// Returns an immutable slice of all forked divergence bookmarks.
    #[must_use]
    pub fn fork_bookmarks(&self) -> &[ForkBookmark] {
        &self.fork_bookmarks
    }

    /// Sets the base state snapshot prior to accumulating uncommitted outbox changes.
    pub fn set_base_state(&mut self, state: StudioState) {
        if self.base_state.is_none() {
            self.base_state = Some(state);
        }
    }

    /// Sets or overwrites the base state snapshot unconditionally.
    pub fn force_set_base_state(&mut self, state: StudioState) {
        self.base_state = Some(state);
    }

    /// Returns an immutable reference to the base state snapshot, if present.
    #[must_use]
    pub const fn base_state(&self) -> Option<&StudioState> {
        self.base_state.as_ref()
    }

    /// Clears the base state snapshot.
    pub fn clear_base_state(&mut self) {
        self.base_state = None;
    }

    /// Queues a committed operation into the outbox.
    pub fn queue_committed_op(
        &mut self,
        op_id: OpId,
        base_rev: Rev,
        intent: StudioIntent,
        patch: Option<String>,
    ) -> OpLogRecord {
        let client_seq = ClientSeq(self.next_client_seq);
        self.next_client_seq += 1;
        let record = OpLogRecord::new(op_id, base_rev, client_seq, intent, patch)
            .with_timestamp(self.clock_ms);
        self.outbox.push(record.clone());
        record
    }

    /// Invoked whenever an intent is applied to the local studio core.
    pub fn on_intent_applied(
        &mut self,
        op_id: OpId,
        base_rev: Rev,
        intent: StudioIntent,
        patch: Option<String>,
    ) -> OpLogRecord {
        self.queue_committed_op(op_id, base_rev, intent, patch)
    }

    /// Inserts a pre-constructed [`OpLogRecord`] directly into the outbox.
    pub fn queue_record(&mut self, record: OpLogRecord) {
        if record.client_seq.0 >= self.next_client_seq {
            self.next_client_seq = record.client_seq.0 + 1;
        }
        self.outbox.push(record);
    }

    /// Drains all records currently queued in the outbox.
    pub fn drain_outbox(&mut self) -> Vec<OpLogRecord> {
        self.base_state = None;
        core::mem::take(&mut self.outbox)
    }

    /// Removes confirmed records whose `client_seq` is <= `acked_seq`.
    pub fn ack_through_client_seq(&mut self, acked_seq: ClientSeq) {
        self.outbox.retain(|rec| rec.client_seq.0 > acked_seq.0);
        if self.outbox.is_empty() {
            self.base_state = None;
        }
    }

    /// Clears the outbox queue completely.
    pub fn clear_outbox(&mut self) {
        self.outbox.clear();
        self.base_state = None;
    }

    /// Derives the high-level [`SaveStatus`] corresponding to current sync state.
    #[must_use]
    pub fn save_status(&self, peer_count: u32) -> SaveStatus {
        match self.state {
            SyncState::LocalOffline => SaveStatus::SavedLocal {
                local_ops_count: self.outbox.len() as u32,
            },
            SyncState::Connecting | SyncState::Handshaking | SyncState::RebasingOutbox => {
                SaveStatus::Saving
            }
            SyncState::OnlineSynced => SaveStatus::Synced {
                rev: self.last_seen_server_rev,
                peer_count,
            },
            SyncState::ConflictPending => SaveStatus::Error {
                message: format!(
                    "Sync conflict pending resolution ({} conflicts)",
                    self.pending_conflicts.len()
                ),
            },
        }
    }

    // ========================================================================
    // State Transitions
    // ========================================================================

    /// Transitions engine from `LocalOffline` to `Connecting`.
    ///
    /// # Errors
    /// Returns [`SyncEngineError::InvalidStateTransition`] if not in `LocalOffline`.
    pub fn connect(&mut self) -> Result<(), SyncEngineError> {
        if self.state != SyncState::LocalOffline && self.state != SyncState::ConflictPending {
            return Err(SyncEngineError::InvalidStateTransition {
                from: self.state,
                to: SyncState::Connecting,
                reason: "Can only initiate connection from LocalOffline or resolved ConflictPending",
            });
        }
        self.state = SyncState::Connecting;
        Ok(())
    }

    /// Initiates handshake after transport is connected, emitting the [`Hello`] message.
    ///
    /// # Errors
    /// Returns [`SyncEngineError::InvalidStateTransition`] if not in `Connecting`.
    pub fn initiate_handshake(&mut self) -> Result<Hello, SyncEngineError> {
        if self.state != SyncState::Connecting {
            return Err(SyncEngineError::InvalidStateTransition {
                from: self.state,
                to: SyncState::Handshaking,
                reason: "Can only initiate handshake while in Connecting state",
            });
        }
        self.state = SyncState::Handshaking;
        Ok(Hello::new(
            self.session_id.clone(),
            self.client_id.clone(),
            self.last_seen_server_rev,
            self.outbox.len() as u32,
        ))
    }

    /// Aborts current connection/handshake and reverts to `LocalOffline`.
    pub const fn disconnect(&mut self) {
        self.state = SyncState::LocalOffline;
    }

    /// Receives authoritative [`ServerCatchUp`] and executes OT rebase of outbox ops.
    ///
    /// # Errors
    /// Returns [`SyncEngineError::InvalidStateTransition`] if not in `Handshaking`.
    pub fn process_server_catchup(
        &mut self,
        catchup: ServerCatchUp,
        core_state: &mut StudioState,
    ) -> Result<CatchUpOutcome, SyncEngineError> {
        if self.state != SyncState::Handshaking {
            return Err(SyncEngineError::InvalidStateTransition {
                from: self.state,
                to: SyncState::RebasingOutbox,
                reason: "Can only process catchup while in Handshaking state",
            });
        }
        self.state = SyncState::RebasingOutbox;

        // 1. Detect any concurrent AST collisions between outbox and missed ops.
        let mut new_conflicts = Vec::new();
        for local_op in &self.outbox {
            for remote_op in &catchup.missed_ops {
                if let Some(target_key) =
                    detect_intent_conflict(&local_op.intent, &remote_op.intent)
                {
                    let conflict_id = format!(
                        "conflict-{}-{}-{}",
                        self.client_id, local_op.op_id.0, remote_op.op_id.0
                    );
                    let bookmark = ForkBookmark::new(
                        &self.client_id,
                        self.clock_ms,
                        self.last_seen_server_rev,
                    );
                    let record = ConflictRecord {
                        conflict_id,
                        bookmark,
                        local_op: local_op.clone(),
                        remote_op: remote_op.clone(),
                        resolution: ConflictResolution::OpenDiff,
                        target_key,
                    };
                    new_conflicts.push(record);
                }
            }
        }

        // 2. If conflicts occurred, automatically fork bookmark and enter ConflictPending.
        if !new_conflicts.is_empty() {
            let primary_bookmark = new_conflicts[0].bookmark.clone();
            self.fork_bookmarks.push(primary_bookmark.clone());
            self.pending_conflicts.extend(new_conflicts.clone());
            self.state = SyncState::ConflictPending;
            return Ok(CatchUpOutcome::Conflict {
                conflicts: new_conflicts,
                bookmark: primary_bookmark,
            });
        }

        // 3. No conflicts: apply missed operations to local state, rebasing pending outbox.
        if !catchup.missed_ops.is_empty() {
            if let Some(base) = self.base_state.take() {
                *core_state = base;
                for remote_op in &catchup.missed_ops {
                    reduce_intent(core_state, remote_op.intent.clone())
                        .map_err(SyncEngineError::IntentRejected)?;
                }
                let new_confirmed = core_state.clone();
                for local_op in &self.outbox {
                    reduce_intent(core_state, local_op.intent.clone())
                        .map_err(SyncEngineError::IntentRejected)?;
                }
                if !self.outbox.is_empty() {
                    self.base_state = Some(new_confirmed);
                }
            } else {
                for remote_op in &catchup.missed_ops {
                    reduce_intent(core_state, remote_op.intent.clone())
                        .map_err(SyncEngineError::IntentRejected)?;
                }
            }
        }

        // 4. Transform outbox operations: update base_rev to server's current_rev.
        let mut rebased_ops = Vec::with_capacity(self.outbox.len());
        for local_op in &mut self.outbox {
            local_op.base_rev = catchup.current_rev;
            rebased_ops.push(local_op.clone());
        }

        self.state = SyncState::OnlineSynced;
        self.last_seen_server_rev = core_state.revision;

        Ok(CatchUpOutcome::Synced(ClientCatchUpAck::new(rebased_ops)))
    }

    /// Resolves an active conflict with the selected [`ConflictResolution`].
    ///
    /// # Errors
    /// Returns [`SyncEngineError::ConflictNotFound`] if `conflict_id` is missing.
    pub fn resolve_conflict(
        &mut self,
        conflict_id: &str,
        resolution: ConflictResolution,
        core_state: &mut StudioState,
    ) -> Result<(), SyncEngineError> {
        let pos = self
            .pending_conflicts
            .iter()
            .position(|c| c.conflict_id == conflict_id)
            .ok_or_else(|| SyncEngineError::ConflictNotFound(conflict_id.into()))?;

        let conflict = self.pending_conflicts.remove(pos);

        match resolution {
            ConflictResolution::KeepMine => {
                reduce_intent(core_state, conflict.local_op.intent)
                    .map_err(SyncEngineError::IntentRejected)?;
                self.last_seen_server_rev = core_state.revision;
            }
            ConflictResolution::KeepRemote | ConflictResolution::OpenDiff => {
                reduce_intent(core_state, conflict.remote_op.intent)
                    .map_err(SyncEngineError::IntentRejected)?;
                self.last_seen_server_rev = core_state.revision;
            }
        }

        if self.pending_conflicts.is_empty() {
            self.state = SyncState::OnlineSynced;
        }

        Ok(())
    }

    // ========================================================================
    // Persistent Framing & Binary Serialization
    // ========================================================================

    /// Serializes entire current outbox to a binary framed buffer.
    ///
    /// # Errors
    /// Returns [`SyncEngineError`] if serialization fails.
    pub fn serialize_outbox(&self) -> Result<Vec<u8>, SyncEngineError> {
        let mut out = Vec::new();
        for record in &self.outbox {
            let framed = encode_framed_record(record)?;
            out.extend_from_slice(&framed);
        }
        Ok(out)
    }

    /// Decodes framed binary records and appends them to this engine's outbox.
    ///
    /// # Errors
    /// Returns [`SyncEngineError`] if frames are corrupt.
    pub fn load_outbox_from_bytes(&mut self, bytes: &[u8]) -> Result<usize, SyncEngineError> {
        let records = decode_framed_records(bytes)?;
        let count = records.len();
        for rec in records {
            self.queue_record(rec);
        }
        Ok(count)
    }
}

/// Encodes a single [`OpLogRecord`] into a framed binary slice:
/// `[magic: 4 bytes "VOBX"][version: 2 bytes LE][length: 4 bytes LE][postcard payload]`.
///
/// # Errors
/// Returns [`SyncEngineError::SerializationError`] if postcard serialization fails.
pub fn encode_framed_record(record: &OpLogRecord) -> Result<Vec<u8>, SyncEngineError> {
    let payload = tona_studio_protocol::serialize_postcard(record).map_err(|err| {
        SyncEngineError::SerializationError(format!("Postcard serialization failed: {err}"))
    })?;
    let mut buf = Vec::with_capacity(OUTBOX_FRAME_HEADER_SIZE + payload.len());
    buf.extend_from_slice(OUTBOX_FRAME_MAGIC);
    buf.extend_from_slice(&OUTBOX_FRAME_VERSION.to_le_bytes());
    buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    buf.extend_from_slice(&payload);
    Ok(buf)
}

/// Decodes framed binary records from a byte slice, tolerating partial tail truncation.
///
/// # Errors
/// Returns [`SyncEngineError::CorruptFrame`] if magic or version mismatch.
pub fn decode_framed_records(bytes: &[u8]) -> Result<Vec<OpLogRecord>, SyncEngineError> {
    let mut records = Vec::new();
    let mut cursor = 0;

    while cursor + OUTBOX_FRAME_HEADER_SIZE <= bytes.len() {
        if &bytes[cursor..cursor + 4] != OUTBOX_FRAME_MAGIC {
            return Err(SyncEngineError::CorruptFrame(String::from(
                "Invalid magic header bytes (expected VOBX)",
            )));
        }
        let version = u16::from_le_bytes([bytes[cursor + 4], bytes[cursor + 5]]);
        if version != OUTBOX_FRAME_VERSION {
            return Err(SyncEngineError::CorruptFrame(String::from(
                "Unsupported frame protocol version",
            )));
        }
        let len = u32::from_le_bytes([
            bytes[cursor + 6],
            bytes[cursor + 7],
            bytes[cursor + 8],
            bytes[cursor + 9],
        ]) as usize;

        cursor += OUTBOX_FRAME_HEADER_SIZE;
        if cursor + len > bytes.len() {
            // Partial or truncated tail frame: stop without error.
            break;
        }

        let payload = &bytes[cursor..cursor + len];
        cursor += len;

        let record: OpLogRecord =
            tona_studio_protocol::deserialize_postcard(payload).map_err(|err| {
                SyncEngineError::CorruptFrame(format!(
                    "Postcard payload deserialization failed: {err}"
                ))
            })?;
        records.push(record);
    }

    Ok(records)
}

/// Detects whether two operations collide on the same AST node, parameter, or span.
#[must_use]
pub fn detect_intent_conflict(local: &StudioIntent, remote: &StudioIntent) -> Option<String> {
    if local == remote {
        // Idempotent identical mutations do not conflict.
        return None;
    }

    match (local, remote) {
        // Code text conflicts
        (StudioIntent::EditCodeText { .. }, StudioIntent::EditCodeText { .. }) => {
            Some(String::from("code_text"))
        }

        // Clip-level operations
        (
            StudioIntent::MoveClip {
                clip_id: c1,
                track_id: t1,
                ..
            },
            StudioIntent::MoveClip { clip_id: c2, .. },
        )
        | (
            StudioIntent::TrimClipStart {
                clip_id: c1,
                track_id: t1,
                ..
            },
            StudioIntent::TrimClipStart { clip_id: c2, .. },
        )
        | (
            StudioIntent::TrimClipEnd {
                clip_id: c1,
                track_id: t1,
                ..
            },
            StudioIntent::TrimClipEnd { clip_id: c2, .. },
        )
        | (
            StudioIntent::SetClipGainDb {
                clip_id: c1,
                track_id: t1,
                ..
            },
            StudioIntent::SetClipGainDb { clip_id: c2, .. },
        )
        | (
            StudioIntent::SetClipFade {
                clip_id: c1,
                track_id: t1,
                ..
            },
            StudioIntent::SetClipFade { clip_id: c2, .. },
        )
        | (
            StudioIntent::RenameClip {
                clip_id: c1,
                track_id: t1,
                ..
            },
            StudioIntent::RenameClip { clip_id: c2, .. },
        ) => {
            if c1 == c2 {
                Some(format!("clip:{}:{}", t1.0, c1.0))
            } else {
                None
            }
        }
        (
            StudioIntent::MoveClip {
                clip_id: c1,
                track_id: t1,
                ..
            },
            StudioIntent::DeleteClips { clip_ids, .. },
        ) => {
            if clip_ids.contains(c1) {
                Some(format!("clip:{}:{}", t1.0, c1.0))
            } else {
                None
            }
        }
        (
            StudioIntent::DeleteClips { clip_ids, .. },
            StudioIntent::MoveClip {
                clip_id: c2,
                track_id: t2,
                ..
            },
        ) => {
            if clip_ids.contains(c2) {
                Some(format!("clip:{}:{}", t2.0, c2.0))
            } else {
                None
            }
        }

        // Track-level volume and pan conflicts
        (
            StudioIntent::SetTrackVolumeDb { track_id: t1, .. },
            StudioIntent::SetTrackVolumeDb { track_id: t2, .. },
        ) => {
            if t1 == t2 {
                Some(format!("track_volume:{}", t1.0))
            } else {
                None
            }
        }
        (
            StudioIntent::SetTrackPan { track_id: t1, .. },
            StudioIntent::SetTrackPan { track_id: t2, .. },
        ) => {
            if t1 == t2 {
                Some(format!("track_pan:{}", t1.0))
            } else {
                None
            }
        }
        (
            StudioIntent::ToggleTrackMute { track_id: t1 },
            StudioIntent::ToggleTrackMute { track_id: t2 },
        ) => {
            if t1 == t2 {
                Some(format!("track_mute:{}", t1.0))
            } else {
                None
            }
        }
        (
            StudioIntent::RenameTrack { track_id: t1, .. },
            StudioIntent::RenameTrack { track_id: t2, .. },
        ) => {
            if t1 == t2 {
                Some(format!("track_rename:{}", t1.0))
            } else {
                None
            }
        }
        (
            StudioIntent::SetTrackColor { track_id: t1, .. },
            StudioIntent::SetTrackColor { track_id: t2, .. },
        ) => {
            if t1 == t2 {
                Some(format!("track_color:{}", t1.0))
            } else {
                None
            }
        }
        (
            StudioIntent::DeleteTrack { track_id: t1 },
            StudioIntent::DeleteTrack { track_id: t2 },
        ) => {
            if t1 == t2 {
                Some(format!("track:{}", t1.0))
            } else {
                None
            }
        }

        // Structural deletion vs modification
        (StudioIntent::DeleteTrack { track_id: t1 }, other) => {
            if intent_touches_track(other, *t1) {
                Some(format!("track:{}", t1.0))
            } else {
                None
            }
        }
        (other, StudioIntent::DeleteTrack { track_id: t2 }) => {
            if intent_touches_track(other, *t2) {
                Some(format!("track:{}", t2.0))
            } else {
                None
            }
        }

        // Device parameter conflicts
        (
            StudioIntent::SetDeviceParam {
                track_id: t1,
                device_id: d1,
                param_id: p1,
                ..
            },
            StudioIntent::SetDeviceParam {
                track_id: t2,
                device_id: d2,
                param_id: p2,
                ..
            },
        ) => {
            if t1 == t2 && d1 == d2 && p1 == p2 {
                Some(format!("device_param:{}:{}:{}", t1.0, d1.0, p1.0))
            } else {
                None
            }
        }
        (
            StudioIntent::ToggleDeviceBypass {
                track_id: t1,
                device_id: d1,
            },
            StudioIntent::ToggleDeviceBypass {
                track_id: t2,
                device_id: d2,
            },
        ) => {
            if t1 == t2 && d1 == d2 {
                Some(format!("device_bypass:{}:{}", t1.0, d1.0))
            } else {
                None
            }
        }

        // Sequencer & Drum Step conflicts
        (
            StudioIntent::ToggleDrumStep {
                track_id: t1,
                pattern_index: p1,
                voice: v1,
                step: s1,
            },
            StudioIntent::ToggleDrumStep {
                track_id: t2,
                pattern_index: p2,
                voice: v2,
                step: s2,
            },
        )
        | (
            StudioIntent::SetDrumStepVelocity {
                track_id: t1,
                pattern_index: p1,
                voice: v1,
                step: s1,
                ..
            },
            StudioIntent::SetDrumStepVelocity {
                track_id: t2,
                pattern_index: p2,
                voice: v2,
                step: s2,
                ..
            },
        ) => {
            if t1 == t2 && p1 == p2 && v1 == v2 && s1 == s2 {
                Some(format!("drum_step:{}:{}:{}:{}", t1.0, p1, v1, s1))
            } else {
                None
            }
        }

        // Global Transport conflicts
        (StudioIntent::SetTempoBpm { .. }, StudioIntent::SetTempoBpm { .. }) => {
            Some(String::from("transport_bpm"))
        }
        (StudioIntent::SetTimeSignature { .. }, StudioIntent::SetTimeSignature { .. }) => {
            Some(String::from("transport_time_sig"))
        }
        (StudioIntent::SetLoopRegion { .. }, StudioIntent::SetLoopRegion { .. }) => {
            Some(String::from("transport_loop_region"))
        }

        // Section conflicts
        (
            StudioIntent::ResizeSection { section_id: s1, .. },
            StudioIntent::ResizeSection { section_id: s2, .. },
        )
        | (
            StudioIntent::RenameSection { section_id: s1, .. },
            StudioIntent::RenameSection { section_id: s2, .. },
        ) => {
            if s1 == s2 {
                Some(format!("section:{}", s1.0))
            } else {
                None
            }
        }

        // Note conflicts
        (
            StudioIntent::AddNote {
                track_id: t1,
                clip_id: c1,
                note_id: Some(n1),
                ..
            },
            StudioIntent::AddNote {
                track_id: t2,
                clip_id: c2,
                note_id: Some(n2),
                ..
            },
        ) => {
            if t1 == t2 && c1 == c2 && n1 == n2 {
                Some(format!("note:{}:{}:{}", t1.0, c1.0, n1.0))
            } else {
                None
            }
        }

        _ => None,
    }
}

/// Helper returning true if the given intent accesses or modifies a track with `track_id`.
#[must_use]
pub fn intent_touches_track(intent: &StudioIntent, track_id: TrackId) -> bool {
    match intent {
        StudioIntent::MoveClip {
            track_id: t,
            target_track_id,
            ..
        } => *t == track_id || *target_track_id == Some(track_id),
        StudioIntent::TrimClipStart { track_id: t, .. }
        | StudioIntent::TrimClipEnd { track_id: t, .. }
        | StudioIntent::SlipClipContent { track_id: t, .. }
        | StudioIntent::SplitClip { track_id: t, .. }
        | StudioIntent::DuplicateClip { track_id: t, .. }
        | StudioIntent::PasteClips {
            target_track_id: t, ..
        }
        | StudioIntent::DeleteClips { track_id: t, .. }
        | StudioIntent::SetClipGainDb { track_id: t, .. }
        | StudioIntent::SetClipFade { track_id: t, .. }
        | StudioIntent::ToggleClipMute { track_id: t, .. }
        | StudioIntent::RenameClip { track_id: t, .. }
        | StudioIntent::SetClipColor { track_id: t, .. }
        | StudioIntent::DeleteTrack { track_id: t }
        | StudioIntent::RenameTrack { track_id: t, .. }
        | StudioIntent::ReorderTrack { track_id: t, .. }
        | StudioIntent::SetTrackColor { track_id: t, .. }
        | StudioIntent::SetTrackVolumeDb { track_id: t, .. }
        | StudioIntent::SetTrackPan { track_id: t, .. }
        | StudioIntent::ToggleTrackMute { track_id: t }
        | StudioIntent::ToggleTrackSolo { track_id: t }
        | StudioIntent::ToggleTrackArm { track_id: t }
        | StudioIntent::SetTrackSendLevel { track_id: t, .. }
        | StudioIntent::InsertDevice { track_id: t, .. }
        | StudioIntent::RemoveDevice { track_id: t, .. }
        | StudioIntent::ReorderDevice { track_id: t, .. }
        | StudioIntent::ToggleDeviceBypass { track_id: t, .. }
        | StudioIntent::SetDeviceParam { track_id: t, .. }
        | StudioIntent::ResetDeviceParam { track_id: t, .. }
        | StudioIntent::AddModulator { track_id: t, .. }
        | StudioIntent::SetModulationDepth { track_id: t, .. }
        | StudioIntent::RemoveModulator { track_id: t, .. }
        | StudioIntent::UpsertAutomationPoint { track_id: t, .. }
        | StudioIntent::MoveAutomationPoint { track_id: t, .. }
        | StudioIntent::DeleteAutomationPoint { track_id: t, .. }
        | StudioIntent::SetAutomationCurve { track_id: t, .. }
        | StudioIntent::ToggleDrumStep { track_id: t, .. }
        | StudioIntent::SetDrumStepVelocity { track_id: t, .. }
        | StudioIntent::SetDrumEuclid { track_id: t, .. }
        | StudioIntent::AddNote { track_id: t, .. }
        | StudioIntent::MoveNotes { track_id: t, .. }
        | StudioIntent::ResizeNotes { track_id: t, .. }
        | StudioIntent::DeleteNotes { track_id: t, .. }
        | StudioIntent::SetNoteVelocity { track_id: t, .. }
        | StudioIntent::SetNoteExpression { track_id: t, .. }
        | StudioIntent::QuantizeNotes { track_id: t, .. }
        | StudioIntent::LaunchClipSlot { track_id: t, .. }
        | StudioIntent::StopClipTrack { track_id: t }
        | StudioIntent::ReturnToArrangement {
            track_id: Some(t), ..
        } => *t == track_id,
        _ => false,
    }
}
