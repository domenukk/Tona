mod jj_history;
mod rbac_auth;

use super::{
    ActiveCollabSession, ChatMessage, ClockPing, ClockPong, CollabClientMessage, CollabIntentOp,
    CollabServerEvent, CollabSessionManager, CommentThread, DEFAULT_INITIAL_SCRIPT,
    DEFAULT_SESSION_TITLE, LiveMorphOptions, MAX_CHAT_MESSAGES, MAX_REVISION_HISTORY,
    MultiFileRevisionDag, MultiFileSurgicalEdit, OpLogRecord, PeerPresenceUpdate, RevisionDagNode,
    SNAPSHOT_CHECKPOINT_INTERVAL, ServerEnvelope, SessionRevisionEntry, SessionRole,
    SurgicalSpanEditOp, TELEMETRY_BLOCK_FRAMES, TextSpanPatch, TransportKeyframe,
    TransportSyncMode, compute_sha256_hex, current_unix_ms, default_relative_path,
    normalize_session_hash,
};

const MAX_JOIN_SESSION_TITLE_CHARS: usize = 128;
const DEFAULT_NETWORK_ONE_WAY_LATENCY_MS: f64 = 15.0;
const DEFAULT_PLL_SYNC_GAIN: f64 = 0.05;
const COMMENT_PREVIEW_SAMPLE_RATE_HZ: f32 = 8_000.0;
const MAX_COMMENT_PREVIEW_SAMPLES: usize = 512;

