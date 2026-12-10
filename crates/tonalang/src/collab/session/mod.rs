//! Active server-side collaborative session state, subscriber registry, and hash/digest helpers.

mod workspace_sync;

use std::sync::mpsc;

use workspace_sync::normalize_collab_workspace_path;
pub use workspace_sync::{
    compute_sha256_hex, current_unix_ms, generate_session_hash, normalize_session_hash,
};

use super::{
    ChatMessage, CollabServerEvent, CollabSessionSummary, CollabSessionView, CommentThread,
    EphemeralPresenceChannel, MultiFileRevisionDag, PeerPresence, SessionRevisionEntry,
    SessionSnapshotRecord, SessionTransportSyncState, compute_tree_sha256, default_relative_path,
};
use crate::{
    compile,
    lens::{TonaDocumentLens, extract_document_lens},
    runtime::AudioRuntime,
};

/// Default audio sample rate for server-side session `AudioRuntime` instances.
pub(super) const SERVER_AUDIO_SAMPLE_RATE: f32 = 44_100.0;

/// Number of audio frames rendered per telemetry tick (`~11.6 ms` at `44.1 kHz`).
pub(super) const TELEMETRY_BLOCK_FRAMES: usize = 512;

/// Initial sequence counter value for newly minted collaborative subscriber identifiers.
const INITIAL_SUBSCRIBER_ID: u64 = 1;

/// Maximum queued outbound [`CollabServerEvent`] frames per subscriber channel before shedding.
pub const MAX_SUBSCRIBER_EVENT_QUEUE: usize = 512;

/// Hard upper bound on concurrent in-memory collaborative sessions (`256`).
pub const MAX_ACTIVE_COLLAB_SESSIONS: usize = 256;

/// Unique numeric identifier for an active WebSocket event broadcast subscriber.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct SubscriberId(pub u64);

impl core::fmt::Display for SubscriberId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", self.0)
    }
}

pub(super) struct SubscriberEntry {
    pub(super) id: SubscriberId,
    pub(super) peer_id: Option<String>,
    pub(super) tx: mpsc::SyncSender<CollabServerEvent>,
}

#[derive(Default)]
pub(super) struct SessionSubscribers {
    entries: Vec<SubscriberEntry>,
    next_id: u64,
}

impl SessionSubscribers {
    pub(super) const fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_id: INITIAL_SUBSCRIBER_ID,
        }
    }

    pub(super) const fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) const fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn push(&mut self, tx: mpsc::SyncSender<CollabServerEvent>) {
        let _sub_id = self.push_with_id(tx);
    }

    pub(super) fn push_with_id(&mut self, tx: mpsc::SyncSender<CollabServerEvent>) -> SubscriberId {
        let id = SubscriberId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.entries.push(SubscriberEntry {
            id,
            peer_id: None,
            tx,
        });
        id
    }

    pub(super) fn set_peer_id(&mut self, id: SubscriberId, peer_id: &str) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.peer_id = Some(String::from(peer_id));
        }
    }

    pub(super) fn remove_returning_peer(&mut self, id: SubscriberId) -> Option<String> {
        let pos = self.entries.iter().position(|e| e.id == id)?;
        self.entries.remove(pos).peer_id
    }

    pub(super) fn has_peer(&self, peer_id: &str) -> bool {
        self.entries
            .iter()
            .any(|e| e.peer_id.as_deref() == Some(peer_id))
    }

    pub(super) fn retain<F: FnMut(&SubscriberEntry) -> bool>(&mut self, f: F) {
        self.entries.retain(f);
    }
}

/// Active server-side collaborative session holding multi-file `RevisionDag`, comment pins, and live `AudioRuntime`.
pub struct ActiveCollabSession {
    pub session_hash: String,
    pub title: String,
    pub revision: u64,
    pub sha256_hex: String,
    pub source: String,
    pub files: alloc::collections::BTreeMap<String, String>,
    pub sample_cas_refs: alloc::collections::BTreeMap<String, String>,
    pub track_locks: alloc::collections::BTreeMap<String, String>,
    pub peer_roles: alloc::collections::BTreeMap<String, super::SessionRole>,
    pub agent_room_policy: crate::agent_tools::SharedRoomAgentPolicy,
    pub lens: TonaDocumentLens,
    pub peers: Vec<PeerPresence>,
    pub presence_channel: EphemeralPresenceChannel,
    pub transport_sync: SessionTransportSyncState,
    pub history: Vec<SessionRevisionEntry>,
    pub revision_dag: MultiFileRevisionDag,
    pub jj_repo: crate::workspace::TonaJjRepo,
    pub comment_threads: alloc::collections::BTreeMap<String, CommentThread>,
    pub chat_messages: Vec<ChatMessage>,
    pub runtime: AudioRuntime,
    pub last_left: Vec<f32>,
    pub last_right: Vec<f32>,
    pub updated_at_unix_ms: u64,
    pub(super) subscribers: SessionSubscribers,
}

/// Canonical type alias for an active collaborative session (`Track T.2` / `Track U.1`).
pub type CollabSession = ActiveCollabSession;

