//! Agent chat, collaboration, metronome preference, and project catalog helpers for [`WasmStudioWorker`].

use alloc::{format, string::String};

use tona_studio_core::{
    StudioCore, extract_agent_chat_slice, extract_arrangement_slice, extract_collab_slice,
    extract_workspace_slice, resolve_accepted_diff_source,
};
use tona_studio_protocol::{
    command::{AgentCommand, CollabCommand},
    ids::ClientSeq,
    intent::StudioIntent,
    server::{
        AgentMessageEntry, ChatMessageEntry, PeerEntry, SaveStatus, ServerEnvelope, StateDelta,
        StudioSlice,
    },
};

use super::{
    PROJECT_CATALOG_IDB_KEY, REJECT_BAD_REQUEST, WASM_AGENT_CONFIG_REQUIRED_GUIDANCE,
    WasmAudioPreferencesPayload,
};
use crate::{
    idb_store::IdbRecord,
    wasm_dtos::WorkletSetMetronomeCmd,
    worker::{WasmStudioWorker, now_epoch_ms},
};

impl WasmStudioWorker {
    pub(in crate::worker) fn handle_agent_chat(
        &mut self,
        client_seq: ClientSeq,
        cmd: &AgentCommand,
    ) -> ServerEnvelope {
        match cmd {
            AgentCommand::AcceptDiff { request_id } => {
                let current_code = self.core.state().code_text.clone();
                let pending_diff = self.core.state().agent_pending_diff.clone();
                match resolve_accepted_diff_source(
                    &current_code,
                    pending_diff.as_deref(),
                    request_id,
                ) {
                    Ok(Some(resolved_source)) => {
                        let prev_bpm = self.core.state().transport.bpm;
                        match self.core.apply_intent(StudioIntent::EditCodeText {
                            new_text: resolved_source,
                        }) {
                            Ok(edit_delta) => {
                                self.core.state_mut().agent_pending_diff = None;
                                self.core.state_mut().agent_is_busy = false;
                                self.sync_script_to_audio_worklet();
                                if (self.core.state().transport.bpm - prev_bpm).abs() > f64::EPSILON
                                {
                                    self.sync_transport_to_audio_worklet();
                                }
                                self.sync_working_copy_to_jj_repo("Accept agent diff");
                                self.core.state_mut().bump_revision();
                                self.core.state_mut().slice_versions.bump_agent_chat();

                                let mut slices: Vec<StudioSlice> = edit_delta
                                    .changed_slices
                                    .into_iter()
                                    .filter(|s| !matches!(s, StudioSlice::AgentChat(_)))
                                    .collect();
                                if !slices
                                    .iter()
                                    .any(|s| matches!(s, StudioSlice::Workspace(_)))
                                {
                                    self.core.state_mut().slice_versions.bump_workspace();
                                    slices.push(StudioSlice::Workspace(extract_workspace_slice(
                                        self.core.state(),
                                    )));
                                }
                                if !slices
                                    .iter()
                                    .any(|s| matches!(s, StudioSlice::Arrangement(_)))
                                {
                                    self.core.state_mut().slice_versions.bump_arrangement();
                                    slices.push(StudioSlice::Arrangement(
                                        extract_arrangement_slice(self.core.state()),
                                    ));
                                }
                                slices.push(StudioSlice::AgentChat(extract_agent_chat_slice(
                                    self.core.state(),
                                )));
                                if let status @ SaveStatus::Error { .. } =
                                    self.persist_state_to_opfs_and_idb()
                                {
                                    return ServerEnvelope::SaveStatusChanged { status };
                                }
                                return ServerEnvelope::StateDelta(StateDelta::new_slices(
                                    self.core.state().revision,
                                    Some(client_seq),
                                    slices,
                                ));
                            }
                            Err(reject) => {
                                return ServerEnvelope::Reject {
                                    client_seq,
                                    code: reject.code,
                                    reason: reject.reason,
                                };
                            }
                        }
                    }
                    Ok(None) => {
                        self.core.state_mut().agent_pending_diff = None;
                        self.core.state_mut().agent_is_busy = false;
                    }
                    Err(reason) => {
                        return ServerEnvelope::Reject {
                            client_seq,
                            code: REJECT_BAD_REQUEST,
                            reason,
                        };
                    }
                }
            }
            AgentCommand::RejectDiff { .. } => {
                self.core.state_mut().agent_pending_diff = None;
                self.core.state_mut().agent_is_busy = false;
            }
            AgentCommand::Cancel { .. } => {
                self.core.state_mut().agent_is_busy = false;
            }
            AgentCommand::Prompt { prompt, .. } => {
                let ts = now_epoch_ms();
                let op_seq = self.core.state_mut().next_op_id().0;
                self.core
                    .state_mut()
                    .agent_messages
                    .push(AgentMessageEntry {
                        id: format!("msg_{op_seq}"),
                        role: String::from("user"),
                        content: prompt.clone(),
                        timestamp_ms: ts,
                    });
                if self.has_remote_agent_transport {
                    self.core.state_mut().agent_is_busy = true;
                } else {
                    self.core.state_mut().agent_is_busy = false;
                    let diag_text = if prompt.trim().is_empty() {
                        String::from("Diagnostic error: Agent prompt cannot be empty.")
                    } else {
                        String::from(WASM_AGENT_CONFIG_REQUIRED_GUIDANCE)
                    };
                    let reply_seq = self.core.state_mut().next_op_id().0;
                    self.core
                        .state_mut()
                        .agent_messages
                        .push(AgentMessageEntry {
                            id: format!("msg_diag_{reply_seq}"),
                            role: String::from("assistant"),
                            content: diag_text,
                            timestamp_ms: ts,
                        });
                }
            }
        }

        self.core.state_mut().bump_revision();
        self.core.state_mut().slice_versions.bump_agent_chat();
        if let status @ SaveStatus::Error { .. } = self.persist_state_to_opfs_and_idb() {
            return ServerEnvelope::SaveStatusChanged { status };
        }
        let slice = extract_agent_chat_slice(self.core.state());
        ServerEnvelope::StateDelta(StateDelta::new_slices(
            self.core.state().revision,
            Some(client_seq),
            alloc::vec![StudioSlice::AgentChat(slice)],
        ))
    }