fn normalize_initial_join_title(raw: Option<&str>) -> Option<String> {
    let raw_str = raw?;
    let mut sanitized = String::with_capacity(raw_str.len().min(MAX_JOIN_SESSION_TITLE_CHARS));
    for ch in raw_str.trim().chars() {
        if ch.is_control() {
            continue;
        }
        if sanitized.chars().count() >= MAX_JOIN_SESSION_TITLE_CHARS {
            break;
        }
        sanitized.push(ch);
    }
    let trimmed = sanitized.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case(DEFAULT_SESSION_TITLE)
        || trimmed.eq_ignore_ascii_case("untitled")
        || trimmed.eq_ignore_ascii_case("untitled project")
        || trimmed.eq_ignore_ascii_case("untitled session")
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn is_uninitialized_session_title(current: &str) -> bool {
    let trimmed = current.trim();
    trimmed.is_empty() || trimmed.eq_ignore_ascii_case(DEFAULT_SESSION_TITLE)
}

impl CollabSessionManager {
    pub(super) fn has_session_in_memory_or_storage(&self, norm_hash: &str) -> bool {
        let in_memory = self
            .sessions
            .lock()
            .is_ok_and(|guard| guard.contains_key(norm_hash));
        in_memory
            || self
                .storage
                .load_session(norm_hash)
                .is_ok_and(|opt| opt.is_some())
    }

    pub(super) fn ensure_zero_session_if_absent(
        &self,
        norm_hash: &str,
        end_byte: usize,
    ) -> Result<(), String> {
        let inserted = {
            let mut guard = self
                .sessions
                .lock()
                .map_err(|e| format!("Lock poisoned: {e}"))?;
            if !guard.contains_key(norm_hash) && self.storage.load_session(norm_hash)?.is_none() {
                self.reserve_new_session_slot(&mut guard)
                    .map_err(|err| err.to_string())?;
                let init_src = if end_byte == 0 {
                    String::new()
                } else {
                    DEFAULT_INITIAL_SCRIPT.to_string()
                };
                let mut zero = ActiveCollabSession::new(
                    norm_hash.to_string(),
                    DEFAULT_SESSION_TITLE.to_string(),
                    init_src,
                );
                zero.revision = 0;
                zero.history.clear();
                guard.insert(norm_hash.to_string(), zero);
                true
            } else {
                false
            }
        };
        if inserted {
            self.touch_lru(norm_hash);
        }
        Ok(())
    }

    /// Appends a real-time [`ChatMessage`] to `session_hash`, persists the session snapshot,
    /// and broadcasts [`CollabServerEvent::ChatMessageBroadcast`] to all connected peers (`M8.8`).
    ///
    /// # Errors
    ///
    /// Returns an error string if the session does not exist or disk persistence fails.
    pub fn post_chat_message(
        &self,
        session_hash: &str,
        mut message: ChatMessage,
    ) -> Result<ChatMessage, String> {
        let norm_hash = normalize_session_hash(session_hash);
        let _session = self.create_or_get_session(Some(&norm_hash), None, None)?;
        message.session_hash.clone_from(&norm_hash);
        if message.timestamp_ms == 0 {
            message.timestamp_ms = current_unix_ms();
        }
        let (saved, record) = self.with_session_mut(&norm_hash, |session| {
            session.chat_messages.push(message.clone());
            if session.chat_messages.len() > MAX_CHAT_MESSAGES {
                let excess = session.chat_messages.len() - MAX_CHAT_MESSAGES;
                session.chat_messages.drain(0..excess);
            }
            session.updated_at_unix_ms = message.timestamp_ms.max(session.updated_at_unix_ms);
            session.broadcast(&CollabServerEvent::ChatMessageBroadcast {
                message: message.clone(),
            });
            Ok((message, session.to_snapshot_record()))
        })?;
        if let Some(actor_arc) = self.get_actor(&norm_hash) {
            super::lock_unpoisoned(&actor_arc).sync_chat_messages(record.chat_messages.clone());
        }
        self.storage.save_session_atomic(&record)?;
        Ok(saved)
    }

    /// Processes a `CollabClientMessage` for `session_hash` and returns the resulting `CollabServerEvent`.
    /// # Errors
    /// Returns an error string if the message cannot be applied.
    pub fn handle_client_message(
        &self,
        session_hash: &str,
        msg: CollabClientMessage,
    ) -> Result<CollabServerEvent, String> {
        self.handle_client_message_with_role(session_hash, None, msg)
    }

    pub(super) fn handle_client_message_with_role(
        &self,
        session_hash: &str,
        caller_role: Option<SessionRole>,
        msg: CollabClientMessage,
    ) -> Result<CollabServerEvent, String> {
        let norm_hash = normalize_session_hash(session_hash);
        match msg {
            CollabClientMessage::Join {
                peer_id,
                display_name,
                color_hex,
                title,
            } => {
                let candidate_title = normalize_initial_join_title(title.as_deref());
                let existed_before = self.has_session_in_memory_or_storage(&norm_hash);
                let _session = self.create_or_get_session(Some(&norm_hash), None, None)?;
                let mut adopted_title = false;
                if let Some(init_title) = candidate_title {
                    let maybe_updated = self.with_session_mut(&norm_hash, |session| {
                        if !existed_before || is_uninitialized_session_title(&session.title) {
                            session.title = init_title;
                            session.updated_at_unix_ms =
                                current_unix_ms().max(session.updated_at_unix_ms);
                            Ok(Some(session.to_snapshot_record()))
                        } else {
                            Ok(None)
                        }
                    })?;
                    if let Some(record) = maybe_updated {
                        if let Some(actor_arc) = self.get_actor(&norm_hash) {
                            super::lock_unpoisoned(&actor_arc).set_title(record.title.clone());
                        }
                        self.storage.save_session_atomic(&record)?;
                        adopted_title = true;
                    }
                }
                let _peers = self.upsert_peer_presence(
                    &norm_hash,
                    PeerPresenceUpdate {
                        peer_id: &peer_id,
                        identity: Some((&display_name, &color_hex)),
                        cursor_byte: 0,
                        active_section: None,
                        active_instrument: None,
                    },
                )?;
                let view = self.create_or_get_session(Some(&norm_hash), None, None)?;
                let state_ev = CollabServerEvent::SessionState {
                    session: Box::new(view),
                };
                if adopted_title {
                    self.with_session_mut(&norm_hash, |session| {
                        session.broadcast(&state_ev);
                        Ok(())
                    })?;
                }
                Ok(state_ev)
            }
            CollabClientMessage::SurgicalEdit { op } | CollabClientMessage::TouchEnd { op } => {
                self.apply_surgical_edit_with_role(&norm_hash, op, caller_role)
            }
            CollabClientMessage::SubmitOp { record } => {
                self.dispatch_submit_op(&norm_hash, record, caller_role)
            }
            CollabClientMessage::MultiFileEdit { edit } => {
                match self.apply_multi_file_edit_checked(&norm_hash, edit, caller_role)? {
                    Ok((rev_id, tree_hash)) => {
                        Ok(CollabServerEvent::MultiFileEditApplied { rev_id, tree_hash })
                    }
                    Err(reject_ev) => Ok(reject_ev),
                }
            }
            CollabClientMessage::TouchStart {
                peer_id,
                target,
                param_name,
                value,
                unit,
            }
            | CollabClientMessage::TouchMove {
                peer_id,
                target,
                param_name,
                value,
                unit,
            } => {
                let touch_state = self.apply_touch_move_ephemeral(
                    &norm_hash,
                    &peer_id,
                    target,
                    &param_name,
                    value,
                    &unit,
                )?;
                Ok(CollabServerEvent::PeerTouchHalo {
                    peer_id,
                    touch_state,
                })
            }
            CollabClientMessage::CreateCommentPin { thread } => {
                let saved = self.upsert_comment_pin(&norm_hash, *thread)?;
                Ok(CollabServerEvent::CommentThreadUpdated {
                    thread: Box::new(saved),
                })
            }
            CollabClientMessage::ReplyCommentThread {
                thread_id,
                reply_id,
                author_peer_id,
                author_name,
                content_markdown,
                timestamp_ms,
            } => {
                let mut thread = self.get_comment_thread(&norm_hash, &thread_id)?;
                thread.add_reply(
                    &reply_id,
                    &author_peer_id,
                    &author_name,
                    &content_markdown,
                    timestamp_ms,
                );
                let saved = self.upsert_comment_pin(&norm_hash, thread)?;
                Ok(CollabServerEvent::CommentThreadUpdated {
                    thread: Box::new(saved),
                })
            }
            CollabClientMessage::ResolveCommentThread { thread_id } => {
                let mut thread = self.get_comment_thread(&norm_hash, &thread_id)?;
                thread.resolve();
                let saved = self.upsert_comment_pin(&norm_hash, thread)?;
                Ok(CollabServerEvent::CommentThreadUpdated {
                    thread: Box::new(saved),
                })
            }
            CollabClientMessage::SendChatMessage { message } => {
                let saved = self.post_chat_message(&norm_hash, message)?;
                Ok(CollabServerEvent::ChatMessageBroadcast { message: saved })
            }
            CollabClientMessage::RemoteVstCommand {
                plugin_id,
                command_json,
            } => Ok(CollabServerEvent::RemoteVstTickBundle {
                audio_payload_hash: compute_sha256_hex(&format!("{plugin_id}:{command_json}")),
                plugin_id,
                gui_frame_bytes: command_json.into_bytes(),
            }),
            CollabClientMessage::UpdateCursor {
                peer_id,
                cursor_byte,
                active_section,
                active_instrument,
            } => {
                let peers = self.upsert_peer_presence(
                    &norm_hash,
                    PeerPresenceUpdate {
                        peer_id: &peer_id,
                        identity: None,
                        cursor_byte,
                        active_section,
                        active_instrument,
                    },
                )?;
                Ok(CollabServerEvent::PeerPresenceUpdated { peers })
            }
            other => self.dispatch_transport_or_session_msg(&norm_hash, caller_role, other),
        }
    }

    fn dispatch_submit_op(
        &self,
        norm_hash: &str,
        record: super::OpLogRecord,
        caller_role: Option<SessionRole>,
    ) -> Result<CollabServerEvent, String> {
        match self.submit_session_op_with_role(norm_hash, record, caller_role)? {
            ServerEnvelope::OpCommitted(c) => Ok(CollabServerEvent::ServerOpCommitted(c)),
            ServerEnvelope::Reject {
                op_id,
                reason,
                message,
            } => Ok(CollabServerEvent::Reject {
                op_id,
                reason,
                message,
            }),
            ServerEnvelope::GovernanceUpdated {
                op_id,
                author,
                server_rev,
                peer_roles,
                track_locks,
            } => Ok(CollabServerEvent::GovernanceUpdated {
                op_id,
                author,
                server_rev,
                peer_roles,
                track_locks,
            }),
            ServerEnvelope::LocalAuditionUpdated {
                op_id,
                peer_id,
                track_id,
                solo,
                server_rev,
            } => Ok(CollabServerEvent::LocalAuditionUpdated {
                op_id,
                peer_id,
                track_id,
                solo,
                server_rev,
            }),
        }
    }

    fn dispatch_transport_or_session_msg(
        &self,
        norm_hash: &str,
        caller_role: Option<SessionRole>,
        msg: CollabClientMessage,
    ) -> Result<CollabServerEvent, String> {
        match msg {
            CollabClientMessage::LiveSeek {
                peer_id,
                target_beat,
            } => self.with_session_mut(norm_hash, |session| {
                session.runtime.seek_to_beat(target_beat);
                let (l, r) = session.runtime.render_live_block(TELEMETRY_BLOCK_FRAMES);
                session.last_left = l;
                session.last_right = r;
                let frame = session
                    .runtime
                    .capture_telemetry_frame(&session.last_left, &session.last_right);
                let ev = CollabServerEvent::TransportUpdated {
                    current_beat: frame.current_beat,
                    active_section: frame.active_section,
                    triggered_by: peer_id,
                };
                session.broadcast(&ev);
                Ok(ev)
            }),
            CollabClientMessage::JumpToSection {
                peer_id,
                section_name,
                quantized_beats,
            } => self.with_session_mut(norm_hash, |session| {
                let target_beat = session
                    .runtime
                    .jump_to_section(&section_name, quantized_beats)?;
                let (l, r) = session.runtime.render_live_block(TELEMETRY_BLOCK_FRAMES);
                session.last_left = l;
                session.last_right = r;
                let ev = CollabServerEvent::TransportUpdated {
                    current_beat: target_beat,
                    active_section: Some(section_name),
                    triggered_by: peer_id,
                };
                session.broadcast(&ev);
                Ok(ev)
            }),
            CollabClientMessage::MorphToSection {
                peer_id,
                section_name,
                morph_bars,
                curve,
                quantized_beats,
            } => self.with_session_mut(norm_hash, |session| {
                let options = LiveMorphOptions {
                    morph_bars,
                    curve,
                    quantize_beats: quantized_beats,
                };
                let span = session
                    .runtime
                    .morph_to_section(&section_name, options)
                    .map_err(|e| e.to_string())?;
                let (l, r) = session.runtime.render_live_block(TELEMETRY_BLOCK_FRAMES);
                session.last_left = l;
                session.last_right = r;
                let ev = CollabServerEvent::SectionMorphStarted {
                    section_name,
                    start_beat: span.start_beat,
                    end_beat: span.end_beat,
                    triggered_by: peer_id,
                };
                session.broadcast(&ev);
                Ok(ev)
            }),
            CollabClientMessage::PunchInFx {
                peer_id,
                fx,
                active,
                intensity,
            } => self.with_session_mut(norm_hash, |session| {
                session
                    .runtime
                    .trigger_momentary_punch_in(fx, active, intensity);
                let (l, r) = session.runtime.render_live_block(TELEMETRY_BLOCK_FRAMES);
                session.last_left = l;
                session.last_right = r;
                let ev = CollabServerEvent::PunchInFxUpdated {
                    fx,
                    active,
                    intensity,
                    triggered_by: peer_id,
                };
                session.broadcast(&ev);
                Ok(ev)
            }),
            CollabClientMessage::CreateSnapshot { peer_id: _, label } => {
                let (record, revision, sha256_hex) = self.with_session_mut(norm_hash, |s| {
                    Ok((s.to_snapshot_record(), s.revision, s.sha256_hex.clone()))
                })?;
                let cloud_synced = self.storage.save_session_atomic(&record)?;
                let ev = CollabServerEvent::SnapshotSaved {
                    revision,
                    sha256_hex,
                    label,
                    cloud_synced,
                };
                if let Err(e) = self.with_session_mut(norm_hash, |s| {
                    s.broadcast(&ev);
                    Ok(())
                }) {
                    eprintln!("collab dispatch: {e}");
                }
                Ok(ev)
            }
            CollabClientMessage::RestoreRevision {
                peer_id,
                target_revision,
            } => self.handle_restore_revision(norm_hash, peer_id, target_revision, caller_role),
            other => self.dispatch_realtime_sync_msg(norm_hash, other),
        }
    }

    fn dispatch_realtime_sync_msg(
        &self,
        norm_hash: &str,
        msg: CollabClientMessage,
    ) -> Result<CollabServerEvent, String> {
        match msg {
            CollabClientMessage::RequestTelemetry => self.with_session_mut(norm_hash, |s| {
                let (l, r) = s.runtime.render_live_block(TELEMETRY_BLOCK_FRAMES);
                s.last_left = l;
                s.last_right = r;
                let telemetry = s
                    .runtime
                    .capture_telemetry_frame(&s.last_left, &s.last_right);
                Ok(CollabServerEvent::TelemetryTick { telemetry })
            }),
            CollabClientMessage::SliderSlidie {
                peer_id,
                param_name,
                value,
                unit,
            } => self.with_session_mut(norm_hash, |session| {
                let ev = CollabServerEvent::SliderSlidieUpdated {
                    peer_id,
                    param_name,
                    value,
                    unit,
                };
                session.broadcast(&ev);
                Ok(ev)
            }),
            CollabClientMessage::TimingSync {
                peer_id,
                current_beat,
                bpm,
                client_timestamp_ms,
            } => {
                self.handle_timing_sync(norm_hash, peer_id, current_beat, bpm, client_timestamp_ms)
            }
            CollabClientMessage::PresenceFrame { frame } => {
                self.broadcast_presence_frame(norm_hash, frame)
            }
            CollabClientMessage::ClockPing { t0_client_ms } => {
                let t1_server_recv_ms = current_unix_ms() as i64;
                let pong = self.handle_clock_ping(ClockPing { t0_client_ms }, t1_server_recv_ms);
                let t2_server_send_ms = current_unix_ms() as i64;
                Ok(CollabServerEvent::ClockPong {
                    t0_client_ms: pong.t0_client_ms,
                    server_ts_ms: pong.server_ts_ms,
                    t1_client_ms: pong.t1_client_ms,
                    t1_server_recv_ms: Some(t1_server_recv_ms),
                    t2_server_send_ms: Some(t2_server_send_ms),
                })
            }
            CollabClientMessage::BroadcastTransportKeyframe { keyframe } => {
                let initiated_by = keyframe.initiated_by.clone();
                match self.submit_peer_transport_action(norm_hash, keyframe)? {
                    Some(ev) => Ok(ev),
                    None => Ok(CollabServerEvent::TransportSyncModeUpdated {
                        peer_id: initiated_by,
                        mode: TransportSyncMode::IndependentAudition,
                    }),
                }
            }
            CollabClientMessage::SetTransportSyncMode { peer_id, mode } => {
                self.set_peer_transport_sync_mode(norm_hash, &peer_id, mode)
            }
            CollabClientMessage::SampleCasPublished {
                session_id,
                logical_path,
                sha256_hex,
                byte_len,
                peer_id,
            } => self.handle_sample_cas_published_checked(
                norm_hash,
                session_id,
                logical_path,
                sha256_hex,
                byte_len,
                peer_id,
            ),
            _ => Err(String::from("Unhandled CollabClientMessage variant")),
        }
    }

    fn handle_timing_sync(
        &self,
        norm_hash: &str,
        peer_id: String,
        current_beat: f64,
        bpm: f64,
        client_timestamp_ms: u64,
    ) -> Result<CollabServerEvent, String> {
        self.with_session_mut(norm_hash, |session| {
            let now_ms = current_unix_ms();
            let client_send = client_timestamp_ms as f64;
            if client_send > 0.0 {
                let _sync = session.runtime.ingest_timing_sync_sample(
                    client_send,
                    now_ms as f64,
                    now_ms as f64,
                    now_ms as f64,
                );
            }
            let min_rtt = session.runtime.clock_sync.min_rtt_ms();
            let network_one_way_ms = if min_rtt.is_finite() && min_rtt > 0.0 {
                min_rtt * 0.5
            } else {
                DEFAULT_NETWORK_ONE_WAY_LATENCY_MS
            };
            let _pll_ratio = session.runtime.sync_pll_to_master_beat(
                current_beat,
                network_one_way_ms,
                DEFAULT_PLL_SYNC_GAIN,
            );
            let ev = CollabServerEvent::TimingKeyframe {
                session_hash: norm_hash.to_string(),
                leader_peer_id: peer_id,
                master_beat: current_beat,
                bpm,
                server_timestamp_ms: now_ms,
                revision: session.revision,
                sha256_hex: session.sha256_hex.clone(),
            };
            session.broadcast(&ev);
            Ok(ev)
        })
    }

    /// Alias for [`Self::post_chat_message`] (`M8.8`).
    ///
    /// # Errors
    ///
    /// Returns an error string if the session does not exist or disk persistence fails.
    pub fn append_chat_message(
        &self,
        session_hash: &str,
        message: ChatMessage,
    ) -> Result<ChatMessage, String> {
        self.post_chat_message(session_hash, message)
    }

    /// Seeds the multi-file `revision_dag` and `files` of `session_hash` with initial workspace files (`Track T.2`, `M13.7`).
    /// # Errors
    /// Returns an error string if the session does not exist.
    pub fn seed_multi_file_workspace(
        &self,
        session_hash: &str,
        mut initial_files: alloc::collections::BTreeMap<String, String>,
    ) -> Result<String, String> {
        let norm_hash = normalize_session_hash(session_hash);
        let init_main = initial_files.get("main.tona").cloned();
        let _session = self.create_or_get_session(Some(&norm_hash), None, init_main.as_deref())?;
        let (tree_hash, record, seeded_files) = self.with_session_mut(&norm_hash, |session| {
            let main_src = initial_files
                .get("main.tona")
                .cloned()
                .unwrap_or_else(|| session.source.clone());
            initial_files
                .entry(default_relative_path())
                .or_insert_with(|| main_src.clone());
            let now_ms = current_unix_ms();
            let sha = compute_sha256_hex(&main_src);
            session.files.clone_from(&initial_files);
            super::recompose_session_source_from_files(session, &main_src, &sha);
            session.revision = 1;
            session.revision_dag = MultiFileRevisionDag::new(initial_files.clone());
            session.jj_repo = crate::workspace::TonaJjRepo::new(
                String::from("system"),
                String::from("Collab Server"),
                initial_files.clone(),
                alloc::collections::BTreeMap::new(),
                now_ms,
            );
            session.history = vec![SessionRevisionEntry {
                revision: 1,
                sha256_hex: sha,
                author_peer_id: String::from("system"),
                timestamp_unix_ms: now_ms,
                description: String::from("Initial session state"),
                relative_path: default_relative_path(),
                edit_start_byte: 0,
                edit_end_byte: 0,
                replacement_len: main_src.len(),
                source_snapshot: main_src,
                jj_change_id: session.jj_repo.wc_change_id.0.clone(),
                jj_commit_id: session.jj_repo.wc_commit_id.0.clone(),
                jj_unified_diff: String::new(),
            }];
            session.sync_lens_and_hot_reload_runtime();
            let tree_hash = session.revision_dag.head_node().tree_hash.clone();
            session.broadcast(&CollabServerEvent::SessionState {
                session: Box::new(session.to_view()),
            });
            Ok((
                tree_hash,
                session.to_snapshot_record(),
                session.files.clone(),
            ))
        })?;
        match self.session_actor(&norm_hash) {
            Ok(actor_arc) => {
                let mut actor = super::lock_unpoisoned(&actor_arc);
                actor.seed_files(seeded_files, 1);
                actor.sync_metadata(record.title.clone(), record.history.clone());
            }
            Err(err) => {
                tracing::debug!(
                    session_hash = %norm_hash,
                    error = %err,
                    "Skipped seeding SessionActor files"
                );
            }
        }
        self.storage.save_session_atomic(&record)?;
        Ok(tree_hash)
    }

    fn apply_multi_file_edit_checked(
        &self,
        norm_hash: &str,
        edit: MultiFileSurgicalEdit,
        caller_role: Option<SessionRole>,
    ) -> Result<Result<(u64, String), CollabServerEvent>, String> {
        let actor_state = self.get_actor(norm_hash).map(|a| {
            let g = super::lock_unpoisoned(&a);
            (g.track_locks().clone(), g.peer_roles().clone())
        });
        let outcome = self.with_session_mut(norm_hash, |session| {
            if let Some((ref actor_locks, ref actor_roles)) = actor_state {
                for (k, v) in actor_locks {
                    session.track_locks.insert(k.clone(), v.clone());
                }
                for (k, v) in actor_roles {
                    session.peer_roles.insert(k.clone(), *v);
                }
            }
            let effective_role = caller_role.or_else(|| {
                let norm_p = super::normalize_peer_handle(&edit.peer_id);
                (!norm_p.is_empty()).then(|| {
                    session
                        .peer_roles
                        .get(&norm_p)
                        .or_else(|| session.peer_roles.get(&edit.peer_id))
                        .copied()
                })?
            });
            if let Some(reject_ev) =
                super::role_locks::check_multi_file_edit_track_lock(session, &edit, effective_role)
            {
                session.broadcast(&reject_ev);
                return Ok(Err(reject_ev));
            }
            let rel_path = if edit.relative_file_path.trim().is_empty() {
                default_relative_path()
            } else {
                String::from(edit.relative_file_path.trim())
            };
            let old_file_source = session.files.get(&rel_path).cloned().unwrap_or_else(|| {
                if rel_path == "main.tona" {
                    session.source.clone()
                } else {
                    String::new()
                }
            });
            let (rebased_start, rebased_end) =
                super::role_locks::compute_rebased_span_for_multi_file_edit(session, &edit);
            let edit_peer = edit.peer_id.clone();
            let edit_base_rev = edit.base_revision;
            let edit_replacement = edit.replacement_text.clone();
            let rev_id = session.revision_dag.apply_edit(edit)?;
            let head = session.revision_dag.head_node().clone();
            let tree_hash = head.tree_hash;
            session.files = head.files_snapshot;
            let new_file_source = session
                .files
                .get(&rel_path)
                .cloned()
                .unwrap_or_else(|| session.source.clone());
            let file_sha = compute_sha256_hex(&new_file_source);
            let now_ms = current_unix_ms();
            let desc = String::from("Multi-file surgical edit");
            let (jj_change_id, jj_commit_id, jj_unified_diff) = session
                .record_jj_revision_for_file(
                    &rel_path,
                    &old_file_source,
                    &new_file_source,
                    &desc,
                    now_ms,
                );
            let rev_entry = SessionRevisionEntry {
                revision: rev_id,
                sha256_hex: file_sha.clone(),
                author_peer_id: edit_peer.clone(),
                timestamp_unix_ms: now_ms,
                description: desc.clone(),
                relative_path: rel_path.clone(),
                edit_start_byte: rebased_start,
                edit_end_byte: rebased_end,
                replacement_len: edit_replacement.len(),
                source_snapshot: new_file_source,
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
            super::recompose_session_source_from_files(session, &fallback_main, &fallback_sha);
            session.revision = rev_id;
            session.updated_at_unix_ms = now_ms;
            session.history.push(rev_entry);
            if session.history.len() > MAX_REVISION_HISTORY {
                let excess = session.history.len() - MAX_REVISION_HISTORY;
                session.history.drain(0..excess);
            }
            session.sync_lens_and_hot_reload_runtime();
            let sync_patch = TextSpanPatch::for_file(
                rel_path.clone(),
                rebased_start,
                rebased_end,
                edit_replacement,
            );
            let sync_op = OpLogRecord {
                op_id: desc,
                author: edit_peer,
                base_rev: edit_base_rev,
                relative_path: rel_path,
                committed_rev: rev_id,
                op: CollabIntentOp::EditCodeSpan {
                    patch: sync_patch.clone(),
                    target_track_id: None,
                },
                committed_patch: Some(sync_patch),
                full_source_hash: file_sha,
                timestamp_unix_ms: now_ms,
            };
            session.broadcast(&CollabServerEvent::MultiFileEditApplied {
                rev_id,
                tree_hash: tree_hash.clone(),
            });
            Ok(Ok((
                rev_id,
                tree_hash,
                session.to_snapshot_record(),
                session.files.clone(),
                session.source.clone(),
                sync_op,
            )))
        })?;
        match outcome {
            Err(reject_ev) => Ok(Err(reject_ev)),
            Ok((rev_id, tree_hash, record, sync_files, sync_src, sync_op)) => {
                if let Some(actor_arc) = self.get_actor(norm_hash) {
                    let mut actor = super::lock_unpoisoned(&actor_arc);
                    actor.sync_from_external_commit(sync_files, sync_src, rev_id, Some(sync_op));
                    actor.sync_metadata(record.title.clone(), record.history.clone());
                }
                self.storage.save_session_atomic(&record)?;
                Ok(Ok((rev_id, tree_hash)))
            }
        }
    }

    /// Applies a [`MultiFileSurgicalEdit`] to the session's `revision_dag` (`Track T.2`, `H1`).
    /// # Errors
    /// Returns an error string if the session does not exist, a target track is locked, or the edit fails.
    pub fn apply_multi_file_edit(
        &self,
        session_hash: &str,
        edit: MultiFileSurgicalEdit,
    ) -> Result<(u64, String), String> {
        let norm_hash = normalize_session_hash(session_hash);
        match self.apply_multi_file_edit_checked(&norm_hash, edit, None)? {
            Ok(res) => Ok(res),
            Err(CollabServerEvent::Reject { message, .. }) => Err(message),
            Err(other) => Err(format!("Multi-file edit rejected: {other:?}")),
        }
    }

    /// Creates or updates a [`CommentThread`] pin in `session_hash`, renders its warm 1-bar preview,
    /// persists to disk, and broadcasts [`CollabServerEvent::CommentThreadUpdated`] (`Track U.1`).
    /// # Errors
    /// Returns an error string if the session does not exist or persistence fails.
    pub fn upsert_comment_pin(
        &self,
        session_hash: &str,
        mut thread: CommentThread,
    ) -> Result<CommentThread, String> {
        let norm_hash = normalize_session_hash(session_hash);
        let (saved, record) = self.with_session_mut(&norm_hash, |session| {
            if thread.preview_pcm.is_empty() {
                if let Err(err) =
                    thread.render_warm_1bar_preview(&session.source, COMMENT_PREVIEW_SAMPLE_RATE_HZ)
                {
                    tracing::debug!(
                        thread_id = %thread.id,
                        error = %err,
                        "Comment pin 1-bar preview skipped"
                    );
                }
                if thread.preview_pcm.len() > MAX_COMMENT_PREVIEW_SAMPLES {
                    thread.preview_pcm.truncate(MAX_COMMENT_PREVIEW_SAMPLES);
                }
            }
            session
                .comment_threads
                .insert(thread.id.clone(), thread.clone());
            session.broadcast(&CollabServerEvent::CommentThreadUpdated {
                thread: Box::new(thread.clone()),
            });
            Ok((thread, session.to_snapshot_record()))
        })?;
        if let Some(actor_arc) = self.get_actor(&norm_hash) {
            super::lock_unpoisoned(&actor_arc).sync_comment_thread(saved.clone());
        }
        self.storage.save_session_atomic(&record)?;
        Ok(saved)
    }

    /// Retrieves a persisted [`CommentThread`] from `session_hash` (`Track U.1`).
    /// # Errors
    /// Returns an error string if the session or thread does not exist.
    pub fn get_comment_thread(
        &self,
        session_hash: &str,
        thread_id: &str,
    ) -> Result<CommentThread, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_session_mut(&norm_hash, |session| {
            session
                .comment_threads
                .get(thread_id)
                .cloned()
                .ok_or_else(|| format!("Comment thread '{thread_id}' not found"))
        })
    }

    /// Responds to a client [`ClockPing`] with a [`ClockPong`] stamped with `server_ts_ms` (`M8.4`, `P1-3`).
    ///
    /// Echoes `ping.t0_client_ms` for `t1_client_ms` until the client stamps its actual receipt time
    /// via [`ClockPong::with_client_receive_ms`], preventing server-clock contamination.
    #[must_use]
    pub const fn handle_clock_ping(&self, ping: ClockPing, server_ts_ms: i64) -> ClockPong {
        ClockPong {
            t0_client_ms: ping.t0_client_ms,
            server_ts_ms,
            t1_client_ms: ping.t0_client_ms,
        }
    }

    /// Updates a peer's [`TransportSyncMode`] (`FollowSessionTransport` vs `IndependentAudition`) (`M8.4`).
    /// # Errors
    /// Returns an error string if the session lock is poisoned.
    pub fn set_peer_transport_sync_mode(
        &self,
        session_hash: &str,
        peer_id: &str,
        mode: TransportSyncMode,
    ) -> Result<CollabServerEvent, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_ephemeral_session_mut(&norm_hash, |session| {
            session
                .transport_sync
                .peer_modes
                .insert(String::from(peer_id), mode);
            let ev = CollabServerEvent::TransportSyncModeUpdated {
                peer_id: String::from(peer_id),
                mode,
            };
            session.broadcast(&ev);
            Ok(ev)
        })
    }

    /// Queries a peer's current [`TransportSyncMode`] in `session_hash` (`M8.4`).
    /// # Errors
    /// Returns an error string if the session lock is poisoned.
    pub fn peer_transport_sync_mode(
        &self,
        session_hash: &str,
        peer_id: &str,
    ) -> Result<TransportSyncMode, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_ephemeral_session_mut(&norm_hash, |session| {
            Ok(session
                .transport_sync
                .peer_modes
                .get(peer_id)
                .copied()
                .unwrap_or(TransportSyncMode::FollowSessionTransport))
        })
    }

    /// Submits a peer transport action (`Play` / `Stop` / `Pause` / `Seek`) (`M8.4`).
    /// # Errors
    /// Returns an error string if the session lock is poisoned.
    pub fn submit_peer_transport_action(
        &self,
        session_hash: &str,
        keyframe: TransportKeyframe,
    ) -> Result<Option<CollabServerEvent>, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_ephemeral_session_mut(&norm_hash, |session| {
            let mode = session
                .transport_sync
                .peer_modes
                .get(&keyframe.initiated_by)
                .copied()
                .unwrap_or(TransportSyncMode::FollowSessionTransport);
            if mode == TransportSyncMode::IndependentAudition {
                return Ok(None);
            }
            session.runtime.seek_to_beat(keyframe.anchor_beat.max(0.0));
            session.transport_sync.latest_keyframe = Some(keyframe.clone());
            let mut latest = super::lock_unpoisoned(&self.latest_room_transport);
            latest.seq = latest.seq.wrapping_add(1).max(1);
            latest.keyframe = Some(keyframe.clone());
            drop(latest);
            let ev = CollabServerEvent::TransportKeyframeBroadcast { keyframe };
            session.broadcast(&ev);
            Ok(Some(ev))
        })
    }

    /// Returns the latest room [`TransportKeyframe`] for `session_hash`, if any (`M8.4`).
    /// # Errors
    /// Returns an error string if the session lock is poisoned.
    pub fn latest_transport_keyframe(
        &self,
        session_hash: &str,
    ) -> Result<Option<TransportKeyframe>, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_ephemeral_session_mut(&norm_hash, |session| {
            Ok(session.transport_sync.latest_keyframe.clone())
        })
    }

    /// Subscribes a receiver channel to `session_hash` without writing an initial WAL entry (`M8.3`).
    /// # Errors
    /// Returns an error string if the session lock is poisoned.
    pub fn subscribe_ephemeral_session(
        &self,
        session_hash: &str,
    ) -> Result<std::sync::mpsc::Receiver<CollabServerEvent>, String> {
        let norm_hash = normalize_session_hash(session_hash);
        let (tx, rx) = std::sync::mpsc::sync_channel(super::MAX_SUBSCRIBER_EVENT_QUEUE);
        self.with_ephemeral_session_mut(&norm_hash, |session| {
            session.subscribers.push(tx);
            Ok(())
        })?;
        Ok(rx)
    }
}