impl core::fmt::Debug for ActiveCollabSession {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CollabSession")
            .field("session_hash", &self.session_hash)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

impl ActiveCollabSession {
    pub(super) fn new(session_hash: String, title: String, source: String) -> Self {
        Self::new_with_files(
            session_hash,
            title,
            source,
            alloc::collections::BTreeMap::new(),
        )
    }

    pub(super) fn new_with_files(
        session_hash: String,
        title: String,
        main_source: String,
        mut init_files: alloc::collections::BTreeMap<String, String>,
    ) -> Self {
        let now_ms = current_unix_ms();
        init_files.insert(String::from("main.tona"), main_source.clone());
        let source = if init_files.len() > 1 {
            super::span_ot_dag::recompose_workspace_source_from_files(&init_files, &main_source)
        } else {
            main_source
        };
        let sha256_hex = compute_sha256_hex(&source);
        let lens = extract_document_lens(&source);
        let mut runtime = AudioRuntime::new(SERVER_AUDIO_SAMPLE_RATE);
        if let Some(graph) = compile(&source).graph {
            runtime.load_graph(graph, false);
        }
        let (last_left, last_right) = runtime.render_live_block(TELEMETRY_BLOCK_FRAMES);
        let jj_repo = crate::workspace::TonaJjRepo::new(
            String::from("system"),
            String::from("Collab Server"),
            init_files.clone(),
            alloc::collections::BTreeMap::new(),
            now_ms,
        );
        let main_snap = init_files
            .get("main.tona")
            .cloned()
            .unwrap_or_else(|| source.clone());
        let initial_entry = SessionRevisionEntry {
            revision: 1,
            sha256_hex: sha256_hex.clone(),
            author_peer_id: "system".to_string(),
            timestamp_unix_ms: now_ms,
            description: "Initial session state".to_string(),
            relative_path: default_relative_path(),
            edit_start_byte: 0,
            edit_end_byte: 0,
            replacement_len: main_snap.len(),
            source_snapshot: main_snap,
            jj_change_id: jj_repo.wc_change_id.0.clone(),
            jj_commit_id: jj_repo.wc_commit_id.0.clone(),
            jj_unified_diff: String::new(),
        };
        Self {
            session_hash,
            title,
            revision: 1,
            sha256_hex,
            source,
            files: init_files.clone(),
            sample_cas_refs: alloc::collections::BTreeMap::new(),
            track_locks: alloc::collections::BTreeMap::new(),
            peer_roles: alloc::collections::BTreeMap::new(),
            agent_room_policy: crate::agent_tools::SharedRoomAgentPolicy::Everyone,
            lens,
            peers: Vec::new(),
            presence_channel: EphemeralPresenceChannel::new(),
            transport_sync: SessionTransportSyncState::default(),
            history: vec![initial_entry],
            revision_dag: MultiFileRevisionDag::new(init_files),
            jj_repo,
            comment_threads: alloc::collections::BTreeMap::new(),
            chat_messages: Vec::new(),
            runtime,
            last_left,
            last_right,
            updated_at_unix_ms: now_ms,
            subscribers: SessionSubscribers::new(),
        }
    }

    pub(super) fn from_record(record: SessionSnapshotRecord) -> Self {
        let init_files = record.files();
        let lens = extract_document_lens(&record.source);
        let mut runtime = AudioRuntime::new(SERVER_AUDIO_SAMPLE_RATE);
        if let Some(graph) = compile(&record.source).graph {
            runtime.load_graph(graph, false);
        }
        let (last_left, last_right) = runtime.render_live_block(TELEMETRY_BLOCK_FRAMES);
        let jj_repo = crate::workspace::TonaJjRepo::new(
            String::from("system"),
            String::from("Collab Server"),
            init_files.clone(),
            record.sample_cas_refs.clone(),
            record.updated_at_unix_ms,
        );
        let mut revision_dag = record
            .revision_dag
            .unwrap_or_else(|| MultiFileRevisionDag::new(init_files.clone()));
        revision_dag.prune_to_max_nodes(super::MAX_REVISION_HISTORY);
        Self {
            session_hash: record.session_hash,
            title: record.title,
            revision: record.revision.max(1),
            sha256_hex: record.sha256_hex,
            source: record.source,
            files: init_files,
            sample_cas_refs: record.sample_cas_refs,
            track_locks: record.track_locks,
            peer_roles: record.peer_roles,
            agent_room_policy: record.agent_room_policy,
            lens,
            peers: Vec::new(),
            presence_channel: EphemeralPresenceChannel::new(),
            transport_sync: SessionTransportSyncState::default(),
            history: record.history,
            revision_dag,
            jj_repo,
            comment_threads: record.comment_threads,
            chat_messages: record.chat_messages,
            runtime,
            last_left,
            last_right,
            updated_at_unix_ms: record.updated_at_unix_ms,
            subscribers: SessionSubscribers::new(),
        }
    }

    /// Returns the number of currently registered subscriber channels on this session.
    #[must_use]
    pub const fn active_subscriber_count(&self) -> usize {
        self.subscribers.len()
    }