    pub(in crate::worker) fn handle_collab(
        &mut self,
        client_seq: ClientSeq,
        cmd: &CollabCommand,
    ) -> ServerEnvelope {
        let ts = now_epoch_ms();
        match cmd {
            CollabCommand::SendChat { text, .. } => {
                let op_seq = self.core.state_mut().next_op_id().0;
                let sender_id = self
                    .collab_local_peer_id
                    .clone()
                    .unwrap_or_else(|| String::from("local"));
                self.core
                    .state_mut()
                    .collab_chat_messages
                    .push(ChatMessageEntry {
                        id: format!("chat_{op_seq}"),
                        sender_id,
                        text: text.clone(),
                        timestamp_ms: ts,
                    });
            }
            CollabCommand::Join {
                peer_id,
                display_name,
                color_hex,
            } => {
                self.collab_joined = true;
                self.collab_local_peer_id = Some(peer_id.clone());
                self.collab_last_heartbeat_ms = ts;
                self.peer_heartbeats_ms.insert(peer_id.clone(), ts);
                let first_track = self.core.state().tracks.first().map(|t| t.id);
                if let Some(existing) = self
                    .core
                    .state_mut()
                    .collab_peers
                    .iter_mut()
                    .find(|p| p.peer_id == *peer_id)
                {
                    existing.display_name.clone_from(display_name);
                    existing.color_hex.clone_from(color_hex);
                } else {
                    self.core.state_mut().collab_peers.push(PeerEntry {
                        peer_id: peer_id.clone(),
                        display_name: display_name.clone(),
                        color_hex: color_hex.clone(),
                        cursor_byte: 0,
                        active_section: None,
                        active_track: first_track,
                    });
                }
            }
            CollabCommand::Leave { peer_id } => {
                self.core
                    .state_mut()
                    .collab_peers
                    .retain(|p| p.peer_id != *peer_id);
                self.peer_heartbeats_ms.remove(peer_id);
                if self.collab_local_peer_id.as_deref() == Some(peer_id.as_str())
                    || self.core.state().collab_peers.is_empty()
                {
                    self.collab_joined = false;
                    self.collab_local_peer_id = None;
                }
            }
            CollabCommand::Heartbeat {
                peer_id,
                cursor_byte,
                active_section,
                active_track,
            } => {
                self.collab_last_heartbeat_ms = ts;
                self.peer_heartbeats_ms.insert(peer_id.clone(), ts);
                if let Some(peer) = self
                    .core
                    .state_mut()
                    .collab_peers
                    .iter_mut()
                    .find(|p| p.peer_id == *peer_id)
                {
                    peer.cursor_byte = *cursor_byte;
                    peer.active_section.clone_from(active_section);
                    peer.active_track = *active_track;
                }
            }
        }

        self.core.state_mut().bump_revision();
        self.core.state_mut().slice_versions.bump_collab();
        let slice = extract_collab_slice(self.core.state());
        ServerEnvelope::StateDelta(StateDelta::new_slices(
            self.core.state().revision,
            Some(client_seq),
            alloc::vec![StudioSlice::Collab(slice)],
        ))
    }

