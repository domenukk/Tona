//! Collaborative RBAC dispatch and OS-CSPRNG `CapabilityToken` verification.

use super::{
    CollabClientMessage, CollabServerEvent, CollabSessionManager, MultiFileSurgicalEdit,
    RevisionDagNode, SNAPSHOT_CHECKPOINT_INTERVAL, SessionRevisionEntry, SessionRole,
    SurgicalSpanEditOp, TransportSyncMode, compute_sha256_hex, current_unix_ms,
    default_relative_path, normalize_session_hash,
};

const GLOBAL_CAS_BLOBS_SUBDIR: &str = "blobs";

impl CollabSessionManager {
    fn check_jammer_destructive_surgical_edit(
        &self,
        session_hash: &str,
        op: &SurgicalSpanEditOp,
    ) -> bool {
        let norm_hash = normalize_session_hash(session_hash);
        let rel_path = op.relative_path();
        let target_path = if rel_path.trim().is_empty() {
            "main.tona"
        } else {
            rel_path.trim()
        };
        match self.with_session(&norm_hash, |session| {
            let old_src = session.files.get(target_path).map_or_else(
                || {
                    if target_path == "main.tona" {
                        session.source.as_str()
                    } else {
                        ""
                    }
                },
                String::as_str,
            );
            let is_initial_override = session.revision == 1
                && session.history.len() == 1
                && session.history[0].author_peer_id == "system"
                && op.base_revision == 0;
            let eff_rev = if is_initial_override {
                0
            } else {
                session.revision
            };
            let (raw_start, raw_end) = match super::super::rebase_span_for_file_against_history(
                target_path,
                op.start_byte,
                op.end_byte,
                op.base_revision,
                eff_rev,
                &session.history,
            ) {
                Ok(span) => span,
                Err(err) => {
                    tracing::debug!(
                        session_hash = %norm_hash,
                        error = %err,
                        "Rebase failed during Jammer destructive surgical check; inspecting raw span"
                    );
                    (op.start_byte, op.end_byte)
                }
            };
            let safe_start = super::super::clamp_floor_char_boundary(old_src, raw_start);
            let safe_end =
                super::super::clamp_ceil_char_boundary(old_src, raw_end).max(safe_start);
            super::super::is_destructive_ast_deletion(
                old_src,
                safe_start,
                safe_end,
                &op.replacement_text,
            )
        }) {
            Ok(destructive) => destructive,
            Err(err) => {
                tracing::debug!(
                    session_hash = %norm_hash,
                    error = %err,
                    "Skipped Jammer destructive edit check on uninitialized session"
                );
                false
            }
        }
    }

    fn check_jammer_destructive_multi_file_edit(
        &self,
        session_hash: &str,
        edit: &MultiFileSurgicalEdit,
    ) -> bool {
        let norm_hash = normalize_session_hash(session_hash);
        let target_path = if edit.relative_file_path.trim().is_empty() {
            "main.tona"
        } else {
            edit.relative_file_path.trim()
        };
        match self.with_session(&norm_hash, |session| {
            let old_src = session.files.get(target_path).map_or_else(
                || {
                    if target_path == "main.tona" {
                        session.source.as_str()
                    } else {
                        ""
                    }
                },
                String::as_str,
            );
            let (rebased_start, rebased_end) =
                super::super::role_locks::compute_rebased_span_for_multi_file_edit(session, edit);
            super::super::is_destructive_ast_deletion(
                old_src,
                rebased_start,
                rebased_end,
                &edit.replacement_text,
            )
        }) {
            Ok(destructive) => destructive,
            Err(err) => {
                tracing::debug!(
                    session_hash = %norm_hash,
                    error = %err,
                    "Skipped Jammer destructive multi-file check on uninitialized session"
                );
                false
            }
        }
    }