    pub(super) fn to_snapshot_record(&self) -> SessionSnapshotRecord {
        let mut dag = self.revision_dag.clone();
        if let Some(head) = dag.nodes.get_mut(&dag.head_rev_id) {
            head.files_snapshot.clone_from(&self.files);
            head.tree_hash = compute_tree_sha256(&head.files_snapshot);
        }
        dag.prune_to_max_nodes(super::MAX_REVISION_HISTORY);
        SessionSnapshotRecord {
            session_hash: self.session_hash.clone(),
            title: self.title.clone(),
            revision: self.revision,
            sha256_hex: self.sha256_hex.clone(),
            source: self.source.clone(),
            updated_at_unix_ms: self.updated_at_unix_ms,
            history: self.history.clone(),
            comment_threads: self.comment_threads.clone(),
            chat_messages: self.chat_messages.clone(),
            revision_dag: Some(dag),
            sample_cas_refs: self.sample_cas_refs.clone(),
            track_locks: self.track_locks.clone(),
            peer_roles: self.peer_roles.clone(),
            agent_room_policy: self.agent_room_policy,
        }
    }

    pub(super) fn to_summary(&self) -> CollabSessionSummary {
        CollabSessionSummary {
            session_hash: self.session_hash.clone(),
            share_url_fragment: format!("#s={}", self.session_hash),
            title: self.title.clone(),
            revision: self.revision,
            sha256_hex: self.sha256_hex.clone(),
            peer_count: self.peers.len(),
            updated_at_unix_ms: self.updated_at_unix_ms,
        }
    }

    pub(super) fn to_view(&self) -> CollabSessionView {
        let telemetry = self
            .runtime
            .capture_telemetry_frame(&self.last_left, &self.last_right);
        CollabSessionView {
            session_hash: self.session_hash.clone(),
            share_url_fragment: format!("#s={}", self.session_hash),
            title: self.title.clone(),
            revision: self.revision,
            sha256_hex: self.sha256_hex.clone(),
            source: self.source.clone(),
            files: self.files.clone(),
            sample_cas_refs: self.sample_cas_refs.clone(),
            lens: self.lens.clone(),
            peers: self.peers.clone(),
            history: self.history.clone(),
            comment_threads: self.comment_threads.values().cloned().collect(),
            chat_messages: self.chat_messages.clone(),
            telemetry,
        }
    }

    pub(super) fn broadcast(&mut self, event: &CollabServerEvent) {
        let session_hash = self.session_hash.clone();
        let mut disconnected_peers: Vec<String> = Vec::new();
        self.subscribers
            .retain(|entry| match entry.tx.try_send(event.clone()) {
                Ok(()) => true,
                Err(mpsc::TrySendError::Full(_)) => {
                    tracing::warn!(
                        session_hash = %session_hash,
                        subscriber_id = %entry.id,
                        queue_capacity = MAX_SUBSCRIBER_EVENT_QUEUE,
                        "Dropping CollabServerEvent for slow subscriber because bounded queue is full"
                    );
                    true
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    tracing::debug!(
                        session_hash = %session_hash,
                        subscriber_id = %entry.id,
                        "Pruning disconnected collaborative session subscriber"
                    );
                    if let Some(ref pid) = entry.peer_id {
                        disconnected_peers.push(pid.clone());
                    }
                    false
                }
            });
        for dead_peer in disconnected_peers {
            if !self.subscribers.has_peer(&dead_peer) {
                self.peers.retain(|p| p.peer_id != dead_peer);
                let _removed_frame = self.presence_channel.remove_peer(&dead_peer);
            }
        }
    }
}

/// Typed error returned by collaborative session creation and capacity enforcement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollabSessionError {
    /// Concurrent active in-memory collaborative session limit reached (`HTTP 503`).
    SessionLimitExceeded {
        /// Configured upper bound on concurrent in-memory sessions.
        max_sessions: usize,
    },
    /// Underlying persistence or state error.
    Storage(String),
}