    pub(crate) fn persist_current_project_logged(&mut self, context: &str) {
        if let SaveStatus::Error { message } = self.persist_state_to_opfs_and_idb() {
            tracing::warn!(context = %context, error = %message, "project snapshot persist warning");
        }
    }

    /// Applies metronome enabled/volume preferences from top-level or nested
    /// (`"audio"`, `"device"`, `"calibration"`, `"warp"`) JSON objects and posts `set_metronome`.
    pub(crate) fn apply_metronome_preferences_from_json(&mut self, pref_json: &str) {
        let mut parsed = serde_json::from_str::<WasmAudioPreferencesPayload>(pref_json)
            .unwrap_or_else(|err| {
                tracing::debug!("apply_metronome_preferences_from_json top parse notice: {err}");
                WasmAudioPreferencesPayload::default()
            });
        if parsed.metronome_enabled.is_none() || parsed.metronome_volume_db.is_none() {
            match serde_json::from_str::<serde_json::Value>(pref_json) {
                Ok(serde_json::Value::Object(root_obj)) => {
                    for nested_key in ["audio", "device", "calibration", "warp"] {
                        let Some(sub_val) = root_obj.get(nested_key) else {
                            continue;
                        };
                        match serde_json::from_value::<WasmAudioPreferencesPayload>(sub_val.clone())
                        {
                            Ok(sub) => {
                                parsed.metronome_enabled =
                                    parsed.metronome_enabled.or(sub.metronome_enabled);
                                parsed.metronome_volume_db =
                                    parsed.metronome_volume_db.or(sub.metronome_volume_db);
                            }
                            Err(err) => {
                                tracing::debug!(
                                    "Nested '{nested_key}' metronome pref parse notice: {err}"
                                );
                            }
                        }
                    }
                }
                Ok(_non_obj) => {}
                Err(err) => {
                    tracing::debug!("Preferences root JSON parse notice: {err}");
                }
            }
        }
        if let Some(en) = parsed.metronome_enabled {
            self.core.state_mut().transport.metronome_enabled = en;
        }
        if let Some(vol) = parsed.metronome_volume_db {
            self.core.state_mut().transport.metronome_volume_db = vol;
        }
        if parsed.metronome_enabled.is_some() || parsed.metronome_volume_db.is_some() {
            self.post_worklet_cmd(&WorkletSetMetronomeCmd {
                msg_type: "set_metronome",
                enabled: self.core.state().transport.metronome_enabled,
                volume_db: self.core.state().transport.metronome_volume_db,
            });
        }
    }

    pub(crate) fn bind_fresh_project_scope(&mut self, next_id: &str) {
        self.has_explicit_project_id = true;
        self.project_id = String::from(next_id);
        self.opfs.set_project_id(String::from(next_id));
        self.idb.set_project_id(next_id);
        self.core = StudioCore::new();
        self.selective_undo.clear();
        self.bump_workspace_cache_epoch();
        let global_presets = self.load_user_device_presets_json();
        if global_presets.trim() != "[]" {
            self.sync_global_presets_into_preferences_json(&global_presets);
        }
        let global_song_presets = self.load_user_song_presets_json();
        if global_song_presets.trim() != "[]" {
            self.sync_global_song_presets_into_preferences_json(&global_song_presets);
        }
        let bpm = self.core.state().transport.bpm;
        self.jj_repo = crate::jj_vcs_bridge::build_initial_wasm_jj_repo("", bpm);
    }

    /// Resets `StudioCore`'s undo/redo history and `self.jj_repo` to start cleanly at the active
    /// project's current state so `jj_undo` never crosses into another project's history.
    pub(crate) fn rebaseline_active_project_history(&mut self) {
        let baseline_state = self.core.state.clone();
        let code = baseline_state.code_text.clone();
        let bpm = baseline_state.transport.bpm;
        self.core = StudioCore::with_state(baseline_state);
        self.selective_undo.clear();
        self.bump_workspace_cache_epoch();
        self.jj_repo = crate::jj_vcs_bridge::build_initial_wasm_jj_repo(&code, bpm);
        self.persist_jj_repo_to_stores();
    }