    /// Role-checked entry point for [`CollabClientMessage`] (`Track AP.2`, `M39.10`, `P1-1`).
    /// # Errors
    /// Returns an error string if session state lock or persistence fails.
    pub fn handle_role_checked_client_message(
        &self,
        session_hash: &str,
        role: SessionRole,
        mut msg: CollabClientMessage,
    ) -> Result<CollabServerEvent, String> {
        match &mut msg {
            CollabClientMessage::Join { title, .. } if !role.can_write_ast() => {
                *title = None;
            }
            CollabClientMessage::SetTransportSyncMode { mode, .. }
                if !role.can_write_ast() && *mode != TransportSyncMode::IndependentAudition =>
            {
                return Ok(CollabServerEvent::PermissionDenied {
                    role,
                    reason: format!(
                        "Role {role:?} may only switch to IndependentAudition transport mode"
                    ),
                });
            }
            CollabClientMessage::RestoreRevision { .. }
                if !role.can_manage_roles_and_delete_tracks() =>
            {
                return Ok(CollabServerEvent::PermissionDenied {
                    role,
                    reason: format!(
                        "Role {role:?} is not permitted to restore historical revisions"
                    ),
                });
            }
            CollabClientMessage::SurgicalEdit { op } | CollabClientMessage::TouchEnd { op }
                if role.is_jammer()
                    && self.check_jammer_destructive_surgical_edit(session_hash, op) =>
            {
                return Ok(CollabServerEvent::PermissionDenied {
                    role,
                    reason: format!(
                        "Role {role:?} is not permitted to perform destructive AST deletion"
                    ),
                });
            }
            CollabClientMessage::MultiFileEdit { edit }
                if role.is_jammer()
                    && self.check_jammer_destructive_multi_file_edit(session_hash, edit) =>
            {
                return Ok(CollabServerEvent::PermissionDenied {
                    role,
                    reason: format!(
                        "Role {role:?} is not permitted to perform destructive AST deletion"
                    ),
                });
            }
            CollabClientMessage::SurgicalEdit { .. }
            | CollabClientMessage::MultiFileEdit { .. }
            | CollabClientMessage::TouchStart { .. }
            | CollabClientMessage::TouchMove { .. }
            | CollabClientMessage::TouchEnd { .. }
            | CollabClientMessage::CreateSnapshot { .. }
            | CollabClientMessage::LiveSeek { .. }
            | CollabClientMessage::JumpToSection { .. }
            | CollabClientMessage::MorphToSection { .. }
            | CollabClientMessage::PunchInFx { .. }
            | CollabClientMessage::SliderSlidie { .. }
            | CollabClientMessage::BroadcastTransportKeyframe { .. }
            | CollabClientMessage::TimingSync { .. }
            | CollabClientMessage::RemoteVstCommand { .. }
            | CollabClientMessage::SampleCasPublished { .. }
                if !role.can_write_ast() =>
            {
                return Ok(CollabServerEvent::PermissionDenied {
                    role,
                    reason: format!("Role {role:?} is not permitted to mutate session AST"),
                });
            }
            CollabClientMessage::SubmitOp { record }
                if !role.can_write_ast()
                    && !matches!(record.op, super::super::CollabIntentOp::SetTrackSolo { .. }) =>
            {
                return Ok(CollabServerEvent::PermissionDenied {
                    role,
                    reason: format!("Role {role:?} cannot submit mutating operations"),
                });
            }
            CollabClientMessage::CreateCommentPin { .. }
            | CollabClientMessage::ReplyCommentThread { .. }
            | CollabClientMessage::ResolveCommentThread { .. }
            | CollabClientMessage::SendChatMessage { .. }
                if !role.can_post_comment() =>
            {
                return Ok(CollabServerEvent::PermissionDenied {
                    role,
                    reason: format!(
                        "Role {role:?} is not permitted to post or modify comments or chat"
                    ),
                });
            }
            _ => {}
        }
        self.handle_client_message_with_role(session_hash, Some(role), msg)
    }