impl core::fmt::Display for CollabSessionError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::SessionLimitExceeded { max_sessions } => write!(
                f,
                "Active collaborative session limit exceeded (max {max_sessions})"
            ),
            Self::Storage(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for CollabSessionError {}

pub(super) fn append_dag_node_and_trim_history(
    session: &mut ActiveCollabSession,
    next_rev: u64,
    applied_edit: super::MultiFileSurgicalEdit,
    rev_entry: SessionRevisionEntry,
) {
    let tree_hash = compute_tree_sha256(&session.files);
    let parent_rev = Some(session.revision_dag.head_rev_id);
    session.revision_dag.nodes.insert(
        next_rev,
        super::RevisionDagNode {
            rev_id: next_rev,
            parent_rev_id: parent_rev,
            branch_name: session.revision_dag.active_branch.clone(),
            files_snapshot: session.files.clone(),
            tree_hash,
            applied_edit: Some(applied_edit),
        },
    );
    session.revision_dag.head_rev_id = next_rev;
    session.revision_dag.advance_next_rev_id_past(next_rev);
    session
        .revision_dag
        .prune_to_max_nodes(super::MAX_REVISION_HISTORY);
    session.history.push(rev_entry);
    if session.history.len() > super::MAX_REVISION_HISTORY {
        session
            .history
            .drain(0..(session.history.len() - super::MAX_REVISION_HISTORY));
    }
}

/// Returns `true` when `rel_path` is a synthetic `<stem>`, `tracks/<stem>`, or
/// `tracks/<stem>.tona`/`.vs` projection whose instrument `<stem>` is already declared
/// inline inside `main_source` without an explicit `use`.
pub fn is_redundant_inline_track_projection(main_source: &str, rel_path: &str) -> bool {
    let norm = rel_path.trim().replace('\\', "/");
    let mut file_name = norm.as_str();
    while let Some(rest) = file_name.strip_prefix("tracks/") {
        file_name = rest;
    }
    if file_name.is_empty() || file_name.contains('/') {
        return false;
    }
    let stem = file_name
        .strip_suffix(".tona")
        .or_else(|| file_name.strip_suffix(".vs"))
        .unwrap_or(file_name);
    if stem.is_empty()
        || stem == "main"
        || !stem
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return false;
    }
    for candidate in [
        format!("tracks/{stem}.tona"),
        format!("tracks/{stem}.vs"),
        format!("{stem}.tona"),
        format!("{stem}.vs"),
    ] {
        let use_double = format!("use \"{candidate}\"");
        let use_single = format!("use '{candidate}'");
        if main_source.contains(&use_double) || main_source.contains(&use_single) {
            return false;
        }
    }
    main_source.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.strip_prefix(stem).is_some_and(|after_ident| {
            let rest = after_ident.trim_start();
            rest.starts_with('=') && !rest.starts_with("==")
        })
    })
}

