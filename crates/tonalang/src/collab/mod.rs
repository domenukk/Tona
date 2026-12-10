//! Hash-Addressed Collaborative `Tona` Sessions (`#s=<hash>`), Span-Rebasing OT,
//! Shared Live `AudioRuntime`, Disk/Cloud Persistence, and WebSocket Broadcaster.

mod client_dispatch;
pub mod comments;
pub mod presence;
pub mod rbac_and_offline;
mod role_locks;
mod session;
pub mod span_ot_dag;
pub mod storage;
pub mod types;
pub mod ws;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
};

pub(crate) use self::role_locks::is_updating_or_clearing_role_lock as is_updating_or_clearing_role_lock_source;
use self::session::{
    TELEMETRY_BLOCK_FRAMES, append_dag_node_and_trim_history, recompose_session_source_from_files,
};
pub use self::{
    comments::{
        AgentAuditionProposal, CommentAnchor, CommentMessage, CommentStatus, CommentThread,
        ReviewCommentRequest, TimelinePinRequest, commit_agent_proposal,
        handle_agent_comment_mention,
    },
    presence::{
        ActiveKnobScrub, ActiveTouchState, ClockPing, ClockPong, EphemeralPresenceChannel,
        NTP_CLOCK_WINDOW_SIZE, NtpClockSyncEstimator, PRESENCE_BROADCAST_INTERVAL_MS, PeerFocus,
        PeerPresenceFrame, PeerRole, PeerTransportSyncController, RemoteSliderSlidieState,
        SessionTransportSyncState, TouchTarget, TransportKeyframe, TransportSyncMode,
        TransportSyncState,
    },
    rbac_and_offline::{
        AgentRoomPolicy, CapabilityToken, CollabRole, MAX_OPLOG_ENTRIES, OfflineSyncCoordinator,
        RoleEnforcedCollabGateway, SessionActor, SessionRole, StudioBackendMode,
        authorize_session_op, clamp_ceil_char_boundary, clamp_floor_char_boundary,
        compute_hmac_sha256_hex, format_at_handle, infer_lane_from_relative_path,
        infer_track_id_for_span, infer_track_ids_for_span, is_destructive_ast_deletion,
        normalize_peer_handle,
    },
    role_locks::BridgeFileEditLockCheck,
    session::{
        ActiveCollabSession, CollabSession, CollabSessionError, MAX_ACTIVE_COLLAB_SESSIONS,
        MAX_SUBSCRIBER_EVENT_QUEUE, SubscriberId, compute_sha256_hex, current_unix_ms,
        normalize_session_hash,
    },
    span_ot_dag::{
        CollabClientReplica, MultiFileRevisionDag, MultiFileSurgicalEdit, RevisionDagNode,
        compute_tree_sha256, lower_intent_or_rebase_patch, rebase_patch_against_oplog,
        rebase_span_against_history, rebase_span_for_file_against_history,
    },
    storage::{
        CasStore, CloudStorageConfig, SessionStorageBackend, atomic_write_durable,
        compute_sha256_bytes_hex, resolve_user_tona_data_dir,
    },
    types::{
        ChatMessage, CollabClientMessage, CollabIntentOp, CollabServerEvent, CollabServerMessage,
        CollabSessionSummary, CollabSessionView, DEFAULT_INITIAL_SCRIPT, DEFAULT_SESSION_TITLE,
        MAX_CHAT_MESSAGES, MAX_REVISION_HISTORY, OpLogRecord, PLACEHOLDER_SESSION_TITLES,
        PeerPresence, ProtocolServerEnvelope, SESSION_HASH_HEX_LEN, ServerEnvelope,
        ServerOpCommitted, SessionOpEnvelope, SessionRejectReason, SessionRevisionEntry,
        SessionSnapshotRecord, StudioIntent, SurgicalSpanEditOp, TextSpanPatch, WsClientMessage,
        WsServerMessage, default_relative_path, extract_song_title_from_source,
        is_placeholder_session_title, op_id_from_client_str, resolve_session_display_title,
    },
    ws::{
        CORS_ALLOWED_HEADERS, CORS_ALLOWED_METHODS, CollabServerHandle, CreateSessionRequest,
        HEADER_CONNECTION, HEADER_CONTENT_TYPE, HEADER_CONTENT_TYPE_JSON,
        HEADER_CORS_ALLOW_HEADERS, HEADER_CORS_ALLOW_METHODS, HEADER_CORS_ALLOW_ORIGIN,
        HEADER_CORS_WILDCARD, HEADER_SEC_WEBSOCKET_ACCEPT, HEADER_SEC_WEBSOCKET_KEY,
        HEADER_UPGRADE, HEADER_VALUE_WEBSOCKET, HttpMethod, ROUTE_PREFIX_WS_SESSION,
        STATUS_BAD_REQUEST, STATUS_CONFLICT, STATUS_FORBIDDEN, STATUS_INTERNAL_SERVER_ERROR,
        STATUS_NO_CONTENT, STATUS_NOT_FOUND, STATUS_OK, STATUS_SWITCHING_PROTOCOLS,
        WS_READ_POLL_TIMEOUT_MS, dispatch_collab_rest_call, dispatch_collab_rest_call_typed,
        handle_collab_http_or_ws_request, handle_collab_http_or_ws_request_bounded,
    },
};

/// Canonical alias for the session/WAL server manager (`M0.16`).
pub type CollabServer = CollabSessionManager;
/// Canonical alias for collaborative session persistence (`M8.2`).
pub type CollabStorage = SessionStorageBackend;