    pub(super) fn handle_sample_cas_published_checked(
        &self,
        norm_hash: &str,
        session_id: Option<String>,
        logical_path: String,
        sha256_hex: String,
        byte_len: usize,
        peer_id: String,
    ) -> Result<CollabServerEvent, String> {
        const SHA256_HEX_LEN: usize = 64;
        let clean_path = logical_path.trim();
        let clean_sha = sha256_hex.trim().to_ascii_lowercase();
        if clean_path.is_empty() {
            return Ok(CollabServerEvent::Error {
                message: String::from("sample_cas_published requires a non-empty logical_path"),
            });
        }
        if clean_sha.len() != SHA256_HEX_LEN || !clean_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(CollabServerEvent::Error {
                message: String::from(
                    "sample_cas_published requires a 64-character hex sha256_hex",
                ),
            });
        }
        if let Some(raw_sid) = session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && normalize_session_hash(raw_sid) != norm_hash
        {
            return Ok(CollabServerEvent::PermissionDenied {
                role: SessionRole::Producer,
                reason: String::from(
                    "Cross-session sample_cas_published rejected: session_id does not match connected session",
                ),
            });
        }
        let ev = CollabServerEvent::SampleCasPublished {
            session_id: String::from(norm_hash),
            logical_path: String::from(clean_path),
            sha256_hex: clean_sha.clone(),
            byte_len,
            peer_id: String::from(peer_id.trim()),
        };
        let cas_store_active = self
            .storage
            .storage_dir()
            .join(GLOBAL_CAS_BLOBS_SUBDIR)
            .is_dir();
        let (out_ev, record_opt) = self.with_ephemeral_session_mut(norm_hash, |session| {
            let already_authorized = session
                .sample_cas_refs
                .values()
                .any(|v| v.eq_ignore_ascii_case(&clean_sha));
            if already_authorized {
                session
                    .sample_cas_refs
                    .insert(String::from(clean_path), clean_sha);
                session.updated_at_unix_ms = current_unix_ms().max(session.updated_at_unix_ms);
                session.broadcast(&ev);
                return Ok((ev, Some(session.to_snapshot_record())));
            }
            if cas_store_active {
                return Ok((
                    CollabServerEvent::PermissionDenied {
                        role: SessionRole::Producer,
                        reason: String::from(
                            "CAS blob is not authorized for this session; upload via PUT /api/tona/blobs/<sha>?session_id=<id> first",
                        ),
                    },
                    None,
                ));
            }
            session.broadcast(&ev);
            Ok((ev, None))
        })?;
        if let Some(record) = record_opt {
            self.storage.save_session_atomic(&record)?;
        }
        Ok(out_ev)
    }

    /// Checks out a historical or alternate-take `rev_id` on the session's `revision_dag` (`Track T.2`),
    /// enforcing active track locks and `// role_lock:` directives for `peer_id` / `caller_role`.
    /// # Errors
    /// Returns an error string if the session/revision does not exist or a locked track would be modified.
    pub fn checkout_dag_revision_as_peer(
        &self,
        session_hash: &str,
        rev_id: u64,
        peer_id: &str,
        caller_role: Option<SessionRole>,
    ) -> Result<RevisionDagNode, String> {
        let norm_hash = normalize_session_hash(session_hash);
        let actor_state = self.get_actor(&norm_hash).map(|a| {
            let g = super::super::lock_unpoisoned(&a);
            (g.track_locks().clone(), g.peer_roles().clone())
        });
        let (node, record, sync_files, sync_src) =
            self.with_session_mut(&norm_hash, |session| {
                if let Some((ref actor_locks, ref actor_roles)) = actor_state {
                    for (k, v) in actor_locks {
                        session.track_locks.insert(k.clone(), v.clone());
                    }
                    for (k, v) in actor_roles {
                        session.peer_roles.insert(k.clone(), *v);
                    }
                }
                let target_node = session
                    .revision_dag
                    .nodes
                    .get(&rev_id)
                    .cloned()
                    .ok_or_else(|| format!("Revision {rev_id} not found in revision DAG"))?;
                let effective_role = caller_role.or_else(|| {
                    let norm_p = super::super::normalize_peer_handle(peer_id);
                    (!norm_p.is_empty()).then(|| {
                        session
                            .peer_roles
                            .get(&norm_p)
                            .or_else(|| session.peer_roles.get(peer_id))
                            .copied()
                    })?
                });
                if let Some(CollabServerEvent::Reject { message, .. }) =
                    super::super::role_locks::check_full_file_diff_track_locks(
                        session,
                        peer_id,
                        effective_role,
                        &session.files,
                        &target_node.files_snapshot,
                        "checkout_dag_revision",
                    )
                {
                    return Err(message);
                }
                let node = session.revision_dag.checkout_revision(rev_id)?.clone();
                session.files.clone_from(&node.files_snapshot);
                let fallback_main = session
                    .files
                    .get("main.tona")
                    .cloned()
                    .unwrap_or_else(|| session.source.clone());
                let fallback_sha = compute_sha256_hex(&fallback_main);
                super::super::recompose_session_source_from_files(
                    session,
                    &fallback_main,
                    &fallback_sha,
                );
                session.revision = rev_id;
                session.sync_lens_and_hot_reload_runtime();
                Ok((
                    node,
                    session.to_snapshot_record(),
                    session.files.clone(),
                    session.source.clone(),
                ))
            })?;
        if let Some(actor_arc) = self.get_actor(&norm_hash) {
            super::super::lock_unpoisoned(&actor_arc)
                .sync_from_external_commit(sync_files, sync_src, rev_id, None);
        }
        self.storage.save_session_atomic(&record)?;
        Ok(node)
    }

    /// Checks out a historical or alternate-take `rev_id` on the session's `revision_dag` (`Track T.2`).
    /// # Errors
    /// Returns an error string if the session or revision does not exist or modifies a locked track.
    pub fn checkout_dag_revision(
        &self,
        session_hash: &str,
        rev_id: u64,
    ) -> Result<RevisionDagNode, String> {
        self.checkout_dag_revision_as_peer(session_hash, rev_id, "", None)
    }

    pub(super) fn handle_restore_revision(
        &self,
        norm_hash: &str,
        peer_id: String,
        target_revision: u64,
        caller_role: Option<SessionRole>,
    ) -> Result<CollabServerEvent, String> {
        let actor_state = self.get_actor(norm_hash).map(|a| {
            let g = super::super::lock_unpoisoned(&a);
            (g.track_locks().clone(), g.peer_roles().clone())
        });
        let (ev, synced_actor_opt) = self.with_session_mut(norm_hash, |session| {
            if let Some((ref actor_locks, ref actor_roles)) = actor_state {
                for (k, v) in actor_locks {
                    session.track_locks.insert(k.clone(), v.clone());
                }
                for (k, v) in actor_roles {
                    session.peer_roles.insert(k.clone(), *v);
                }
            }
            let effective_role = caller_role.or_else(|| {
                let norm_p = super::super::normalize_peer_handle(&peer_id);
                (!norm_p.is_empty()).then(|| {
                    session
                        .peer_roles
                        .get(&norm_p)
                        .or_else(|| session.peer_roles.get(&peer_id))
                        .copied()
                })?
            });
            let history_entry = session
                .history
                .iter()
                .find(|h| h.revision == target_revision)
                .cloned();
            let dag_node = session.revision_dag.nodes.get(&target_revision).cloned();
            if history_entry.is_none() && dag_node.is_none() {
                return Err(format!(
                    "Revision {target_revision} not found in session history"
                ));
            }
            let entry_rel_path = history_entry
                .as_ref()
                .map(|h| h.relative_path.trim())
                .filter(|p| !p.is_empty())
                .map_or_else(default_relative_path, String::from);
            let old_file_source =
                session
                    .files
                    .get(&entry_rel_path)
                    .cloned()
                    .unwrap_or_else(|| {
                        if entry_rel_path == "main.tona" {
                            session.source.clone()
                        } else {
                            String::new()
                        }
                    });
            let prev_files = session.files.clone();
            let mut candidate_files = if let Some(ref node) = dag_node {
                node.files_snapshot.clone()
            } else {
                prev_files.clone()
            };
            let restored_file_source = history_entry
                .as_ref()
                .map(|h| h.source_snapshot.clone())
                .or_else(|| candidate_files.get(&entry_rel_path).cloned())
                .ok_or_else(|| {
                    format!("Revision {target_revision} has no snapshot for '{entry_rel_path}'")
                })?;
            candidate_files.insert(entry_rel_path.clone(), restored_file_source.clone());

            if let Some(reject_ev) = super::super::role_locks::check_full_file_diff_track_locks(
                session,
                &peer_id,
                effective_role,
                &prev_files,
                &candidate_files,
                "restore_revision",
            ) {
                session.broadcast(&reject_ev);
                return Ok((reject_ev, None));
            }
            if dag_node.is_some() {
                let _checked = session.revision_dag.checkout_revision(target_revision)?;
            }
            session.files = candidate_files;

            let prev_len = old_file_source.len();
            let next_rev = session.revision + 1;
            let file_sha = compute_sha256_hex(&restored_file_source);
            let now_ms = current_unix_ms();
            let desc = format!("Restored revision {target_revision}");
            let (jj_change_id, jj_commit_id, jj_unified_diff) = session
                .record_jj_revision_for_file(
                    &entry_rel_path,
                    &old_file_source,
                    &restored_file_source,
                    &desc,
                    now_ms,
                );
            let rev_entry = SessionRevisionEntry {
                revision: next_rev,
                sha256_hex: file_sha,
                author_peer_id: peer_id.clone(),
                timestamp_unix_ms: now_ms,
                description: desc.clone(),
                relative_path: entry_rel_path.clone(),
                edit_start_byte: 0,
                edit_end_byte: prev_len,
                replacement_len: restored_file_source.len(),
                source_snapshot: restored_file_source.clone(),
                jj_change_id,
                jj_commit_id,
                jj_unified_diff,
            };
            self.storage.append_wal_entry(norm_hash, &rev_entry)?;
            let fallback_main = session
                .files
                .get("main.tona")
                .cloned()
                .unwrap_or_else(|| session.source.clone());
            let fallback_sha = compute_sha256_hex(&fallback_main);
            super::super::recompose_session_source_from_files(
                session,
                &fallback_main,
                &fallback_sha,
            );
            session.revision = next_rev;
            session.updated_at_unix_ms = now_ms;
            session.sync_lens_and_hot_reload_runtime();
            let restore_ops = super::super::SessionActor::build_restore_oplog_records(
                &super::super::rbac_and_offline::RestoreOplogParams {
                    peer_id: &peer_id,
                    desc: &desc,
                    next_rev,
                    now_ms,
                    full_source_hash: &session.sha256_hex,
                    primary_rel_path: &entry_rel_path,
                    primary_old_len: prev_len,
                    primary_restored: &restored_file_source,
                    prev_files: &prev_files,
                    new_files: &session.files,
                },
            );
            super::super::append_dag_node_and_trim_history(
                session,
                next_rev,
                MultiFileSurgicalEdit {
                    peer_id,
                    base_revision: next_rev.saturating_sub(1),
                    relative_file_path: entry_rel_path,
                    start_byte: 0,
                    end_byte: prev_len,
                    replacement_text: restored_file_source,
                    timestamp_us: now_ms.saturating_mul(1_000),
                },
                rev_entry,
            );
            if session
                .revision
                .is_multiple_of(SNAPSHOT_CHECKPOINT_INTERVAL)
                || session.files.len() > 1
            {
                self.storage
                    .save_session_atomic(&session.to_snapshot_record())?;
            }
            let ev = CollabServerEvent::SessionState {
                session: Box::new(session.to_view()),
            };
            session.broadcast(&ev);
            Ok((
                ev,
                Some((
                    session.files.clone(),
                    session.source.clone(),
                    next_rev,
                    restore_ops,
                    session.title.clone(),
                    session.history.clone(),
                )),
            ))
        })?;
        if let Some((files, composed, rev, ops, title, history)) = synced_actor_opt
            && let Some(actor_arc) = self.get_actor(norm_hash)
        {
            let primary_op = ops.first().cloned();
            let mut actor = super::super::lock_unpoisoned(&actor_arc);
            actor.sync_from_external_commit(files, composed, rev, primary_op);
            for extra_op in ops.into_iter().skip(1) {
                actor.push_external_oplog_record(extra_op);
            }
            actor.sync_metadata(title, history);
        }
        Ok(ev)
    }

    /// Returns the process-scoped HMAC-SHA256 signing key for session [`super::super::CapabilityToken`]s (`M39.10`).
    #[must_use]
    pub fn capability_signing_secret() -> &'static [u8] {
        static SECRET: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        SECRET
            .get_or_init(|| {
                if let Some(s) = super::super::non_empty_collab_env("TONA_COLLAB_CAPABILITY_SECRET")
                {
                    return s.into_bytes();
                }
                let mut random_key = [0_u8; 32];
                #[cfg(unix)]
                let os_seeded = match std::fs::File::open("/dev/urandom")
                    .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut random_key))
                {
                    Ok(()) => true,
                    Err(err) => {
                        tracing::warn!(error = %err, "Failed reading /dev/urandom; falling back");
                        false
                    }
                };
                #[cfg(not(unix))]
                let os_seeded = false;
                if !os_seeded {
                    use std::hash::{BuildHasher as _, Hasher as _};
                    for chunk in random_key.chunks_mut(8) {
                        let word = std::collections::hash_map::RandomState::new()
                            .build_hasher()
                            .finish()
                            .to_le_bytes();
                        chunk.copy_from_slice(&word[..chunk.len()]);
                    }
                }
                random_key.to_vec()
            })
            .as_slice()
    }

    /// Mints an HMAC-SHA256 signed [`super::super::CapabilityToken`] for `session_hash` and `role` (`M39.10`).
    #[must_use]
    pub fn mint_capability_token(
        &self,
        session_hash: &str,
        role: SessionRole,
        ttl_secs: u64,
    ) -> super::super::CapabilityToken {
        let norm_hash = normalize_session_hash(session_hash);
        let expires = (current_unix_ms() / 1_000).saturating_add(ttl_secs.max(1));
        super::super::CapabilityToken::mint(
            Self::capability_signing_secret(),
            &norm_hash,
            role,
            expires,
        )
    }

    /// Verifies `token` against `session_hash`, returning the authorized [`SessionRole`] (`M39.10`).
    /// # Errors
    /// Returns an error string if the session hash mismatches, the token is expired, or the HMAC fails.
    pub fn verify_capability_token(
        &self,
        session_hash: &str,
        token: &super::super::CapabilityToken,
        now_unix_s: u64,
    ) -> Result<SessionRole, String> {
        let norm_hash = normalize_session_hash(session_hash);
        let tok_hash = normalize_session_hash(&token.session_hash);
        if tok_hash != norm_hash {
            return Err(format!(
                "CapabilityToken session mismatch ('{tok_hash}' != '{norm_hash}')"
            ));
        }
        token.verify(Self::capability_signing_secret(), now_unix_s)
    }

    /// Assigns an authoritative [`SessionRole`] to `peer_id` in `session_hash` (`M39.10`).
    /// # Errors
    /// Returns an error string if the session actor lock is poisoned.
    pub fn set_peer_session_role(
        &self,
        session_hash: &str,
        peer_id: &str,
        role: SessionRole,
    ) -> Result<(), String> {
        let actor_arc = self.session_actor(&normalize_session_hash(session_hash))?;
        actor_arc
            .lock()
            .map_err(|e| format!("SessionActor lock poisoned: {e}"))?
            .register_peer_role(peer_id, role);
        Ok(())
    }

    /// Queries the authoritative [`SessionRole`] registered for `peer_id` in `session_hash` (`M39.10`).
    /// # Errors
    /// Returns an error string if the session actor lock is poisoned.
    pub fn peer_session_role(
        &self,
        session_hash: &str,
        peer_id: &str,
    ) -> Result<SessionRole, String> {
        let actor_arc = self.session_actor(&normalize_session_hash(session_hash))?;
        let role = actor_arc
            .lock()
            .map_err(|e| format!("SessionActor lock poisoned: {e}"))?
            .role_for_peer(peer_id);
        Ok(role)
    }

    /// Extracts the acting `peer_id` from a [`CollabClientMessage`] when present (`M39.10`).
    #[must_use]
    pub fn message_peer_id(msg: &CollabClientMessage) -> Option<&str> {
        super::super::ws::client_message_peer_id(msg)
    }

    /// Authenticates an inbound WS [`CollabClientMessage`] via optional [`super::super::CapabilityToken`] and
    /// registered peer role, then enforces [`Self::handle_role_checked_client_message`] (`M39.10`).
    /// # Errors
    /// Returns an error string if session state locks or disk persistence fail.
    pub fn handle_authenticated_client_message(
        &self,
        session_hash: &str,
        connection_role: Option<SessionRole>,
        capability_token: Option<&super::super::CapabilityToken>,
        now_unix_s: u64,
        msg: CollabClientMessage,
    ) -> Result<CollabServerEvent, String> {
        let tok_role = match capability_token {
            Some(tok) => match self.verify_capability_token(session_hash, tok, now_unix_s) {
                Ok(role) => Some(role),
                Err(err) => {
                    return Ok(CollabServerEvent::PermissionDenied {
                        role: SessionRole::ReadOnlyViewer,
                        reason: format!("CapabilityToken verification failed: {err}"),
                    });
                }
            },
            None => None,
        };
        let reg_role = Self::message_peer_id(&msg)
            .filter(|pid| !pid.trim().is_empty())
            .and_then(|pid| self.peer_session_role_if_exists(session_hash, pid));
        let role = [tok_role, connection_role, reg_role]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(SessionRole::Producer);
        self.handle_role_checked_client_message(session_hash, role, msg)
    }
}
