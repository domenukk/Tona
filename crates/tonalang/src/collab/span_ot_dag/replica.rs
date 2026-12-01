//! Connected client replica (`CollabClientReplica`) applying broadcast patches and verifying SHA-256 convergence.

use super::{
    BTreeMap, ServerEnvelope, SessionRejectReason, String, Vec, clean_rel_path, compute_sha256_hex,
    compute_tree_sha256, format,
};

/// Connected client replica synchronizing committed patches (`M8.2`, `M13.7`).
#[derive(Debug, Clone)]
pub struct CollabClientReplica {
    /// Client peer identifier or `@handle`.
    pub peer_id: String,
    /// Latest confirmed server revision applied by this client replica.
    pub rev: u64,
    /// Local `"main.tona"` document text synchronized via committed patches.
    pub source: String,
    /// Full SHA-256 hex digest of the most recently updated file / `source`.
    pub full_source_hash: String,
    /// Multi-file lane workspace sources (`relative_path -> source`, `M13.7`).
    pub files: BTreeMap<String, String>,
    /// Deterministic SHA-256 tree digest across all `files` (`M13.7`).
    pub tree_hash: String,
    /// Ordered list of committed `op_id`s applied by this replica.
    pub applied_op_ids: Vec<String>,
    /// Most recent rejection received by this replica, if any.
    pub last_rejection: Option<(String, SessionRejectReason, String)>,
}

impl CollabClientReplica {
    /// Creates a new [`CollabClientReplica`] initialized at `initial_rev` and `initial_source`.
    #[must_use]
    pub fn new(
        peer_id: impl Into<String>,
        initial_rev: u64,
        initial_source: impl Into<String>,
    ) -> Self {
        let source = initial_source.into();
        let mut files = BTreeMap::new();
        files.insert(String::from("main.tona"), source);
        Self::with_files(peer_id, initial_rev, files)
    }

    /// Creates a new [`CollabClientReplica`] initialized with a multi-file lane workspace (`M13.7`).
    #[must_use]
    pub fn with_files(
        peer_id: impl Into<String>,
        initial_rev: u64,
        mut files: BTreeMap<String, String>,
    ) -> Self {
        let main_src = files.get("main.tona").cloned().unwrap_or_else(String::new);
        files
            .entry(String::from("main.tona"))
            .or_insert_with(|| main_src.clone());
        let source = super::recompose_workspace_source_from_files(&files, &main_src);
        let full_source_hash = compute_sha256_hex(&source);
        let tree_hash = compute_tree_sha256(&files);
        Self {
            peer_id: peer_id.into(),
            rev: initial_rev,
            source,
            full_source_hash,
            files,
            tree_hash,
            applied_op_ids: Vec::new(),
            last_rejection: None,
        }
    }

    /// Applies an outbound [`ServerEnvelope`] to this client replica and verifies SHA-256 convergence.
    /// # Errors
    /// Returns an error string if a committed patch fails to apply or the resulting SHA-256 hash diverges.
    pub fn apply_envelope(&mut self, envelope: &ServerEnvelope) -> Result<(), String> {
        match envelope {
            ServerEnvelope::OpCommitted(committed) => {
                if committed.rev <= self.rev {
                    return Ok(());
                }
                let p_rel = committed.patch.relative_path.trim();
                let rel_path = if !p_rel.is_empty() && p_rel != "main.tona" {
                    p_rel
                } else {
                    clean_rel_path(&committed.relative_path)
                };
                let fallback = if rel_path == "main.tona" {
                    &self.source
                } else {
                    ""
                };
                let cur_src = self.files.get(rel_path).map_or(fallback, String::as_str);
                let updated = committed.patch.apply(cur_src)?;
                let file_hash = compute_sha256_hex(&updated);
                self.files.insert(String::from(rel_path), updated.clone());
                if self.files.len() > 1 {
                    self.source =
                        super::recompose_workspace_source_from_files(&self.files, &self.source);
                } else if rel_path == "main.tona" {
                    self.source = updated;
                }
                let recomposed_hash = compute_sha256_hex(&self.source);
                self.tree_hash = compute_tree_sha256(&self.files);
                if recomposed_hash != committed.full_source_hash
                    && file_hash != committed.full_source_hash
                    && self.tree_hash != committed.full_source_hash
                {
                    return Err(format!(
                        "Client '{}' SHA-256 mismatch at rev {} on '{}': expected {}, got {}",
                        self.peer_id,
                        committed.rev,
                        rel_path,
                        committed.full_source_hash,
                        recomposed_hash
                    ));
                }
                self.rev = committed.rev;
                self.full_source_hash = recomposed_hash;
                self.applied_op_ids.push(committed.op_id.clone());
                Ok(())
            }
            ServerEnvelope::Reject {
                op_id,
                reason,
                message,
            } => {
                self.last_rejection = Some((op_id.clone(), reason.clone(), message.clone()));
                Ok(())
            }
            ServerEnvelope::GovernanceUpdated { .. }
            | ServerEnvelope::LocalAuditionUpdated { .. } => Ok(()),
        }
    }

    /// Applies a WebSocket [`super::super::CollabServerEvent`] (`SessionState`, `EditApplied`, `ServerOpCommitted`, `Reject`) (`M13.7`).
    /// # Errors
    /// Returns an error string if a committed patch fails to apply or diverges.
    pub fn apply_server_event(
        &mut self,
        event: &super::super::CollabServerEvent,
    ) -> Result<(), String> {
        match event {
            super::super::CollabServerEvent::SessionState { session } => {
                self.rev = session.revision;
                self.source.clone_from(&session.source);
                self.full_source_hash.clone_from(&session.sha256_hex);
                if !session.files.is_empty() {
                    self.files.clone_from(&session.files);
                }
                self.files
                    .entry(String::from("main.tona"))
                    .or_insert_with(|| session.source.clone());
                self.tree_hash = compute_tree_sha256(&self.files);
                Ok(())
            }
            super::super::CollabServerEvent::ServerOpCommitted(c) => {
                self.apply_envelope(&ServerEnvelope::OpCommitted(c.clone()))
            }
            super::super::CollabServerEvent::EditApplied {
                relative_path,
                revision,
                sha256_hex,
                description,
                source,
                ..
            } => {
                if *revision <= self.rev {
                    return Ok(());
                }
                let rel = clean_rel_path(relative_path);
                self.files.insert(String::from(rel), source.clone());
                if self.files.len() > 1 || rel != "main.tona" {
                    self.source =
                        super::recompose_workspace_source_from_files(&self.files, &self.source);
                    self.full_source_hash = compute_sha256_hex(&self.source);
                } else {
                    self.source.clone_from(source);
                    self.full_source_hash.clone_from(sha256_hex);
                }
                self.rev = *revision;
                self.tree_hash = compute_tree_sha256(&self.files);
                self.applied_op_ids.push(description.clone());
                Ok(())
            }
            super::super::CollabServerEvent::Reject {
                op_id,
                reason,
                message,
            } => {
                self.last_rejection = Some((op_id.clone(), reason.clone(), message.clone()));
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Drains all available [`ServerEnvelope`]s from `rx` and applies them in sequence.
    /// # Errors
    /// Returns an error string if any committed envelope fails to apply or diverges.
    pub fn drain_inbox(
        &mut self,
        rx: &std::sync::mpsc::Receiver<ServerEnvelope>,
    ) -> Result<usize, String> {
        let mut count = 0usize;
        while let Ok(env) = rx.try_recv() {
            self.apply_envelope(&env)?;
            count += 1;
        }
        Ok(count)
    }
}