/// Number of revisions between compacted `.json` session snapshots (`M0.16`).
pub const SNAPSHOT_CHECKPOINT_INTERVAL: u64 = 5;
/// Upper bound on resident in-memory collaborative sessions and actors before LRU eviction (`256`).
pub const MAX_RESIDENT_COLLAB_SESSIONS: usize = MAX_ACTIVE_COLLAB_SESSIONS;
/// Default blocking worker concurrency permit cap for WebSocket text-frame evaluation (`16`).
pub const DEFAULT_WS_BLOCKING_WORKER_CONCURRENCY: usize = 16;
pub use crate::runtime::clock_sync::{
    AudioPllController, CLOCK_SYNC_WINDOW_LEN, ClockSyncFilter, ClockSyncSample,
    MAX_AUDIO_PLL_RATE_DELTA,
};

/// Parameter bundle for [`CollabSessionManager::upsert_peer_presence`].
#[derive(Debug, Clone, Default)]
pub struct PeerPresenceUpdate<'a> {
    pub peer_id: &'a str,
    pub identity: Option<(&'a str, &'a str)>,
    pub cursor_byte: usize,
    pub active_section: Option<String>,
    pub active_instrument: Option<String>,
}

use crate::{compile, lens::apply_surgical_replacement, runtime::LiveMorphOptions};

#[derive(Default)]
struct CollabLruState {
    last_used_seq: HashMap<String, u64>,
    counter: u64,
}

impl CollabLruState {
    fn touch(&mut self, norm_hash: &str) -> u64 {
        self.counter = self.counter.wrapping_add(1);
        let seq = self.counter;
        self.last_used_seq.insert(norm_hash.to_string(), seq);
        seq
    }

    fn remove(&mut self, norm_hash: &str) {
        self.last_used_seq.remove(norm_hash);
    }
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
pub(super) struct LatestRoomTransportUpdate {
    pub(super) seq: u64,
    pub(super) keyframe: Option<TransportKeyframe>,
}

/// Thread-safe manager for concurrent hash-addressed collaborative `Tona` sessions.
#[derive(Clone)]
pub struct CollabSessionManager {
    sessions: Arc<Mutex<HashMap<String, ActiveCollabSession>>>,
    actors: Arc<Mutex<HashMap<String, Arc<Mutex<SessionActor>>>>>,
    lru: Arc<Mutex<CollabLruState>>,
    latest_room_transport: Arc<Mutex<LatestRoomTransportUpdate>>,
    ws_worker_semaphore: Arc<tokio::sync::Semaphore>,
    max_resident_sessions: usize,
    max_active_sessions: usize,
    strict_hard_session_limit: bool,
    storage: SessionStorageBackend,
}

impl core::fmt::Debug for CollabSessionManager {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CollabSessionManager")
            .field("storage", &self.storage)
            .finish_non_exhaustive()
    }
}

fn non_empty_collab_env(key: &str) -> Option<String> {
    match std::env::var(key) {
        Ok(val) if !val.trim().is_empty() => Some(val),
        Ok(_) | Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            tracing::warn!(key, "Collab environment variable contains invalid UTF-8");
            None
        }
    }
}

impl CollabSessionManager {
    /// Creates a new `CollabSessionManager` backed by `storage`, replaying persisted snapshots and WAL logs.
    #[must_use]
    pub fn new(storage: SessionStorageBackend) -> Self {
        Self::with_max_resident_sessions(storage, MAX_RESIDENT_COLLAB_SESSIONS)
    }

