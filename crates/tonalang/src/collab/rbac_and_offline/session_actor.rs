//! Authoritative per-session actor sequencing operation log records (`SessionActor`, `M8.2`, `M8.5`, `M13.7`).

use alloc::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    SessionRole, authorize_session_op_with_session_source, clamp_ceil_char_boundary,
    clamp_floor_char_boundary, format_at_handle, normalize_peer_handle,
};

/// Maximum number of recent committed [`super::types::OpLogRecord`] entries retained in memory per [`SessionActor`].
pub const MAX_OPLOG_ENTRIES: usize = super::types::MAX_REVISION_HISTORY;

/// Parameters for synthesizing [`super::types::OpLogRecord`]s on a `RestoreRevision` commit (`H5`).
#[derive(Debug)]
pub struct RestoreOplogParams<'a> {
    pub peer_id: &'a str,
    pub desc: &'a str,
    pub next_rev: u64,
    pub now_ms: u64,
    pub full_source_hash: &'a str,
    pub primary_rel_path: &'a str,
    pub primary_old_len: usize,
    pub primary_restored: &'a str,
    pub prev_files: &'a BTreeMap<String, String>,
    pub new_files: &'a BTreeMap<String, String>,
}

/// Authoritative per-session actor sequencing operation log records (`M8.2`, `M8.5`, `M13.7`).
#[derive(Debug)]
pub struct SessionActor {
    session_id: String,
    title: String,
    server_rev: u64,
    source: String,
    full_source_hash: String,
    files: BTreeMap<String, String>,
    tree_hash: String,
    oplog: Vec<super::types::OpLogRecord>,
    history: Vec<super::types::SessionRevisionEntry>,
    comment_threads: BTreeMap<String, super::comments::CommentThread>,
    chat_messages: Vec<super::types::ChatMessage>,
    revision_dag: Option<super::span_ot_dag::MultiFileRevisionDag>,
    peer_roles: BTreeMap<String, SessionRole>,
    track_locks: BTreeMap<String, String>,
    agent_room_policy: crate::agent_tools::SharedRoomAgentPolicy,
    local_audition_solo: BTreeMap<(String, String), bool>,
    storage: Option<super::SessionStorageBackend>,
    envelope_subscribers: Vec<std::sync::mpsc::Sender<super::types::ServerEnvelope>>,
    event_subscribers: Vec<std::sync::mpsc::Sender<super::CollabServerEvent>>,
}

impl SessionActor {
    /// Creates a new [`SessionActor`] at `server_rev = 0` backed by optional `storage`.
    #[must_use]
    pub fn new(
        session_id: impl Into<String>,
        initial_source: impl Into<String>,
        storage: Option<super::SessionStorageBackend>,
    ) -> Self {
        Self::with_initial_rev(session_id, initial_source, 0, storage)
    }

    /// Creates a new [`SessionActor`] at `initial_rev` backed by optional `storage`.
    #[must_use]
    pub fn with_initial_rev(
        session_id: impl Into<String>,
        initial_source: impl Into<String>,
        initial_rev: u64,
        storage: Option<super::SessionStorageBackend>,
    ) -> Self {
        let (session_id, source) = (session_id.into(), initial_source.into());
        let full_source_hash = super::compute_sha256_hex(&source);
        let mut files = BTreeMap::new();
        files.insert(String::from("main.tona"), source.clone());
        let tree_hash = super::span_ot_dag::compute_tree_sha256(&files);
        let revision_dag = Some(super::span_ot_dag::MultiFileRevisionDag::new(files.clone()));
        Self {
            session_id,
            title: String::from(super::types::DEFAULT_SESSION_TITLE),
            server_rev: initial_rev,
            source,
            full_source_hash,
            files,
            tree_hash,
            oplog: Vec::new(),
            history: Vec::new(),
            comment_threads: BTreeMap::new(),
            chat_messages: Vec::new(),
            revision_dag,
            peer_roles: BTreeMap::new(),
            track_locks: BTreeMap::new(),
            agent_room_policy: crate::agent_tools::SharedRoomAgentPolicy::Everyone,
            local_audition_solo: BTreeMap::new(),
            storage,
            envelope_subscribers: Vec::new(),
            event_subscribers: Vec::new(),
        }
    }