pub(super) fn recompose_session_source_from_files(
    session: &mut ActiveCollabSession,
    fallback_main: &str,
    fallback_sha: &str,
) {
    if session.files.len() > 1 {
        let cur_main = session
            .files
            .get("main.tona")
            .cloned()
            .unwrap_or_else(|| fallback_main.to_string());
        let track_files: std::collections::BTreeMap<String, String> = session
            .files
            .iter()
            .filter(|(k, _)| {
                k.as_str() != "main.tona" && !is_redundant_inline_track_projection(&cur_main, k)
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if track_files.is_empty() {
            session.sha256_hex = compute_sha256_hex(&cur_main);
            session.source = cur_main;
            return;
        }
        let ws = crate::workspace::TonaWorkspace::from_bare_sources(cur_main, track_files);
        let lane_ws = crate::workspace::lanes::LaneWorkspace::from_tona_workspace(&ws);
        let recomposed = crate::workspace::lanes::join_lane_files(&lane_ws);
        session.sha256_hex = compute_sha256_hex(&recomposed);
        session.source = recomposed;
    } else {
        session.source = fallback_main.to_string();
        session.sha256_hex = fallback_sha.to_string();
    }
}

impl super::CollabSessionManager {
    /// Creates a `CollabSessionManager` with a strict hard limit of `max_active_sessions`
    /// concurrent sessions (returning [`CollabSessionError::SessionLimitExceeded`] when full).
    #[must_use]
    pub fn with_max_active_sessions(
        storage: super::SessionStorageBackend,
        max_active_sessions: usize,
    ) -> Self {
        let cap = max_active_sessions.max(1);
        let mut mgr = Self::with_max_resident_sessions(storage, cap);
        mgr.max_active_sessions = cap;
        mgr.strict_hard_session_limit = true;
        mgr
    }

    /// Strictly read-only session lookup returning `Ok(None)` when `session_hash` does not exist.
    ///
    /// Never creates in-memory sessions, actors, or WAL files for unknown hashes.
    ///
    /// # Errors
    /// Returns an error string if persisted snapshot/WAL loading fails.
    pub fn get_session(&self, session_hash: &str) -> Result<Option<CollabSessionView>, String> {
        let norm_hash = normalize_session_hash(session_hash);
        if let Some(existing) = super::lock_unpoisoned(&self.sessions).get(&norm_hash) {
            self.touch_lru(&norm_hash);
            return Ok(Some(existing.to_view()));
        }
        let Some(rec) = self.storage.load_session(&norm_hash)? else {
            return Ok(None);
        };
        Ok(Some(ActiveCollabSession::from_record(rec).to_view()))
    }

    /// Returns `true` when `session_hash` already exists in memory or in durable storage.
    ///
    /// # Errors
    /// Returns an error string if checking durable storage fails.
    pub fn session_exists(&self, session_hash: &str) -> Result<bool, String> {
        let norm_hash = normalize_session_hash(session_hash);
        if super::lock_unpoisoned(&self.sessions).contains_key(&norm_hash) {
            return Ok(true);
        }
        Ok(self.storage.load_session(&norm_hash)?.is_some())
    }

    /// Queries a peer's explicitly registered [`super::SessionRole`] without creating new sessions or actors.
    #[must_use]
    pub fn peer_session_role_if_exists(
        &self,
        session_hash: &str,
        peer_id: &str,
    ) -> Option<super::SessionRole> {
        let norm_hash = normalize_session_hash(session_hash);
        let norm_peer = super::normalize_peer_handle(peer_id);
        if norm_peer.is_empty() {
            return None;
        }
        if let Some(actor_arc) = self.get_actor(&norm_hash) {
            let actor = super::lock_unpoisoned(&actor_arc);
            return actor
                .peer_roles()
                .get(&norm_peer)
                .or_else(|| actor.peer_roles().get(peer_id))
                .copied();
        }
        if let Some(session) = super::lock_unpoisoned(&self.sessions).get(&norm_hash) {
            return session
                .peer_roles
                .get(&norm_peer)
                .or_else(|| session.peer_roles.get(peer_id))
                .copied();
        }
        match self.storage.load_session(&norm_hash) {
            Ok(Some(rec)) => rec
                .peer_roles
                .get(&norm_peer)
                .or_else(|| rec.peer_roles.get(peer_id))
                .copied(),
            Ok(None) => None,
            Err(err) => {
                tracing::warn!(
                    session_hash = %norm_hash,
                    error = %err,
                    "Failed loading persisted peer_roles"
                );
                None
            }
        }
    }

    /// Returns `true` when `session_hash` already exists with at least one registered peer role,
    /// active peer presence, or active WebSocket subscriber (read-only; never creates a session).
    #[must_use]
    pub fn session_has_registered_peers_or_roles(&self, session_hash: &str) -> bool {
        let norm_hash = normalize_session_hash(session_hash);
        if let Some(actor_arc) = self.get_actor(&norm_hash)
            && !super::lock_unpoisoned(&actor_arc).peer_roles().is_empty()
        {
            return true;
        }
        if let Some(session) = super::lock_unpoisoned(&self.sessions).get(&norm_hash)
            && (!session.peer_roles.is_empty()
                || !session.peers.is_empty()
                || session.active_subscriber_count() > 0)
        {
            return true;
        }
        match self.storage.load_session(&norm_hash) {
            Ok(Some(rec)) => !rec.peer_roles.is_empty(),
            Ok(None) => false,
            Err(err) => {
                tracing::warn!(
                    session_hash = %norm_hash,
                    error = %err,
                    "Failed inspecting persisted peer_roles for session_has_registered_peers_or_roles"
                );
                false
            }
        }
    }

    pub(super) fn reserve_new_session_slot(
        &self,
        guard: &mut std::collections::HashMap<String, ActiveCollabSession>,
    ) -> Result<(), CollabSessionError> {
        if !self.strict_hard_session_limit {
            self.try_evict_sessions_to_cap(guard)?;
        }
        if guard.len() >= self.max_active_sessions {
            return Err(CollabSessionError::SessionLimitExceeded {
                max_sessions: self.max_active_sessions,
            });
        }
        self.try_evict_sessions_to_cap(guard)
    }

    /// Records a `(logical_path -> sha256_hex)` sample CAS entry on `session_hash` and persists atomically (`P0-2`).
    ///
    /// # Errors
    /// Returns an error string if the session cannot be loaded or disk persistence fails.
    pub fn record_sample_cas_ref(
        &self,
        session_hash: &str,
        logical_path: &str,
        sha256_hex: &str,
    ) -> Result<(), String> {
        let clean_path = logical_path.trim();
        let clean_sha = sha256_hex.trim().to_ascii_lowercase();
        if clean_path.is_empty() || clean_sha.len() != 64 {
            return Err(String::from(
                "Invalid sample CAS reference (requires non-empty path and 64-hex SHA-256)",
            ));
        }
        let norm_hash = normalize_session_hash(session_hash);
        let _view = self.create_or_get_session(Some(&norm_hash), None, None)?;
        let record = self.with_session_mut(&norm_hash, |session| {
            session
                .sample_cas_refs
                .insert(String::from(clean_path), clean_sha);
            session.updated_at_unix_ms = current_unix_ms().max(session.updated_at_unix_ms);
            Ok(session.to_snapshot_record())
        })?;
        self.storage.save_session_atomic(&record)?;
        Ok(())
    }

    /// Returns `true` if `session_hash` references `sha256_hex` in its persisted `sample_cas_refs` manifest.
    ///
    /// # Errors
    /// Returns an error string if reading session state from storage fails.
    pub fn session_has_sample_cas_sha(
        &self,
        session_hash: &str,
        sha256_hex: &str,
    ) -> Result<bool, String> {
        let Some(view) = self.get_session(session_hash)? else {
            return Ok(false);
        };
        Ok(view
            .sample_cas_refs
            .values()
            .any(|v| v.eq_ignore_ascii_case(sha256_hex)))
    }

    /// Configures the room-level AI Co-Producer policy (`"everyone"` / `"owner_only"` / `"disabled"`) for `session_hash` (`P0-8`).
    ///
    /// # Errors
    /// Returns an error string if the session cannot be created, accessed, or persisted.
    pub fn set_session_agent_room_policy(
        &self,
        session_hash: &str,
        policy: crate::agent_tools::SharedRoomAgentPolicy,
    ) -> Result<(), String> {
        let norm_hash = normalize_session_hash(session_hash);
        let _view = self.create_or_get_session(Some(&norm_hash), None, None)?;
        let record = self.with_session_mut(&norm_hash, |session| {
            session.agent_room_policy = policy;
            session.updated_at_unix_ms = current_unix_ms().max(session.updated_at_unix_ms);
            Ok(session.to_snapshot_record())
        })?;
        if let Some(actor_arc) = self.get_actor(&norm_hash) {
            super::lock_unpoisoned(&actor_arc).set_agent_room_policy(policy);
        }
        self.storage.save_session_atomic(&record)?;
        Ok(())
    }

    /// Returns the configured [`crate::agent_tools::SharedRoomAgentPolicy`] for `session_hash`.
    #[must_use]
    pub fn session_agent_room_policy(
        &self,
        session_hash: &str,
    ) -> crate::agent_tools::SharedRoomAgentPolicy {
        let norm_hash = normalize_session_hash(session_hash);
        match self.with_session(&norm_hash, |s| s.agent_room_policy) {
            Ok(policy) => policy,
            Err(err) => {
                tracing::debug!(
                    session_hash = %norm_hash,
                    error = %err,
                    "Defaulting agent_room_policy to Everyone for uninitialized session"
                );
                crate::agent_tools::SharedRoomAgentPolicy::Everyone
            }
        }
    }

    /// Returns `true` when `session_hash` is a shared collaborative room (multiple peers, multiple
    /// active subscribers, multiple registered peer roles, or an explicit shared-room policy) (`P0-8`).
    #[must_use]
    pub fn is_shared_collab_room(&self, session_hash: &str) -> bool {
        let norm_hash = normalize_session_hash(session_hash);
        let actor_multi_peer = self
            .get_actor(&norm_hash)
            .is_some_and(|actor_arc| super::lock_unpoisoned(&actor_arc).peer_roles().len() > 1);
        if actor_multi_peer {
            return true;
        }
        match self.with_session(&norm_hash, |s| {
            s.peers.len() > 1
                || s.active_subscriber_count() > 1
                || s.agent_room_policy != crate::agent_tools::SharedRoomAgentPolicy::Everyone
        }) {
            Ok(shared) => shared,
            Err(err) => {
                tracing::debug!(
                    session_hash = %norm_hash,
                    error = %err,
                    "Treating uninitialized session as solo for is_shared_collab_room"
                );
                false
            }
        }
    }

    /// Typed variant of [`Self::create_or_get_session`] returning [`CollabSessionError::SessionLimitExceeded`]
    /// when concurrent in-memory sessions reach [`Self::max_active_sessions`].
    ///
    /// # Errors
    /// Returns [`CollabSessionError::SessionLimitExceeded`] when the session table is full or
    /// [`CollabSessionError::Storage`] when persistence fails.
    pub fn try_create_or_get_session(
        &self,
        requested_hash: Option<&str>,
        title: Option<&str>,
        initial_source: Option<&str>,
    ) -> Result<CollabSessionView, CollabSessionError> {
        self.try_create_or_get_session_with_files(requested_hash, title, initial_source, None)
    }

    /// Creates a collaborative session (or returns an existing one) seeded with optional initial
    /// `initial_source` and multi-file `initial_files` (`M41.13`).
    ///
    /// # Errors
    /// Returns [`CollabSessionError::SessionLimitExceeded`] when the session table is full or
    /// [`CollabSessionError::Storage`] when persistence or file-path validation fails.
    pub fn try_create_or_get_session_with_files(
        &self,
        requested_hash: Option<&str>,
        title: Option<&str>,
        initial_source: Option<&str>,
        initial_files: Option<&std::collections::BTreeMap<String, String>>,
    ) -> Result<CollabSessionView, CollabSessionError> {
        let mut norm_files = std::collections::BTreeMap::new();
        if let Some(raw_map) = initial_files {
            for (raw_path, content) in raw_map {
                let clean = raw_path.trim();
                if clean.is_empty()
                    || clean.starts_with('/')
                    || clean.contains('\\')
                    || clean.contains('\0')
                    || clean.split('/').any(|seg| seg == "..")
                {
                    return Err(CollabSessionError::Storage(format!(
                        "Invalid workspace file path '{raw_path}'"
                    )));
                }
                norm_files.insert(normalize_collab_workspace_path(clean), content.clone());
            }
        }
        let non_empty_src = initial_source.filter(|s| !s.trim().is_empty());
        let non_empty_files_main = norm_files
            .get("main.tona")
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty());
        let has_explicit_seed =
            non_empty_src.is_some() || norm_files.values().any(|v| !v.trim().is_empty());
        let source_str = non_empty_src
            .or(non_empty_files_main)
            .unwrap_or(super::DEFAULT_INITIAL_SCRIPT)
            .to_string();
        norm_files.retain(|path, _| {
            path == "main.tona" || !is_redundant_inline_track_projection(&source_str, path)
        });
        if has_explicit_seed || !norm_files.is_empty() {
            norm_files.insert(String::from("main.tona"), source_str.clone());
        }
        let title_str = super::resolve_session_display_title(title, &source_str);
        let incoming_upgrade_title: Option<String> = title
            .map(str::trim)
            .filter(|t| !super::is_placeholder_session_title(t))
            .map(String::from)
            .or_else(|| {
                has_explicit_seed
                    .then(|| super::extract_song_title_from_source(&source_str))
                    .flatten()
            });
        let hash = requested_hash.map_or_else(
            || generate_session_hash(&title_str, &source_str),
            normalize_session_hash,
        );
        let existing_probe = super::lock_unpoisoned(&self.sessions)
            .get_mut(&hash)
            .map(|s| {
                let is_untouched_default = s.revision == 1
                    && s.history.len() == 1
                    && s.history[0].author_peer_id == "system"
                    && s.source == super::DEFAULT_INITIAL_SCRIPT
                    && s.files.len() <= 1
                    && s.peers.len() <= 1
                    && s.subscribers.len() <= 1;
                let mut upgraded_record = None;
                if super::is_placeholder_session_title(&s.title)
                    && let Some(ref upgrade_title) = incoming_upgrade_title
                {
                    s.title.clone_from(upgrade_title);
                    upgraded_record = Some(s.to_snapshot_record());
                }
                (s.to_view(), is_untouched_default, upgraded_record)
            });
        if let Some((existing_view, is_untouched_default, upgraded_record)) = existing_probe {
            if let Some(rec) = upgraded_record
                && let Err(err) = self.storage.save_session_atomic(&rec)
            {
                tracing::warn!("Failed to persist upgraded session title for '{hash}': {err}");
            }
            if is_untouched_default && has_explicit_seed {
                self.try_sync_authoritative_workspace_files(
                    &hash,
                    &source_str,
                    &norm_files,
                    "Seed initial workspace",
                )
                .map_err(|e| CollabSessionError::Storage(e.to_string()))?;
                self.touch_lru(&hash);
                return self
                    .with_session(&hash, ActiveCollabSession::to_view)
                    .map_err(CollabSessionError::Storage);
            }
            self.touch_lru(&hash);
            return Ok(existing_view);
        }
        if let Some(rec) = self
            .storage
            .load_session(&hash)
            .map_err(CollabSessionError::Storage)?
        {
            let mut hydrated = ActiveCollabSession::from_record(rec);
            let mut upgraded_record = None;
            if super::is_placeholder_session_title(&hydrated.title)
                && let Some(ref upgrade_title) = incoming_upgrade_title
            {
                hydrated.title.clone_from(upgrade_title);
                upgraded_record = Some(hydrated.to_snapshot_record());
            }
            let view = {
                let mut guard = super::lock_unpoisoned(&self.sessions);
                if let Some(existing) = guard.get(&hash) {
                    existing.to_view()
                } else {
                    self.try_evict_sessions_to_cap(&mut guard)?;
                    let v = hydrated.to_view();
                    guard.insert(hash.clone(), hydrated);
                    v
                }
            };
            if let Some(snap) = upgraded_record
                && let Err(err) = self.storage.save_session_atomic(&snap)
            {
                tracing::warn!("Failed to persist hydrated session title for '{hash}': {err}");
            }
            self.touch_lru(&hash);
            return Ok(view);
        }
        let session =
            ActiveCollabSession::new_with_files(hash.clone(), title_str, source_str, norm_files);
        let first_entry = session.history.first().cloned();
        let multi_file_record = (session.files.len() > 1).then(|| session.to_snapshot_record());
        let view = session.to_view();
        let init_title = session.title.clone();
        let init_history = session.history.clone();
        let init_source = session.source.clone();
        let init_files = session.files.clone();
        let init_rev = session.revision;
        let mut existing_race = None;
        {
            let mut guard = super::lock_unpoisoned(&self.sessions);
            if let Some(existing) = guard.get(&hash) {
                existing_race = Some(existing.to_view());
            } else {
                self.reserve_new_session_slot(&mut guard)?;
                guard.insert(hash.clone(), session);
            }
        }
        if let Some(raced_view) = existing_race {
            self.touch_lru(&hash);
            return Ok(raced_view);
        }
        if let Some(ref entry) = first_entry
            && let Err(err) = self.storage.append_wal_entry(&hash, entry)
        {
            super::lock_unpoisoned(&self.sessions).remove(&hash);
            return Err(CollabSessionError::Storage(err));
        }
        if let Some(ref snap_rec) = multi_file_record
            && let Err(err) = self.storage.save_session_atomic(snap_rec)
        {
            super::lock_unpoisoned(&self.sessions).remove(&hash);
            return Err(CollabSessionError::Storage(err));
        }
        self.touch_lru(&hash);
        let mut evicted_actor_keys = Vec::new();
        {
            let mut actors = super::lock_unpoisoned(&self.actors);
            if !actors.contains_key(&hash) {
                evicted_actor_keys = self.evict_actors_to_cap(&mut actors);
                let mut act = super::SessionActor::with_initial_rev(
                    hash.clone(),
                    init_source,
                    init_rev,
                    Some(self.storage.clone()),
                );
                if init_files.len() > 1 {
                    act.seed_files(init_files, init_rev);
                }
                act.sync_metadata(init_title, init_history);
                actors.insert(hash, std::sync::Arc::new(std::sync::Mutex::new(act)));
            }
        }
        self.prune_unreferenced_lru_keys(&evicted_actor_keys);
        Ok(view)
    }

    /// Subscribes a bounded ([`MAX_SUBSCRIBER_EVENT_QUEUE`]) event channel to `session_hash`,
    /// preserving typed [`CollabSessionError::SessionLimitExceeded`] failures.
    ///
    /// # Errors
    /// Returns [`CollabSessionError`] if session capacity is exhausted or storage fails.
    pub fn try_subscribe_session_with_id(
        &self,
        session_hash: &str,
    ) -> Result<
        (
            SubscriberId,
            CollabSessionView,
            mpsc::Receiver<CollabServerEvent>,
        ),
        CollabSessionError,
    > {
        let norm_hash = normalize_session_hash(session_hash);
        let _view = self.try_create_or_get_session(Some(&norm_hash), None, None)?;
        let (tx, rx) = mpsc::sync_channel(MAX_SUBSCRIBER_EVENT_QUEUE);
        let (sub_id, view) = self
            .with_session_mut(&norm_hash, |session| {
                Ok((session.subscribers.push_with_id(tx), session.to_view()))
            })
            .map_err(CollabSessionError::Storage)?;
        Ok((sub_id, view, rx))
    }

    /// Broadcasts a LAN peer sync [`super::TransportKeyframe`] to every resident collaborative
    /// room that currently has active WebSocket subscribers, returning the number of rooms notified.
    #[must_use]
    pub fn broadcast_lan_transport_keyframe(&self, keyframe: &super::TransportKeyframe) -> usize {
        let mut guard = super::lock_unpoisoned(&self.sessions);
        let mut notified = 0;
        let ev = CollabServerEvent::TransportKeyframeBroadcast {
            keyframe: keyframe.clone(),
        };
        for session in guard.values_mut() {
            if !session.subscribers.is_empty() {
                session.transport_sync.latest_keyframe = Some(keyframe.clone());
                session.broadcast(&ev);
                notified += 1;
            }
        }
        drop(guard);
        notified
    }

    /// Returns the newest peer-initiated [`super::TransportKeyframe`] across all rooms whose
    /// monotonic sequence number is strictly greater than `after_seq`.
    #[must_use]
    pub fn latest_room_transport_keyframe_since(
        &self,
        after_seq: u64,
    ) -> Option<(u64, super::TransportKeyframe)> {
        let guard = super::lock_unpoisoned(&self.latest_room_transport);
        if guard.seq > after_seq {
            guard.keyframe.clone().map(|kf| (guard.seq, kf))
        } else {
            None
        }
    }

    /// Returns the configured upper bound on active concurrent in-memory sessions.
    #[must_use]
    pub const fn max_active_sessions(&self) -> usize {
        self.max_active_sessions
    }
}

#[cfg(test)]
mod inline_projection_tests {
    use std::collections::BTreeMap;

    use super::is_redundant_inline_track_projection;
    use crate::collab::CollabSessionManager;

    #[test]
    fn session_filters_redundant_inline_track_projections_and_keeps_external_stems() {
        let main_src = "\
bpm: 128
kick = Drum(#kick, gain: 0.72)
#intro 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
song { #intro }
";
        assert!(is_redundant_inline_track_projection(
            main_src,
            "tracks/kick.tona"
        ));
        assert!(is_redundant_inline_track_projection(main_src, "kick"));
        assert!(is_redundant_inline_track_projection(
            main_src,
            "tracks/kick"
        ));
        assert!(is_redundant_inline_track_projection(
            main_src,
            "tracks/tracks/kick.tona"
        ));
        assert!(!is_redundant_inline_track_projection(
            main_src,
            "tracks/arp.tona"
        ));
        let explicit_use = format!("use \"tracks/kick.tona\"\n{main_src}");
        assert!(!is_redundant_inline_track_projection(
            &explicit_use,
            "tracks/kick.tona"
        ));

        let tmp = tempfile::tempdir().expect("tempdir");
        let mgr = CollabSessionManager::with_storage(tmp.path()).expect("tempdir manager");
        let mut files = BTreeMap::new();
        files.insert(String::from("main.tona"), String::from(main_src));
        files.insert(
            String::from("kick"),
            String::from("kick = Drum(#kick, gain: 0.72)\n"),
        );
        files.insert(
            String::from("tracks/kick"),
            String::from("kick = Drum(#kick, gain: 0.72)\n"),
        );
        files.insert(
            String::from("tracks/kick.tona"),
            String::from("kick = Drum(#kick, gain: 0.72)\n"),
        );
        files.insert(
            String::from("tracks/arp"),
            String::from("arp = PolySynth(waveform: #saw)\n"),
        );
        let view = mgr
            .try_create_or_get_session_with_files(
                Some("dedupe_inline_test"),
                Some("Starter Groove"),
                Some(main_src),
                Some(&files),
            )
            .expect("seed session");
        assert_eq!(
            view.source.matches("kick = Drum").count(),
            1,
            "Expected kick declared once, got:\n{}",
            view.source
        );
        assert!(
            !view.files.contains_key("tracks/kick.tona"),
            "Synthetic tracks/kick.tona must be filtered out"
        );
        assert!(
            view.files.contains_key("tracks/arp.tona"),
            "External tracks/arp.tona must be preserved"
        );
    }
}