    /// Creates a `CollabSessionManager` capping resident in-memory sessions and actors at `max_resident_sessions`.
    #[must_use]
    pub fn with_max_resident_sessions(
        storage: SessionStorageBackend,
        max_resident_sessions: usize,
    ) -> Self {
        let cap = max_resident_sessions.max(1);
        let mut hydrated_map = HashMap::new();
        let mut actor_map = HashMap::new();
        let mut lru_state = CollabLruState::default();
        match storage.list_persisted_sessions() {
            Ok(mut records) => {
                records.sort_by_key(|r| std::cmp::Reverse(r.updated_at_unix_ms));
                for rec in records.into_iter().take(cap) {
                    let hash = normalize_session_hash(&rec.session_hash);
                    lru_state.touch(&hash);
                    let actor =
                        SessionActor::from_snapshot_record(rec.clone(), Some(storage.clone()));
                    actor_map.insert(hash.clone(), Arc::new(Mutex::new(actor)));
                    hydrated_map.insert(hash, ActiveCollabSession::from_record(rec));
                }
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "Failed to enumerate persisted sessions during CollabSessionManager::new"
                );
            }
        }
        Self {
            sessions: Arc::new(Mutex::new(hydrated_map)),
            actors: Arc::new(Mutex::new(actor_map)),
            lru: Arc::new(Mutex::new(lru_state)),
            latest_room_transport: Arc::new(Mutex::new(LatestRoomTransportUpdate::default())),
            ws_worker_semaphore: Arc::new(tokio::sync::Semaphore::new(
                DEFAULT_WS_BLOCKING_WORKER_CONCURRENCY,
            )),
            max_resident_sessions: cap,
            max_active_sessions: MAX_ACTIVE_COLLAB_SESSIONS,
            strict_hard_session_limit: false,
            storage,
        }
    }

    /// Overrides the bounded WebSocket blocking worker semaphore concurrency cap.
    #[must_use]
    pub fn with_ws_worker_concurrency(mut self, max_workers: usize) -> Self {
        self.ws_worker_semaphore = Arc::new(tokio::sync::Semaphore::new(max_workers.max(1)));
        self
    }

    /// Returns the bounded semaphore gating blocking WebSocket frame evaluation workers.
    #[must_use]
    pub const fn ws_worker_semaphore(&self) -> &Arc<tokio::sync::Semaphore> {
        &self.ws_worker_semaphore
    }

    /// Returns the current number of resident [`ActiveCollabSession`] entries in memory.
    #[must_use]
    pub fn resident_session_count(&self) -> usize {
        lock_unpoisoned(&self.sessions).len()
    }

    /// Returns the current number of resident [`SessionActor`] entries in memory.
    #[must_use]
    pub fn resident_actor_count(&self) -> usize {
        lock_unpoisoned(&self.actors).len()
    }

    /// Returns the current number of tracked session keys in the in-memory LRU eviction table.
    #[must_use]
    pub fn tracked_lru_key_count(&self) -> usize {
        lock_unpoisoned(&self.lru).last_used_seq.len()
    }

    fn touch_lru(&self, norm_hash: &str) {
        lock_unpoisoned(&self.lru).touch(norm_hash);
    }

    pub(super) fn prune_unreferenced_lru_keys(&self, candidate_keys: &[String]) {
        if candidate_keys.is_empty() {
            return;
        }
        let sessions_guard = lock_unpoisoned(&self.sessions);
        let actors_guard = lock_unpoisoned(&self.actors);
        let mut lru_guard = lock_unpoisoned(&self.lru);
        for key in candidate_keys {
            if !sessions_guard.contains_key(key) && !actors_guard.contains_key(key) {
                lru_guard.remove(key);
            }
        }
    }

    fn try_evict_sessions_to_cap(
        &self,
        guard: &mut HashMap<String, ActiveCollabSession>,
    ) -> Result<(), CollabSessionError> {
        const UNTOUCHED_LRU_SEQ: u64 = 0;
        while guard.len() >= self.max_resident_sessions {
            let lru_snapshot = lock_unpoisoned(&self.lru).last_used_seq.clone();
            let in_flight_actors: std::collections::HashSet<String> = {
                let actors = lock_unpoisoned(&self.actors);
                actors
                    .iter()
                    .filter(|(_, arc)| Arc::strong_count(arc) > 1)
                    .map(|(k, _)| k.clone())
                    .collect()
            };
            let mut best: Option<((u64, u64), String)> = None;
            for (k, s) in &*guard {
                if !s.subscribers.is_empty() || in_flight_actors.contains(k) {
                    continue;
                }
                let rank = (
                    lru_snapshot.get(k).copied().unwrap_or(UNTOUCHED_LRU_SEQ),
                    s.updated_at_unix_ms,
                );
                if best.as_ref().is_none_or(|(b_rank, _)| rank < *b_rank) {
                    best = Some((rank, k.clone()));
                }
            }
            let Some((_, evict_key)) = best else {
                return Err(CollabSessionError::SessionLimitExceeded {
                    max_sessions: self.max_resident_sessions,
                });
            };
            if let Some(mut removed) = guard.remove(&evict_key) {
                let mut actors = lock_unpoisoned(&self.actors);
                let mut flushed_record = None;
                if let Some(actor_arc) = actors.get(&evict_key) {
                    if Arc::strong_count(actor_arc) > 1 {
                        guard.insert(evict_key, removed);
                        return Err(CollabSessionError::SessionLimitExceeded {
                            max_sessions: self.max_resident_sessions,
                        });
                    }
                    let actor = lock_unpoisoned(actor_arc);
                    for (k, v) in actor.track_locks() {
                        removed.track_locks.insert(k.clone(), v.clone());
                    }
                    for (k, v) in actor.peer_roles() {
                        removed.peer_roles.insert(k.clone(), *v);
                    }
                    removed.agent_room_policy = removed
                        .agent_room_policy
                        .stricter(actor.agent_room_policy());
                    if actor.server_rev() > removed.revision {
                        removed.files = actor.files().clone();
                        removed.source = actor.source().to_string();
                        removed.sha256_hex = actor.full_source_hash().to_string();
                        removed.revision = actor.server_rev();
                        flushed_record = Some(actor.to_snapshot_record());
                    }
                }
                let record_to_save = flushed_record.unwrap_or_else(|| removed.to_snapshot_record());
                if let Err(err) = self.storage.save_session_atomic(&record_to_save) {
                    tracing::warn!(session_hash = %evict_key, error = %err, "Failed persisting evicted collab session");
                }
                if actors
                    .get(&evict_key)
                    .is_some_and(|a| Arc::strong_count(a) == 1)
                {
                    actors.remove(&evict_key);
                }
                let actor_gone = !actors.contains_key(&evict_key);
                drop(actors);
                if actor_gone {
                    lock_unpoisoned(&self.lru).remove(&evict_key);
                }
            }
        }
        Ok(())
    }

    pub(super) fn evict_actors_to_cap(
        &self,
        actors: &mut HashMap<String, Arc<Mutex<SessionActor>>>,
    ) -> Vec<String> {
        const UNTOUCHED_LRU_SEQ: u64 = 0;
        let mut evicted = Vec::new();
        while actors.len() >= self.max_resident_sessions {
            let lru_snapshot = lock_unpoisoned(&self.lru).last_used_seq.clone();
            let victim_key = actors
                .iter()
                .min_by_key(|(k, arc)| {
                    (
                        usize::from(Arc::strong_count(arc) > 1),
                        lru_snapshot.get(*k).copied().unwrap_or(UNTOUCHED_LRU_SEQ),
                    )
                })
                .map(|(k, _)| k.clone());
            let Some(evict_key) = victim_key else { break };
            actors.remove(&evict_key);
            evicted.push(evict_key);
        }
        evicted
    }

    /// Initializes a `CollabSessionManager` (`CollabServer`) rooted at `storage_dir`, replaying all snapshots and WAL entries (`M0.16`).
    /// # Errors
    /// Returns an error string if the storage directory cannot be initialized.
    pub fn with_storage(storage_dir: impl Into<std::path::PathBuf>) -> Result<Self, String> {
        let storage = SessionStorageBackend::new(storage_dir, None)?;
        Ok(Self::new(storage))
    }

    /// Initializes a `CollabSessionManager` from `TONA_SESSION_STORAGE_DIR` / `TONA_STORAGE_DIR` / user data dir.
    /// # Errors
    /// Returns an error string if the user data directory cannot be resolved or created.
    pub fn from_env() -> Result<Self, String> {
        let storage_dir = match non_empty_collab_env("TONA_SESSION_STORAGE_DIR")
            .or_else(|| non_empty_collab_env("TONA_STORAGE_DIR"))
        {
            Some(dir) => std::path::PathBuf::from(dir),
            None => resolve_user_tona_data_dir("sessions")?,
        };
        let cloud_config =
            non_empty_collab_env("TONA_CLOUD_STORAGE_URL").map(|endpoint_url| CloudStorageConfig {
                endpoint_url,
                bucket_name: non_empty_collab_env("TONA_CLOUD_STORAGE_BUCKET")
                    .unwrap_or_else(|| "tona-sessions".to_string()),
                bearer_token: non_empty_collab_env("TONA_CLOUD_STORAGE_TOKEN"),
            });
        let storage = SessionStorageBackend::new(storage_dir, cloud_config)?;
        Ok(Self::new(storage))
    }

    /// Underlying storage backend.
    #[must_use]
    pub const fn storage(&self) -> &SessionStorageBackend {
        &self.storage
    }

    /// Returns the authoritative [`SessionActor`] for `session_hash` if active.
    #[must_use]
    pub fn get_actor(&self, session_hash: &str) -> Option<Arc<Mutex<SessionActor>>> {
        let norm = normalize_session_hash(session_hash);
        lock_unpoisoned(&self.actors).get(&norm).cloned()
    }

    /// Creates or retrieves a collaborative session by optional `requested_hash`.
    /// # Errors
    /// Returns an error string if the session lock is poisoned or disk persistence fails.
    pub fn create_or_get_session(
        &self,
        requested_hash: Option<&str>,
        title: Option<&str>,
        initial_source: Option<&str>,
    ) -> Result<CollabSessionView, String> {
        self.try_create_or_get_session(requested_hash, title, initial_source)
            .map_err(|err| err.to_string())
    }

    /// # Errors
    /// Returns an error string if the session lock is poisoned.
    pub fn list_sessions(&self) -> Result<Vec<CollabSessionSummary>, String> {
        let mut by_hash: HashMap<String, CollabSessionSummary> = self
            .sessions
            .lock()
            .map_err(|e| format!("Session map lock poisoned: {e}"))?
            .iter()
            .map(|(k, v)| (k.clone(), v.to_summary()))
            .collect();
        match self.storage.list_persisted_sessions() {
            Ok(records) => {
                for r in records {
                    by_hash
                        .entry(r.session_hash.clone())
                        .or_insert_with(|| CollabSessionSummary {
                            share_url_fragment: format!("#s={}", r.session_hash),
                            session_hash: r.session_hash,
                            title: r.title,
                            revision: r.revision,
                            sha256_hex: r.sha256_hex,
                            peer_count: 0,
                            updated_at_unix_ms: r.updated_at_unix_ms,
                        });
                }
            }
            Err(err) => tracing::warn!(error = %err, "Failed to list persisted sessions from disk"),
        }
        let mut summaries: Vec<CollabSessionSummary> = by_hash.into_values().collect();
        summaries.sort_by_key(|a| std::cmp::Reverse(a.updated_at_unix_ms));
        Ok(summaries)
    }

    /// # Errors
    /// Returns an error string if the session cannot be initialized or the lock is poisoned.
    pub fn subscribe_session_with_id(
        &self,
        session_hash: &str,
    ) -> Result<
        (
            SubscriberId,
            CollabSessionView,
            mpsc::Receiver<CollabServerEvent>,
        ),
        String,
    > {
        self.try_subscribe_session_with_id(session_hash)
            .map_err(|err| err.to_string())
    }

    /// # Errors
    /// Returns an error string if the session cannot be initialized or the lock is poisoned.
    pub fn subscribe_session(
        &self,
        session_hash: &str,
    ) -> Result<(CollabSessionView, mpsc::Receiver<CollabServerEvent>), String> {
        let (_, view, rx) = self.subscribe_session_with_id(session_hash)?;
        Ok((view, rx))
    }

    /// Associates a WebSocket `subscriber_id` with its authenticated `peer_id` so disconnecting
    /// sockets can deterministically evict ghost peers once their last tab closes.
    pub fn bind_subscriber_peer(
        &self,
        session_hash: &str,
        subscriber_id: SubscriberId,
        peer_id: &str,
    ) {
        let clean_peer = peer_id.trim();
        if clean_peer.is_empty() {
            return;
        }
        let norm_hash = normalize_session_hash(session_hash);
        if let Some(session) = lock_unpoisoned(&self.sessions).get_mut(&norm_hash) {
            session.subscribers.set_peer_id(subscriber_id, clean_peer);
        }
    }

    /// Alias for [`Self::unsubscribe_session_with_peer`] used by WebSocket disconnect callers.
    pub fn disconnect_session_subscriber(
        &self,
        session_hash: &str,
        subscriber_id: SubscriberId,
        peer_id: Option<&str>,
    ) {
        self.unsubscribe_session_with_peer(session_hash, subscriber_id, peer_id);
    }

    /// Unsubscribes `subscriber_id` from `session_hash`, removing its associated peer from
    /// `session.peers` and `session.presence_channel` and broadcasting [`CollabServerEvent::PeerPresenceUpdated`]
    /// when no other active subscriber connection remains for that `peer_id`.
    pub fn unsubscribe_session_with_peer(
        &self,
        session_hash: &str,
        subscriber_id: SubscriberId,
        fallback_peer_id: Option<&str>,
    ) {
        let norm_hash = normalize_session_hash(session_hash);
        if let Some(session) = lock_unpoisoned(&self.sessions).get_mut(&norm_hash) {
            let entry_peer = session.subscribers.remove_returning_peer(subscriber_id);
            let resolved_peer = entry_peer.or_else(|| {
                fallback_peer_id
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
            });
            if let Some(peer_id) = resolved_peer
                && !session.subscribers.has_peer(&peer_id)
            {
                let prev_len = session.peers.len();
                session.peers.retain(|p| p.peer_id != peer_id);
                let removed_peer = session.peers.len() < prev_len;
                let removed_presence = session.presence_channel.remove_peer(&peer_id).is_some();
                if removed_peer || removed_presence {
                    let peers = session.peers.clone();
                    session.broadcast(&CollabServerEvent::PeerPresenceUpdated { peers });
                }
            }
        }
    }

    pub fn unsubscribe_session(&self, session_hash: &str, subscriber_id: SubscriberId) {
        self.unsubscribe_session_with_peer(session_hash, subscriber_id, None);
    }

    /// # Errors
    /// Returns an error string if the session does not exist or the lock is poisoned.
    pub fn upsert_peer_presence(
        &self,
        session_hash: &str,
        update: PeerPresenceUpdate<'_>,
    ) -> Result<Vec<PeerPresence>, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_session_mut(&norm_hash, |session| {
            let now_ms = current_unix_ms();
            let clamped_cursor = update.cursor_byte.min(session.source.len());
            if let Some(existing) = session
                .peers
                .iter_mut()
                .find(|p| p.peer_id == update.peer_id)
            {
                if let Some((name, color)) = update.identity {
                    existing.display_name = name.to_string();
                    existing.color_hex = color.to_string();
                }
                existing.cursor_byte = clamped_cursor;
                existing.active_section = update.active_section;
                existing.active_instrument = update.active_instrument;
                existing.last_seen_unix_ms = now_ms;
            } else {
                let (name, color) = update.identity.unwrap_or((update.peer_id, "#38BDF8"));
                session.peers.push(PeerPresence {
                    peer_id: update.peer_id.to_string(),
                    display_name: name.to_string(),
                    color_hex: color.to_string(),
                    cursor_byte: clamped_cursor,
                    active_section: update.active_section,
                    active_instrument: update.active_instrument,
                    last_seen_unix_ms: now_ms,
                });
            }
            let snapshot = session.peers.clone();
            session.broadcast(&CollabServerEvent::PeerPresenceUpdated {
                peers: snapshot.clone(),
            });
            Ok(snapshot)
        })
    }

    /// # Errors
    /// Returns an error string if the edit span conflicts, is invalid, or WAL persistence fails.
    pub fn apply_surgical_edit(
        &self,
        session_hash: &str,
        op: SurgicalSpanEditOp,
    ) -> Result<CollabServerEvent, String> {
        self.apply_surgical_edit_with_role(session_hash, op, None)
    }

    /// Role-aware variant of [`Self::apply_surgical_edit`] enforcing track locks and `// role_lock:`
    /// governance rules for `caller_role`.
    /// # Errors
    /// Returns an error string if the edit span conflicts, is invalid, or WAL persistence fails.
    pub fn apply_surgical_edit_with_role(
        &self,
        session_hash: &str,
        op: SurgicalSpanEditOp,
        caller_role: Option<SessionRole>,
    ) -> Result<CollabServerEvent, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.ensure_zero_session_if_absent(&norm_hash, op.end_byte)?;
        let actor_state = self.get_actor(&norm_hash).map(|a| {
            let g = lock_unpoisoned(&a);
            (g.track_locks().clone(), g.peer_roles().clone())
        });
        let rel_path = String::from(op.relative_path());
        let clean_desc = String::from(op.clean_description());
        let (ev, actor_sync) = self.with_session_mut(&norm_hash, |session| {
            if let Some((ref actor_locks, ref actor_roles)) = actor_state {
                for (k, v) in actor_locks {
                    session.track_locks.insert(k.clone(), v.clone());
                }
                for (k, v) in actor_roles {
                    session.peer_roles.insert(k.clone(), *v);
                }
            }
            let effective_role = caller_role.or_else(|| {
                let norm_peer = normalize_peer_handle(&op.peer_id);
                (!norm_peer.is_empty()).then(|| {
                    session
                        .peer_roles
                        .get(&norm_peer)
                        .or_else(|| session.peer_roles.get(&op.peer_id))
                        .copied()
                })?
            });
            let old_file_source = session.files.get(&rel_path).cloned().unwrap_or_else(|| {
                if rel_path == "main.tona" {
                    session.source.clone()
                } else {
                    String::new()
                }
            });
            let is_initial_system_override = session.revision == 1
                && session.history.len() == 1
                && session.history[0].author_peer_id == "system"
                && op.base_revision == 0;
            let effective_current_rev = if is_initial_system_override {
                0
            } else {
                session.revision
            };
            let (raw_start, raw_end) = rebase_span_for_file_against_history(
                &rel_path,
                op.start_byte,
                op.end_byte,
                op.base_revision,
                effective_current_rev,
                &session.history,
            )?;
            if raw_start > raw_end {
                return Err(format!(
                    "Invalid surgical edit span [{raw_start}..{raw_end}] on '{rel_path}'"
                ));
            }
            if raw_end > old_file_source.len() && op.base_revision >= effective_current_rev {
                return Err(format!(
                    "Surgical edit span [{raw_start}..{raw_end}] exceeds file length {} on '{rel_path}'",
                    old_file_source.len()
                ));
            }
            let rebased_start = clamp_floor_char_boundary(&old_file_source, raw_start);
            let rebased_end =
                clamp_ceil_char_boundary(&old_file_source, raw_end).max(rebased_start);
            if let Some(reject_ev) =
                role_locks::check_surgical_edit_track_lock(&role_locks::SurgicalLockCheck {
                    session,
                    rel_path: &rel_path,
                    old_file_source: &old_file_source,
                    op: &op,
                    rebased_start,
                    rebased_end,
                    clean_desc: &clean_desc,
                    caller_role: effective_role,
                })
            {
                session.broadcast(&reject_ev);
                return Ok((reject_ev, None));
            }
            if is_initial_system_override {
                session.revision = 0;
                session.history.clear();
            }
            let edit_res = apply_surgical_replacement(
                &old_file_source,
                rebased_start,
                rebased_end,
                op.replacement_text.clone(),
            )?;
            let next_rev = session.revision + 1;
            let next_sha = compute_sha256_hex(&edit_res.new_source);
            let now_ms = current_unix_ms();
            let (jj_change_id, jj_commit_id, jj_unified_diff) = session
                .record_jj_revision_for_file(
                    &rel_path,
                    &old_file_source,
                    &edit_res.new_source,
                    &clean_desc,
                    now_ms,
                );
            let rev_entry = SessionRevisionEntry {
                revision: next_rev,
                sha256_hex: next_sha.clone(),
                author_peer_id: op.peer_id.clone(),
                timestamp_unix_ms: now_ms,
                description: clean_desc.clone(),
                relative_path: rel_path.clone(),
                edit_start_byte: rebased_start,
                edit_end_byte: rebased_end,
                replacement_len: op.replacement_text.len(),
                source_snapshot: edit_res.new_source.clone(),
                jj_change_id: jj_change_id.clone(),
                jj_commit_id: jj_commit_id.clone(),
                jj_unified_diff: jj_unified_diff.clone(),
            };
            self.storage.append_wal_entry(&norm_hash, &rev_entry)?;

            session
                .files
                .insert(rel_path.clone(), edit_res.new_source.clone());
            let fallback_main = session
                .files
                .get("main.tona")
                .cloned()
                .unwrap_or_else(|| edit_res.new_source.clone());
            recompose_session_source_from_files(session, &fallback_main, &next_sha);
            session.sync_lens_and_hot_reload_runtime();
            session.revision = next_rev;
            session.updated_at_unix_ms = now_ms;
            append_dag_node_and_trim_history(
                session,
                next_rev,
                MultiFileSurgicalEdit {
                    peer_id: op.peer_id.clone(),
                    base_revision: op.base_revision,
                    relative_file_path: rel_path.clone(),
                    start_byte: rebased_start,
                    end_byte: rebased_end,
                    replacement_text: op.replacement_text.clone(),
                    timestamp_us: now_ms.saturating_mul(1_000),
                },
                rev_entry,
            );

            if rel_path == "main.tona" {
                let delta =
                    op.replacement_text.len() as isize - (rebased_end - rebased_start) as isize;
                for peer in &mut session.peers {
                    if peer.cursor_byte >= rebased_end {
                        peer.cursor_byte = (peer.cursor_byte as isize + delta).max(0) as usize;
                    }
                }
            }

            let mut rebased_threads = Vec::new();
            for thread in session.comment_threads.values_mut() {
                if thread.rebase_for_file_source_edit(
                    &rel_path,
                    &old_file_source,
                    rebased_start,
                    rebased_end,
                    &op.replacement_text,
                ) {
                    rebased_threads.push(thread.clone());
                }
            }
            if session
                .revision
                .is_multiple_of(SNAPSHOT_CHECKPOINT_INTERVAL)
                || !rebased_threads.is_empty()
            {
                self.storage
                    .save_session_atomic(&session.to_snapshot_record())?;
            }
            let sync_patch = TextSpanPatch::for_file(
                rel_path.clone(),
                rebased_start,
                rebased_end,
                op.replacement_text.clone(),
            );
            let sync_op = OpLogRecord {
                op_id: clean_desc.clone(),
                author: op.peer_id.clone(),
                base_rev: op.base_revision,
                relative_path: rel_path.clone(),
                committed_rev: next_rev,
                op: CollabIntentOp::EditCodeSpan {
                    patch: sync_patch.clone(),
                    target_track_id: None,
                },
                committed_patch: Some(sync_patch),
                full_source_hash: next_sha.clone(),
                timestamp_unix_ms: now_ms,
            };
            let sync_bundle = Some((
                session.files.clone(),
                session.source.clone(),
                next_rev,
                sync_op,
                session.title.clone(),
                session.history.clone(),
            ));
            let ev = CollabServerEvent::EditApplied {
                relative_path: rel_path,
                revision: session.revision,
                sha256_hex: next_sha,
                author_peer_id: op.peer_id,
                description: clean_desc,
                rebased_start_byte: rebased_start,
                rebased_end_byte: rebased_end,
                replacement_text: op.replacement_text,
                source: edit_res.new_source,
                lens: Box::new(session.lens.clone()),
                jj_change_id,
                jj_commit_id,
                jj_unified_diff,
            };
            session.broadcast(&ev);
            for thread in rebased_threads {
                session.broadcast(&CollabServerEvent::CommentThreadUpdated {
                    thread: Box::new(thread),
                });
            }
            Ok((ev, sync_bundle))
        })?;
        if let Some((files, composed_src, rev, op_rec, title, history)) = actor_sync
            && let Some(actor_arc) = self.get_actor(&norm_hash)
        {
            let mut actor = lock_unpoisoned(&actor_arc);
            actor.sync_from_external_commit(files, composed_src, rev, Some(op_rec));
            actor.sync_metadata(title, history);
        }
        Ok(ev)
    }

    /// Streams an ephemeral 60 Hz `TouchMove` parameter update to the live [`crate::runtime::AudioRuntime`].
    /// # Errors
    /// Returns an error string if the session does not exist or the lock is poisoned.
    pub fn apply_touch_move_ephemeral(
        &self,
        session_hash: &str,
        peer_id: &str,
        target: TouchTarget,
        param_name: &str,
        current_value: f64,
        display_unit: &str,
    ) -> Result<ActiveTouchState, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_session_mut(&norm_hash, |session| {
            let target_node_hint = match &target {
                TouchTarget::DeviceKnob { device_id, .. } => Some(device_id.as_str()),
                TouchTarget::TrackFader { track_id }
                | TouchTarget::TrackPan { track_id }
                | TouchTarget::PianoRollNote { track_id, .. }
                | TouchTarget::ClipBoundary { track_id, .. } => Some(track_id.as_str()),
            };
            let sender = session.runtime.context.command_sender();
            for (name, &node_id) in &session.runtime.name_to_node_id {
                if target_node_hint.is_none_or(|hint| name == hint || name.ends_with(hint))
                    && let Err(err) =
                        sender.send(audio_engine::commands::AudioCommand::UpdateParam(
                            node_id,
                            alloc::borrow::Cow::Owned(String::from(param_name)),
                            current_value as f32,
                        ))
                {
                    eprintln!("collab: {err:?}");
                }
            }
            let rx = sender.receiver();
            session.runtime.context.state.process_incoming_commands(&rx);

            let touch_state = ActiveTouchState {
                target,
                parameter_name: String::from(param_name),
                current_value,
                display_unit: String::from(display_unit),
                is_dragging: true,
            };
            session.broadcast(&CollabServerEvent::PeerTouchHalo {
                peer_id: String::from(peer_id),
                touch_state: touch_state.clone(),
            });
            session.broadcast(&CollabServerEvent::SliderSlidieUpdated {
                peer_id: String::from(peer_id),
                param_name: String::from(param_name),
                value: current_value,
                unit: String::from(display_unit),
            });
            Ok(touch_state)
        })
    }

    /// Commits a single atomic WAL revision entry when a user releases a touch slider or knob (`Track T.1`).
    /// # Errors
    /// Returns an error string if the surgical edit fails or conflicts.
    pub fn commit_touch_release(
        &self,
        session_hash: &str,
        op: SurgicalSpanEditOp,
    ) -> Result<CollabServerEvent, String> {
        self.apply_surgical_edit(session_hash, op)
    }

    /// Invokes `f` with a shared reference to the [`ActiveCollabSession`] for `session_hash`.
    /// # Errors
    /// Returns an error string if the session does not exist or the lock is poisoned.
    pub fn with_session<R, F: FnOnce(&ActiveCollabSession) -> R>(
        &self,
        session_hash: &str,
        f: F,
    ) -> Result<R, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_session_mut(&norm_hash, |s| Ok(f(s)))
    }

    /// # Errors
    /// Returns an error string if the session does not exist or WAL/snapshot loading fails.
    fn with_session_mut<R, F: FnOnce(&mut ActiveCollabSession) -> Result<R, String>>(
        &self,
        norm_hash: &str,
        f: F,
    ) -> Result<R, String> {
        if let Some(s) = lock_unpoisoned(&self.sessions).get_mut(norm_hash) {
            self.touch_lru(norm_hash);
            return f(s);
        }
        let rec = self
            .storage
            .load_session(norm_hash)?
            .ok_or_else(|| format!("Session '{norm_hash}' not found"))?;
        let hydrated = ActiveCollabSession::from_record(rec);
        let mut guard = lock_unpoisoned(&self.sessions);
        if !guard.contains_key(norm_hash) {
            self.try_evict_sessions_to_cap(&mut guard)
                .map_err(|err| err.to_string())?;
        }
        self.touch_lru(norm_hash);
        f(guard.entry(norm_hash.to_string()).or_insert(hydrated))
    }

    /// # Errors
    /// Returns an error string if session initialization fails.
    pub fn session_actor(&self, session_hash: &str) -> Result<Arc<Mutex<SessionActor>>, String> {
        let norm_hash = normalize_session_hash(session_hash);
        let existing = lock_unpoisoned(&self.actors).get(&norm_hash).cloned();
        if let Some(actor) = existing {
            self.touch_lru(&norm_hash);
            return Ok(actor);
        }
        let _view = self.create_or_get_session(Some(&norm_hash), None, None)?;
        let snap_record = self.with_session(&norm_hash, ActiveCollabSession::to_snapshot_record)?;
        let mut evicted_keys = Vec::new();
        let actor = {
            let mut actors_guard = lock_unpoisoned(&self.actors);
            if !actors_guard.contains_key(&norm_hash) {
                evicted_keys = self.evict_actors_to_cap(&mut actors_guard);
            }
            actors_guard
                .entry(norm_hash)
                .or_insert_with(|| {
                    let act =
                        SessionActor::from_snapshot_record(snap_record, Some(self.storage.clone()));
                    Arc::new(Mutex::new(act))
                })
                .clone()
        };
        self.prune_unreferenced_lru_keys(&evicted_keys);
        Ok(actor)
    }

    /// Sequences an [`OpLogRecord`] through the session's authoritative [`SessionActor`] and broadcasts the result (`M8.2`, `M8.5`, `M13.7`).
    /// # Errors
    /// Returns an error string if the session actor lock is poisoned.
    pub fn submit_session_op(
        &self,
        session_hash: &str,
        record: OpLogRecord,
    ) -> Result<ServerEnvelope, String> {
        self.submit_session_op_with_role(session_hash, record, None)
    }

    /// Sequences an [`OpLogRecord`] through the session's authoritative [`SessionActor`] enforcing
    /// `caller_role` alongside registered session roles (`C2`, `H1`, `H2`).
    /// # Errors
    /// Returns an error string if the session actor lock is poisoned.
    pub fn submit_session_op_with_role(
        &self,
        session_hash: &str,
        record: OpLogRecord,
        caller_role: Option<SessionRole>,
    ) -> Result<ServerEnvelope, String> {
        let norm_hash = normalize_session_hash(session_hash);
        let actor_arc = self.session_actor(&norm_hash)?;
        let (env, latest_src, latest_files, latest_rev, latest_sha) = {
            let mut actor = actor_arc
                .lock()
                .map_err(|e| format!("SessionActor lock poisoned: {e}"))?;
            let env = actor.submit_op_with_role(record, caller_role);
            (
                env,
                actor.source().to_string(),
                actor.files().clone(),
                actor.server_rev(),
                actor.full_source_hash().to_string(),
            )
        };
        if let Err(err) = self.with_session_mut(&norm_hash, |session| {
            match env {
                ServerEnvelope::OpCommitted(ref committed) => {
                    let now_ms = current_unix_ms();
                    let rel_path = if committed.relative_path.trim().is_empty() {
                        default_relative_path()
                    } else {
                        committed.relative_path.clone()
                    };
                    let file_snap = latest_files
                        .get(&rel_path)
                        .cloned()
                        .unwrap_or_else(|| latest_src.clone());
                    session.files = latest_files;
                    let fallback_main = session
                        .files
                        .get("main.tona")
                        .cloned()
                        .unwrap_or(latest_src);
                    recompose_session_source_from_files(session, &fallback_main, &latest_sha);
                    session.revision = latest_rev;
                    session.updated_at_unix_ms = now_ms;
                    session.sync_lens_and_hot_reload_runtime();
                    let rev_entry = SessionRevisionEntry {
                        revision: latest_rev,
                        sha256_hex: committed.full_source_hash.clone(),
                        author_peer_id: committed.author.clone(),
                        timestamp_unix_ms: now_ms,
                        description: committed.op_id.clone(),
                        relative_path: rel_path.clone(),
                        edit_start_byte: committed.patch.start_byte,
                        edit_end_byte: committed.patch.end_byte,
                        replacement_len: committed.patch.replacement_text.len(),
                        source_snapshot: file_snap,
                        jj_change_id: String::new(),
                        jj_commit_id: String::new(),
                        jj_unified_diff: String::new(),
                    };
                    append_dag_node_and_trim_history(
                        session,
                        latest_rev,
                        MultiFileSurgicalEdit {
                            peer_id: committed.author.clone(),
                            base_revision: latest_rev.saturating_sub(1),
                            relative_file_path: rel_path,
                            start_byte: committed.patch.start_byte,
                            end_byte: committed.patch.end_byte,
                            replacement_text: committed.patch.replacement_text.clone(),
                            timestamp_us: now_ms.saturating_mul(1_000),
                        },
                        rev_entry,
                    );
                    session.broadcast(&CollabServerEvent::ServerOpCommitted(committed.clone()));
                }
                ServerEnvelope::Reject {
                    ref op_id,
                    ref reason,
                    ref message,
                } => session.broadcast(&CollabServerEvent::Reject {
                    op_id: op_id.clone(),
                    reason: reason.clone(),
                    message: message.clone(),
                }),
                ServerEnvelope::GovernanceUpdated {
                    ref op_id,
                    ref author,
                    server_rev,
                    ref peer_roles,
                    ref track_locks,
                } => {
                    session.track_locks.clone_from(track_locks);
                    session.peer_roles.clone_from(peer_roles);
                    session.broadcast(&CollabServerEvent::GovernanceUpdated {
                        op_id: op_id.clone(),
                        author: author.clone(),
                        server_rev,
                        peer_roles: peer_roles.clone(),
                        track_locks: track_locks.clone(),
                    });
                }
                ServerEnvelope::LocalAuditionUpdated {
                    ref op_id,
                    ref peer_id,
                    ref track_id,
                    solo,
                    server_rev,
                } => session.broadcast(&CollabServerEvent::LocalAuditionUpdated {
                    op_id: op_id.clone(),
                    peer_id: peer_id.clone(),
                    track_id: track_id.clone(),
                    solo,
                    server_rev,
                }),
            }
            Ok(())
        }) {
            eprintln!("collab: {err}");
        }
        Ok(env)
    }

    /// # Errors
    /// Returns an error string if the event cannot be serialized or the session cannot be initialized.
    pub fn broadcast_agent_stream(
        &self,
        session_hash: &str,
        request_id: &str,
        event: &crate::agent_bootstrap::AgentStreamEvent,
    ) -> Result<ProtocolServerEnvelope, String> {
        let norm_hash = normalize_session_hash(session_hash);
        let _session = self.create_or_get_session(Some(&norm_hash), None, None)?;
        let frame = event.to_server_envelope_frame(request_id)?;
        let ws_ev = CollabServerEvent::AgentStream {
            request_id: frame.request_id.clone(),
            chunk: frame.chunk.clone(),
            is_done: frame.is_done,
            error: frame.error.clone(),
        };
        if let Err(err) = self.with_session_mut(&norm_hash, |session| {
            session.broadcast(&ws_ev);
            Ok(())
        }) {
            eprintln!("collab: {err}");
        }
        Ok(frame.into_protocol_server_envelope())
    }
}