    /// Seeds or replaces the multi-file lane workspace map (`relative_path -> source`, `M13.7`)
    /// without wiping persisted revision `history` (`H2`).
    pub fn seed_files(&mut self, mut files: BTreeMap<String, String>, rev: u64) {
        let main_src = files
            .get("main.tona")
            .cloned()
            .unwrap_or_else(|| self.source.clone());
        files.insert(String::from("main.tona"), main_src.clone());
        self.source = super::span_ot_dag::recompose_workspace_source_from_files(&files, &main_src);
        self.full_source_hash = super::compute_sha256_hex(&self.source);
        self.tree_hash = super::span_ot_dag::compute_tree_sha256(&files);
        if rev <= 1 {
            self.revision_dag = Some(super::span_ot_dag::MultiFileRevisionDag::new(files.clone()));
        } else {
            let dag = self.revision_dag.get_or_insert_with(|| {
                super::span_ot_dag::MultiFileRevisionDag::new(files.clone())
            });
            if let Some(existing) = dag.nodes.get_mut(&rev) {
                let branch = existing.branch_name.clone();
                existing.files_snapshot.clone_from(&files);
                existing.tree_hash.clone_from(&self.tree_hash);
                dag.head_rev_id = rev;
                dag.active_branch = branch;
            } else {
                dag.record_external_commit(
                    rev,
                    files.clone(),
                    None,
                    super::types::MAX_REVISION_HISTORY,
                );
            }
        }
        self.files = files;
        self.server_rev = rev;
        self.oplog.clear();
    }

    /// Updates the actor's cached session title (`H2`).
    pub fn set_title(&mut self, title: impl Into<String>) {
        let next = title.into();
        if !next.trim().is_empty() {
            self.title = next;
        }
    }

    /// Synchronizes authoritative session `title` and revision `history` into this actor (`H2`).
    pub fn sync_metadata(
        &mut self,
        title: String,
        history: Vec<super::types::SessionRevisionEntry>,
    ) {
        if !title.trim().is_empty() {
            self.title = title;
        }
        if !history.is_empty() {
            self.history = history;
        }
    }

    /// Synchronizes the room's AI Co-Producer policy into this actor.
    pub const fn set_agent_room_policy(
        &mut self,
        policy: crate::agent_tools::SharedRoomAgentPolicy,
    ) {
        self.agent_room_policy = policy;
    }

    /// Returns the room's AI Co-Producer policy cached on this actor.
    #[must_use]
    pub const fn agent_room_policy(&self) -> crate::agent_tools::SharedRoomAgentPolicy {
        self.agent_room_policy
    }

    /// Synchronizes authoritative session chat messages into this actor so snapshots never drop newer chat.
    pub fn sync_chat_messages(&mut self, messages: Vec<super::types::ChatMessage>) {
        self.chat_messages = messages;
    }

    /// Synchronizes an updated comment thread into this actor so snapshots never regress replies/status.
    pub fn sync_comment_thread(&mut self, thread: super::comments::CommentThread) {
        self.comment_threads.insert(thread.id.clone(), thread);
    }

    /// Synchronizes this actor with an authoritative commit made through `CollabSessionManager`
    /// (`apply_surgical_edit`, `MultiFileEdit`, or `RestoreRevision`) without discarding peer roles,
    /// track locks, or intervening oplog entries (`P0-10`).
    pub fn sync_from_external_commit(
        &mut self,
        mut files: BTreeMap<String, String>,
        composed_source: String,
        rev: u64,
        maybe_op: Option<super::types::OpLogRecord>,
    ) {
        if !files.contains_key("main.tona") {
            files.insert(String::from("main.tona"), composed_source.clone());
        }
        self.files = files;
        self.source = composed_source;
        self.full_source_hash = super::compute_sha256_hex(&self.source);
        self.tree_hash = super::span_ot_dag::compute_tree_sha256(&self.files);
        self.server_rev = rev;
        let dag = self.revision_dag.get_or_insert_with(|| {
            super::span_ot_dag::MultiFileRevisionDag::new(self.files.clone())
        });
        let parent_rev = (dag.head_rev_id != rev).then_some(dag.head_rev_id);
        dag.nodes.insert(
            rev,
            super::span_ot_dag::RevisionDagNode {
                rev_id: rev,
                parent_rev_id: parent_rev,
                branch_name: dag.active_branch.clone(),
                files_snapshot: self.files.clone(),
                tree_hash: self.tree_hash.clone(),
                applied_edit: None,
            },
        );
        dag.head_rev_id = rev;
        dag.advance_next_rev_id_past(rev);
        if let Some(op_rec) = maybe_op {
            self.oplog.push(op_rec);
            if self.oplog.len() > super::types::MAX_REVISION_HISTORY {
                let excess = self.oplog.len() - super::types::MAX_REVISION_HISTORY;
                self.oplog.drain(0..excess);
            }
        }
    }