    pub(crate) fn sync_audio_worklet_after_project_switch(&mut self) {
        self.sync_all_samples_to_audio_worklet();
        self.sync_script_to_audio_worklet();
        self.sync_transport_to_audio_worklet();
    }

    pub(crate) fn save_raw_project_catalog_bytes(&mut self, bytes: &[u8]) {
        self.idb.put(IdbRecord::new(
            PROJECT_CATALOG_IDB_KEY,
            self.core.state().revision.0,
            bytes.to_vec(),
            now_epoch_ms() as f64,
        ));
        if !self.project_id.trim().is_empty()
            && let Err(err) = self.opfs.save_named_blob("projects_catalog.json", bytes)
        {
            tracing::warn!("save_raw_project_catalog_bytes OPFS warning: {err}");
        }
    }

    pub(crate) fn read_raw_project_catalog_bytes(&self) -> Option<alloc::vec::Vec<u8>> {
        if let Some(rec) = self.idb.get(PROJECT_CATALOG_IDB_KEY) {
            return Some(rec.data.clone());
        }
        self.opfs.read_named_blob("projects_catalog.json")
    }

    /// Hydrates the persisted multi-project catalog JSON from browser `IndexedDB` into
    /// this worker's stores so `list_projects` restores all saved projects across reloads (`M39.9`).
    pub fn hydrate_project_catalog_json(&mut self, json: &str) -> bool {
        let trimmed = json.trim();
        if trimmed.is_empty() {
            return false;
        }
        match serde_json::from_str::<alloc::vec::Vec<serde_json::Value>>(trimmed) {
            Ok(_) => {
                self.save_raw_project_catalog_bytes(trimmed.as_bytes());
                true
            }
            Err(err) => {
                tracing::warn!("hydrate_project_catalog_json invalid catalog JSON: {err}");
                false
            }
        }
    }

    /// Hydrates a saved project's serialized snapshot JSON into this worker's in-memory `IdbStore`
    /// mirror so `switch_project` after page reload restores the project's exact script (`M39.9`).
    pub fn hydrate_project_snapshot_json(&mut self, project_id: &str, json: &str) -> bool {
        let trimmed = json.trim();
        if trimmed.is_empty() {
            return false;
        }
        let norm_id = crate::opfs_store::normalize_project_id(project_id);
        let snap_key = alloc::format!("project:{norm_id}:snapshot");
        self.idb.put(IdbRecord::new(
            snap_key,
            self.core.state().revision.0,
            trimmed.as_bytes().to_vec(),
            now_epoch_ms() as f64,
        ));
        true
    }
}

#[cfg(test)]
mod opfs_error_tests {
    use tona_studio_protocol::{
        command::{AgentCommand, ClientEnvelope, StudioCommand},
        ids::{ClientSeq, Rev},
        server::{SaveStatus, ServerEnvelope},
    };

    use super::WasmStudioWorker;

    #[test]
    fn test_m37_1b_wasm_opfs_persistence_failure_surfaces_save_status_error() {
        let mut worker = WasmStudioWorker::for_project("m37_wasm_ok");
        assert!(matches!(
            worker.persist_preferences_to_stores(),
            SaveStatus::SavedLocal { .. }
        ));

        // Simulate unmounted/unavailable OPFS project handle
        worker.project_id.clear();
        let pref_status = worker.persist_preferences_to_stores();
        assert!(
            matches!(pref_status, SaveStatus::Error { ref message } if message.contains("OPFS")),
            "Expected SaveStatus::Error when OPFS project scope is unmounted, got: {pref_status:?}"
        );

        let env = worker.process_envelope(&ClientEnvelope::new(
            ClientSeq(1),
            Rev(1),
            StudioCommand::UpdatePreferences {
                preferences_json: String::from(r#"{"theme":"dark"}"#),
            },
        ));
        assert!(
            matches!(
                env,
                ServerEnvelope::SaveStatusChanged {
                    status: SaveStatus::Error { .. }
                }
            ),
            "UpdatePreferences must surface SaveStatus::Error on OPFS write failure, got: {env:?}"
        );

        let chat_env = worker.process_envelope(&ClientEnvelope::new(
            ClientSeq(2),
            Rev(1),
            StudioCommand::AgentChat(AgentCommand::Prompt {
                prompt: String::from("Add chord progression"),
                context_clip_id: None,
            }),
        ));
        assert!(
            matches!(
                chat_env,
                ServerEnvelope::SaveStatusChanged {
                    status: SaveStatus::Error { .. }
                }
            ),
            "AgentChat must surface SaveStatus::Error on OPFS write failure, got: {chat_env:?}"
        );
    }
}