    /// Builds `OpLogRecord`s for a `RestoreRevision` commit across primary and secondary restored files (`H5`).
    #[must_use]
    pub fn build_restore_oplog_records(
        params: &RestoreOplogParams<'_>,
    ) -> Vec<super::types::OpLogRecord> {
        let make_rec = |path: &str, old_len: usize, new_src: &str| {
            let p = super::types::TextSpanPatch::for_file(path, 0, old_len, new_src);
            super::types::OpLogRecord {
                op_id: String::from(params.desc),
                author: String::from(params.peer_id),
                base_rev: params.next_rev.saturating_sub(1),
                relative_path: String::from(path),
                committed_rev: params.next_rev,
                op: super::types::CollabIntentOp::EditCodeSpan {
                    patch: p.clone(),
                    target_track_id: None,
                },
                committed_patch: Some(p),
                full_source_hash: String::from(params.full_source_hash),
                timestamp_unix_ms: params.now_ms,
            }
        };
        let mut ops = alloc::vec![make_rec(
            params.primary_rel_path,
            params.primary_old_len,
            params.primary_restored,
        )];
        for (path, new_src) in params.new_files {
            if path == params.primary_rel_path {
                continue;
            }
            let old_src = params.prev_files.get(path).map_or("", String::as_str);
            if old_src != new_src.as_str() {
                ops.push(make_rec(path, old_src.len(), new_src));
            }
        }
        ops
    }

    /// Appends an externally committed [`super::types::OpLogRecord`] to `oplog` (used by multi-file restores).
    pub fn push_external_oplog_record(&mut self, op_rec: super::types::OpLogRecord) {
        self.oplog.push(op_rec);
        if self.oplog.len() > super::types::MAX_REVISION_HISTORY {
            let excess = self.oplog.len() - super::types::MAX_REVISION_HISTORY;
            self.oplog.drain(0..excess);
        }
    }

    /// Restores a [`SessionActor`] from a persisted [`super::types::SessionSnapshotRecord`].
    #[must_use]
    pub fn from_snapshot_record(
        record: super::types::SessionSnapshotRecord,
        storage: Option<super::SessionStorageBackend>,
    ) -> Self {
        let files = record.files();
        let source = if files.len() > 1 {
            let main_src = files
                .get("main.tona")
                .map_or(record.source.as_str(), String::as_str);
            super::span_ot_dag::recompose_workspace_source_from_files(&files, main_src)
        } else {
            record.source
        };
        let tree_hash = super::span_ot_dag::compute_tree_sha256(&files);
        let mut oplog: Vec<super::types::OpLogRecord> = record
            .history
            .iter()
            .filter(|e| !(e.revision == 1 && e.author_peer_id == "system"))
            .map(|e| {
                let end = (e.edit_start_byte + e.replacement_len).min(e.source_snapshot.len());
                let repl = e
                    .source_snapshot
                    .get(e.edit_start_byte..end)
                    .unwrap_or("")
                    .to_string();
                let rel_path = if e.relative_path.trim().is_empty() {
                    String::from("main.tona")
                } else {
                    e.relative_path.clone()
                };
                let patch = super::types::TextSpanPatch::for_file(
                    rel_path.clone(),
                    e.edit_start_byte,
                    e.edit_end_byte,
                    repl,
                );
                super::types::OpLogRecord {
                    op_id: e.description.clone(),
                    author: e.author_peer_id.clone(),
                    base_rev: e.revision.saturating_sub(1),
                    relative_path: rel_path,
                    committed_rev: e.revision,
                    op: super::types::CollabIntentOp::EditCodeSpan {
                        patch: patch.clone(),
                        target_track_id: None,
                    },
                    committed_patch: Some(patch),
                    full_source_hash: e.sha256_hex.clone(),
                    timestamp_unix_ms: e.timestamp_unix_ms,
                }
            })
            .collect();
        if oplog.len() > MAX_OPLOG_ENTRIES {
            oplog.drain(0..(oplog.len() - MAX_OPLOG_ENTRIES));
        }
        let mut revision_dag = record.revision_dag;
        if let Some(ref mut dag) = revision_dag {
            dag.prune_to_max_nodes(super::types::MAX_REVISION_HISTORY);
        }
        Self {
            session_id: record.session_hash,
            title: record.title,
            server_rev: record.revision,
            full_source_hash: super::compute_sha256_hex(&source),
            source,
            files,
            tree_hash,
            oplog,
            history: record.history,
            comment_threads: record.comment_threads,
            chat_messages: record.chat_messages,
            revision_dag,
            peer_roles: record.peer_roles,
            track_locks: record.track_locks,
            agent_room_policy: record.agent_room_policy,
            local_audition_solo: BTreeMap::new(),
            storage,
            envelope_subscribers: Vec::new(),
            event_subscribers: Vec::new(),
        }
    }

    /// Session identifier (`#s=<id>`).
    #[must_use]
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Current authoritative server revision (`server_rev`).
    #[must_use]
    pub const fn server_rev(&self) -> u64 {
        self.server_rev
    }

    /// Alias for [`Self::server_rev`].
    #[must_use]
    pub const fn rev(&self) -> u64 {
        self.server_rev
    }

    /// Current authoritative `.tona` source code.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Full SHA-256 hex digest of [`Self::source`].
    #[must_use]
    pub fn full_source_hash(&self) -> &str {
        &self.full_source_hash
    }

    /// Multi-file lane workspace sources (`relative_path -> source`, `M13.7`).
    #[must_use]
    pub const fn files(&self) -> &BTreeMap<String, String> {
        &self.files
    }

    /// Deterministic SHA-256 tree digest across all `files` (`M13.7`).
    #[must_use]
    pub fn tree_hash(&self) -> &str {
        &self.tree_hash
    }

    /// Sequenced operation log records committed on this session.
    #[must_use]
    pub fn oplog(&self) -> &[super::types::OpLogRecord] {
        &self.oplog
    }

    /// Active per-peer [`SessionRole`] assignments.
    #[must_use]
    pub const fn peer_roles(&self) -> &BTreeMap<String, SessionRole> {
        &self.peer_roles
    }

    /// Active per-track `@user` ownership locks (`track_id -> "@user"`).
    #[must_use]
    pub const fn track_locks(&self) -> &BTreeMap<String, String> {
        &self.track_locks
    }

    /// Returns the effective [`SessionRole`] for `peer_id` (defaulting to [`SessionRole::Producer`] if unset).
    #[must_use]
    pub fn role_for_peer(&self, peer_id: &str) -> SessionRole {
        let norm = normalize_peer_handle(peer_id);
        self.peer_roles
            .get(&norm)
            .or_else(|| self.peer_roles.get(peer_id))
            .copied()
            .unwrap_or(SessionRole::Producer)
    }

    /// Assigns `role` to `peer_id` in the session's RBAC table and persists durably when backed by storage.
    pub fn register_peer_role(&mut self, peer_id: impl Into<String>, role: SessionRole) {
        let raw = peer_id.into();
        self.peer_roles.insert(normalize_peer_handle(&raw), role);
        if let Some(ref store) = self.storage
            && let Err(err) = store.save_session_atomic(&self.to_snapshot_record())
        {
            tracing::warn!(
                session_id = %self.session_id,
                error = %err,
                "Failed persisting peer_roles snapshot after register_peer_role"
            );
        }
    }

    /// Queries a peer's local-only `Independent Audition` solo state for `track_id`.
    #[must_use]
    pub fn is_track_soloed_locally(&self, peer_id: &str, track_id: &str) -> bool {
        let norm = normalize_peer_handle(peer_id);
        self.local_audition_solo
            .get(&(norm, String::from(track_id)))
            .is_some_and(|&soloed| soloed)
    }

    /// Subscribes a receiver channel to all outbound [`super::types::ServerEnvelope`]s.
    #[must_use]
    pub fn subscribe_envelopes(
        &mut self,
    ) -> std::sync::mpsc::Receiver<super::types::ServerEnvelope> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.envelope_subscribers.push(tx);
        rx
    }

    /// Subscribes a receiver channel to all outbound [`super::CollabServerEvent`]s.
    #[must_use]
    pub fn subscribe_events(&mut self) -> std::sync::mpsc::Receiver<super::CollabServerEvent> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.event_subscribers.push(tx);
        rx
    }

    fn broadcast_envelope(
        &mut self,
        env: &super::types::ServerEnvelope,
        ev: Option<&super::CollabServerEvent>,
    ) {
        self.envelope_subscribers
            .retain(|tx| matches!(tx.send(env.clone()), Ok(())));
        if let Some(event) = ev {
            self.event_subscribers
                .retain(|tx| matches!(tx.send(event.clone()), Ok(())));
        }
    }

    fn emit_reject(
        &mut self,
        op_id: String,
        reason: super::types::SessionRejectReason,
        message: String,
    ) -> super::types::ServerEnvelope {
        let env = super::types::ServerEnvelope::Reject {
            op_id: op_id.clone(),
            reason: reason.clone(),
            message: message.clone(),
        };
        let ev = super::CollabServerEvent::Reject {
            op_id,
            reason,
            message,
        };
        self.broadcast_envelope(&env, Some(&ev));
        env
    }

    /// Builds a [`super::types::SessionSnapshotRecord`] directly from authoritative in-memory state.
    #[must_use]
    pub fn to_snapshot_record(&self) -> super::types::SessionSnapshotRecord {
        let disk_rec =
            self.storage
                .as_ref()
                .and_then(|s| match s.load_session(&self.session_id) {
                    Ok(rec) => rec,
                    Err(err) => {
                        tracing::warn!(
                            session_id = %self.session_id,
                            error = %err,
                            "Failed to load persisted baseline record in SessionActor::to_snapshot_record"
                        );
                        None
                    }
                });
        let mut comment_threads = disk_rec
            .as_ref()
            .map_or_else(BTreeMap::new, |r| r.comment_threads.clone());
        let comment_rank = |t: &super::comments::CommentThread| -> (usize, usize, u64) {
            let last_ts = t.messages.last().map_or(0, |m| m.timestamp_ms);
            let resolved = usize::from(t.status == super::comments::CommentStatus::Resolved);
            (t.messages.len(), resolved, last_ts)
        };
        for (k, v) in &self.comment_threads {
            let replace = comment_threads
                .get(k)
                .is_none_or(|disk_t| comment_rank(v) > comment_rank(disk_t));
            if replace {
                comment_threads.insert(k.clone(), v.clone());
            }
        }
        let mut chat_messages = disk_rec
            .as_ref()
            .map_or_else(Vec::new, |r| r.chat_messages.clone());
        for msg in &self.chat_messages {
            if !chat_messages.iter().any(|existing| existing.id == msg.id) {
                chat_messages.push(msg.clone());
            }
        }
        chat_messages.sort_by_key(|m| m.timestamp_ms);
        if chat_messages.len() > super::types::MAX_CHAT_MESSAGES {
            let excess = chat_messages.len() - super::types::MAX_CHAT_MESSAGES;
            chat_messages.drain(0..excess);
        }
        let sample_cas_refs = disk_rec
            .as_ref()
            .map_or_else(BTreeMap::new, |r| r.sample_cas_refs.clone());
        let agent_room_policy = disk_rec.as_ref().map_or(self.agent_room_policy, |r| {
            self.agent_room_policy.stricter(r.agent_room_policy)
        });
        let title = if self.title == super::types::DEFAULT_SESSION_TITLE
            && let Some(ref rec) = disk_rec
            && !rec.title.trim().is_empty()
            && rec.title != super::types::DEFAULT_SESSION_TITLE
        {
            rec.title.clone()
        } else {
            self.title.clone()
        };
        let history = if self.history.is_empty() {
            disk_rec
                .as_ref()
                .map_or_else(Vec::new, |r| r.history.clone())
        } else {
            self.history.clone()
        };
        let mut dag = self
            .revision_dag
            .clone()
            .unwrap_or_else(|| super::span_ot_dag::MultiFileRevisionDag::new(self.files.clone()));
        if let Some(head) = dag.nodes.get_mut(&dag.head_rev_id) {
            head.files_snapshot.clone_from(&self.files);
            head.tree_hash.clone_from(&self.tree_hash);
        }
        dag.prune_to_max_nodes(super::types::MAX_REVISION_HISTORY);
        super::types::SessionSnapshotRecord {
            session_hash: self.session_id.clone(),
            title,
            revision: self.server_rev,
            sha256_hex: self.full_source_hash.clone(),
            source: self.source.clone(),
            updated_at_unix_ms: super::current_unix_ms(),
            history,
            comment_threads,
            chat_messages,
            revision_dag: Some(dag),
            sample_cas_refs,
            track_locks: self.track_locks.clone(),
            peer_roles: self.peer_roles.clone(),
            agent_room_policy,
        }
    }

    fn emit_governance(&mut self, op_id: String, author: String) -> super::types::ServerEnvelope {
        if let Some(ref store) = self.storage
            && let Err(err) = store.save_session_atomic(&self.to_snapshot_record())
        {
            eprintln!("[SessionActor] Governance snapshot save warning: {err}");
        }
        let env = super::types::ServerEnvelope::GovernanceUpdated {
            op_id: op_id.clone(),
            author: author.clone(),
            server_rev: self.server_rev,
            peer_roles: self.peer_roles.clone(),
            track_locks: self.track_locks.clone(),
        };
        let ev = super::CollabServerEvent::GovernanceUpdated {
            op_id,
            author,
            server_rev: self.server_rev,
            peer_roles: self.peer_roles.clone(),
            track_locks: self.track_locks.clone(),
        };
        self.broadcast_envelope(&env, Some(&ev));
        env
    }

    fn resolve_target_path(&self, record: &mut super::types::OpLogRecord) -> String {
        use super::types::CollabIntentOp;
        if let CollabIntentOp::EditCodeSpan { ref mut patch, .. } = record.op {
            if !patch.relative_path.trim().is_empty() && patch.relative_path.trim() != "main.tona" {
                record.relative_path = String::from(patch.relative_path.trim());
                return record.relative_path.clone();
            }
            if !record.relative_path.trim().is_empty() && record.relative_path.trim() != "main.tona"
            {
                patch.relative_path = String::from(record.relative_path.trim());
                return patch.relative_path.clone();
            }
            return String::from("main.tona");
        }
        if !record.relative_path.trim().is_empty() && record.relative_path.trim() != "main.tona" {
            return String::from(record.relative_path.trim());
        }
        let track_opt = match &record.op {
            CollabIntentOp::SetDeviceParam { track_id, .. }
            | CollabIntentOp::EditClip { track_id, .. }
            | CollabIntentOp::SetStep { track_id, .. }
            | CollabIntentOp::SetMixRow { track_id, .. }
            | CollabIntentOp::DeleteTrack { track_id } => Some(track_id.as_str()),
            _ => None,
        };
        if let Some(tid) = track_opt {
            let lane_file = format!("tracks/{tid}.tona");
            if self.files.contains_key(&lane_file) {
                record.relative_path.clone_from(&lane_file);
                return lane_file;
            }
        }
        String::from("main.tona")
    }

    /// Sequences, role-checks, rebases, persists, and broadcasts an incoming [`super::types::OpLogRecord`] (`M8.2`, `M8.5`, `M13.7`).
    pub fn submit_op(&mut self, record: super::types::OpLogRecord) -> super::types::ServerEnvelope {
        self.submit_op_with_role(record, None)
    }

    /// Sequences an incoming [`super::types::OpLogRecord`] enforcing the least-privileged role
    /// between `caller_role` (from HTTP/WS auth) and any explicitly registered session peer role (`C2`, `H1`, `H2`).
    pub fn submit_op_with_role(
        &mut self,
        mut record: super::types::OpLogRecord,
        caller_role: Option<SessionRole>,
    ) -> super::types::ServerEnvelope {
        use super::types::{
            CollabIntentOp, MAX_REVISION_HISTORY, ServerEnvelope, ServerOpCommitted,
            SessionRejectReason, SessionRevisionEntry,
        };

        let target_path = self.resolve_target_path(&mut record);
        let current_file_source = self.files.get(&target_path).cloned().unwrap_or_else(|| {
            if target_path == "main.tona" {
                self.source.clone()
            } else {
                String::new()
            }
        });

        let norm_author = normalize_peer_handle(&record.author);
        let explicit_registered = self
            .peer_roles
            .get(&norm_author)
            .or_else(|| self.peer_roles.get(&record.author))
            .copied();
        let role = [caller_role, explicit_registered]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(SessionRole::Producer);
        if let CollabIntentOp::EditCodeSpan { ref mut patch, .. } = record.op {
            let mut rebased = super::span_ot_dag::rebase_patch_against_oplog(
                patch,
                record.base_rev,
                self.server_rev,
                &self.oplog,
            );
            let can_clamp = rebased.start_byte <= rebased.end_byte
                && (rebased.end_byte <= current_file_source.len()
                    || record.base_rev < self.server_rev);
            if can_clamp {
                rebased.start_byte =
                    clamp_floor_char_boundary(&current_file_source, rebased.start_byte);
                rebased.end_byte = clamp_ceil_char_boundary(&current_file_source, rebased.end_byte)
                    .max(rebased.start_byte);
            }
            *patch = rebased;
            record.base_rev = self.server_rev;
        }
        if let Err((reason, message)) = authorize_session_op_with_session_source(
            &record.author,
            role,
            &record.op,
            &current_file_source,
            &self.source,
            &self.track_locks,
        ) {
            return self.emit_reject(record.op_id, reason, message);
        }

        match &record.op {
            CollabIntentOp::SetPeerRole {
                target_peer_id,
                role: target_role,
            } => {
                self.peer_roles
                    .insert(normalize_peer_handle(target_peer_id), *target_role);
                return self.emit_governance(record.op_id, record.author);
            }
            CollabIntentOp::SetTrackLock { track_id, owner } => {
                self.track_locks
                    .retain(|k, _| !k.eq_ignore_ascii_case(track_id));
                if let Some(owner_str) = owner {
                    self.track_locks
                        .insert(track_id.clone(), format_at_handle(owner_str));
                }
                return self.emit_governance(record.op_id, record.author);
            }
            CollabIntentOp::SetTrackSolo { track_id, solo } => {
                self.local_audition_solo.insert(
                    (normalize_peer_handle(&record.author), track_id.clone()),
                    *solo,
                );
                let env = ServerEnvelope::LocalAuditionUpdated {
                    op_id: record.op_id.clone(),
                    peer_id: record.author.clone(),
                    track_id: track_id.clone(),
                    solo: *solo,
                    server_rev: self.server_rev,
                };
                let ev = super::CollabServerEvent::LocalAuditionUpdated {
                    op_id: record.op_id,
                    peer_id: record.author,
                    track_id: track_id.clone(),
                    solo: *solo,
                    server_rev: self.server_rev,
                };
                self.broadcast_envelope(&env, Some(&ev));
                return env;
            }
            CollabIntentOp::LaunchScene { section_name, .. } => {
                let ev = super::CollabServerEvent::TransportUpdated {
                    current_beat: 0.0,
                    active_section: Some(section_name.clone()),
                    triggered_by: record.author.clone(),
                };
                let env = ServerEnvelope::GovernanceUpdated {
                    op_id: record.op_id,
                    author: record.author,
                    server_rev: self.server_rev,
                    peer_roles: self.peer_roles.clone(),
                    track_locks: self.track_locks.clone(),
                };
                self.broadcast_envelope(&env, Some(&ev));
                return env;
            }
            _ => {}
        }

        let mut patch = match super::span_ot_dag::lower_intent_or_rebase_patch(
            &current_file_source,
            record.base_rev,
            self.server_rev,
            &self.oplog,
            &record.op,
        ) {
            Ok(p) => p,
            Err(details) => {
                return self.emit_reject(
                    record.op_id,
                    SessionRejectReason::InvalidOperation {
                        details: details.clone(),
                    },
                    details,
                );
            }
        };
        patch.relative_path.clone_from(&target_path);

        let new_file_source = match patch.apply(&current_file_source) {
            Ok(s) => s,
            Err(details) => {
                return self.emit_reject(
                    record.op_id,
                    SessionRejectReason::InvalidOperation {
                        details: details.clone(),
                    },
                    details,
                );
            }
        };

        let next_rev = self.server_rev + 1;
        let file_sha = super::compute_sha256_hex(&new_file_source);
        let now_ms = super::current_unix_ms();
        let rev_entry = SessionRevisionEntry {
            revision: next_rev,
            sha256_hex: file_sha,
            author_peer_id: record.author.clone(),
            timestamp_unix_ms: now_ms,
            description: record.op_id.clone(),
            relative_path: target_path.clone(),
            edit_start_byte: patch.start_byte,
            edit_end_byte: patch.end_byte,
            replacement_len: patch.replacement_text.len(),
            source_snapshot: new_file_source.clone(),
            jj_change_id: String::new(),
            jj_commit_id: String::new(),
            jj_unified_diff: String::new(),
        };

        if let Some(ref store) = self.storage
            && let Err(details) = store.append_wal_entry(&self.session_id, &rev_entry)
        {
            return self.emit_reject(
                record.op_id,
                SessionRejectReason::InvalidOperation {
                    details: details.clone(),
                },
                details,
            );
        }

        self.files
            .insert(target_path.clone(), new_file_source.clone());
        if self.files.len() > 1 || target_path != "main.tona" {
            let fallback_main = self
                .files
                .get("main.tona")
                .cloned()
                .unwrap_or_else(|| self.source.clone());
            self.source = super::span_ot_dag::recompose_workspace_source_from_files(
                &self.files,
                &fallback_main,
            );
        } else {
            self.source = new_file_source;
        }
        let next_full_hash = super::compute_sha256_hex(&self.source);
        self.server_rev = next_rev;
        self.full_source_hash.clone_from(&next_full_hash);
        self.tree_hash = super::span_ot_dag::compute_tree_sha256(&self.files);
        let dag = self.revision_dag.get_or_insert_with(|| {
            super::span_ot_dag::MultiFileRevisionDag::new(self.files.clone())
        });
        dag.record_external_commit(
            next_rev,
            self.files.clone(),
            Some(super::span_ot_dag::MultiFileSurgicalEdit {
                peer_id: record.author.clone(),
                base_revision: record.base_rev,
                relative_file_path: target_path.clone(),
                start_byte: patch.start_byte,
                end_byte: patch.end_byte,
                replacement_text: patch.replacement_text.clone(),
                timestamp_us: now_ms.saturating_mul(1_000),
            }),
            MAX_REVISION_HISTORY,
        );
        self.history.push(rev_entry);
        if self.history.len() > MAX_REVISION_HISTORY {
            self.history
                .drain(0..(self.history.len() - MAX_REVISION_HISTORY));
        }

        record.relative_path.clone_from(&target_path);
        record.committed_rev = next_rev;
        record.committed_patch = Some(patch.clone());
        record.full_source_hash.clone_from(&next_full_hash);
        record.timestamp_unix_ms = now_ms;
        self.oplog.push(record.clone());
        if self.oplog.len() > MAX_OPLOG_ENTRIES {
            self.oplog.drain(0..(self.oplog.len() - MAX_OPLOG_ENTRIES));
        }

        if let Some(ref store) = self.storage
            && let Err(err) = store.save_session_atomic(&self.to_snapshot_record())
        {
            eprintln!("[SessionActor] Snapshot persistence warning: {err}");
        }

        let committed = ServerOpCommitted {
            rev: next_rev,
            op_id: record.op_id,
            author: record.author,
            relative_path: target_path,
            patch,
            full_source_hash: next_full_hash,
        };
        let env = ServerEnvelope::OpCommitted(committed.clone());
        let ev = super::CollabServerEvent::ServerOpCommitted(committed);
        self.broadcast_envelope(&env, Some(&ev));
        env
    }
}
