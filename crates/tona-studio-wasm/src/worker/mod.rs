//! Web Worker runtime hosting [`StudioCore`].
//!
//! Processes incoming [`ClientEnvelope`] commands in the browser Web Worker,
//! forwards DSP graph scripts and transport updates to `tonband_wasm` over a
//! [`MessagePort`](https://developer.mozilla.org/en-US/docs/Web/API/MessagePort),
//! ingests real-time audio telemetry from the `AudioWorklet` thread, and coordinates
//! with [`OpfsStore`] and [`IdbStore`] for persistence (`Track MC.7`, `M1.2`, `M27.2`).

mod commands_ext;
mod export_ext;
pub mod selective_undo;
mod telemetry_ext;

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
use core::{
    cell::RefCell,
    sync::atomic::{AtomicU64, Ordering},
};

use serde::Serialize;
pub use telemetry_ext::AudioWorkletTelemetrySnapshot;
use tona_studio_core::StudioCore;
use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand},
    ids::ClientSeq,
    intent::StudioIntent,
    server::{SaveStatus, ServerEnvelope, StudioSlice},
};
use wasm_bindgen::{JsCast, JsValue};

use crate::{
    idb_store::IdbStore,
    opfs_store::{OpfsStore, normalize_project_id},
    wasm_dtos::{
        WorkletLoadScriptCmd, WorkletSetNodeParamCmd, WorkletSetTrackSoloCmd, WorkletTransportCmd,
    },
};

pub(super) const SILENCE_DB: f32 = -120.0;
const MAX_OUTBOX_MESSAGES: usize = 64;
static NEXT_SAMPLE_BANK_GENERATION: AtomicU64 = AtomicU64::new(2);
static NEXT_WORKSPACE_CACHE_EPOCH: AtomicU64 = AtomicU64::new(1);

#[must_use]
fn next_sample_bank_generation() -> u64 {
    NEXT_SAMPLE_BANK_GENERATION.fetch_add(1, Ordering::Relaxed)
}

#[must_use]
pub(crate) fn next_workspace_cache_epoch() -> u64 {
    NEXT_WORKSPACE_CACHE_EPOCH.fetch_add(1, Ordering::Relaxed)
}

/// Returns the current wall-clock epoch timestamp in milliseconds (`js_sys::Date::now()` on
/// `wasm32`, `std::time::SystemTime` on native host test targets).
#[must_use]
pub(crate) fn now_epoch_ms() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        let ms = js_sys::Date::now();
        if ms.is_finite() && ms > 0.0 {
            ms as u64
        } else {
            1
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            Ok(dur) => match u64::try_from(dur.as_millis()) {
                Ok(ms) => ms.max(1),
                Err(_overflow) => u64::MAX,
            },
            Err(_before_epoch) => 1,
        }
    }
}

std::thread_local! {
    static AUDIO_WORKLET_PORT: RefCell<Option<JsValue>> = const { RefCell::new(None) };
}

/// State machine manager running inside a Web Worker.
#[derive(Debug)]
pub struct WasmStudioWorker {
    pub project_id: String,
    pub(crate) has_explicit_project_id: bool,
    pub core: StudioCore,
    pub opfs: OpfsStore,
    pub idb: IdbStore,
    pub last_format_is_postcard: bool,
    pub is_initialized: bool,
    pub last_audio_telemetry: Option<AudioWorkletTelemetrySnapshot>,
    pub audio_worklet_outbox: Vec<String>,
    pub sample_bank: BTreeMap<String, tonalang::runtime::SampleBuffer>,
    pub sample_bank_generation: u64,
    pub workspace_cache_epoch: u64,
    pub sample_wav_blobs: BTreeMap<String, Vec<u8>>,
    pub samples_manifest_dirty: bool,
    pub video_frame_counter: u64,
    pub jj_repo: tonalang::workspace::TonaJjRepo,
    pub(crate) jj_repo_dirty: bool,
    pub jj_clock_ms: u64,
    pub active_span_index: tonalang::types::ActiveSourceSpanIndex,
    pub(crate) active_span_index_dirty: bool,
    pub compiled_loop_length_beats: f64,
    pub collab_joined: bool,
    pub collab_local_peer_id: Option<String>,
    pub collab_last_heartbeat_ms: u64,
    pub peer_heartbeats_ms: BTreeMap<String, u64>,
    pub has_remote_agent_transport: bool,
    pub session_recording_armed: bool,
    pub session_recording_start_beat: f64,
    pub session_recorded_spans: Vec<tonalang::runtime::live_control::SessionRecordingSpan>,
    pub selective_undo: selective_undo::SelectiveTextUndoHistory,
    pub missing_policy: tonalang::capabilities::MissingPolicy,
    pub imported_manifest_json: Option<String>,
}

impl Default for WasmStudioWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl WasmStudioWorker {
    /// Creates a new `WasmStudioWorker` with default core state.
    #[must_use]
    pub fn new() -> Self {
        Self::with_core(StudioCore::new())
    }

    /// Creates a new `WasmStudioWorker` explicitly scoped to `project_id` (`#s=<hash>`).
    #[must_use]
    pub fn for_project(project_id: impl Into<String>) -> Self {
        let raw = project_id.into();
        let normalized = normalize_project_id(&raw);
        let mut worker = Self::with_core(StudioCore::new());
        worker.project_id.clone_from(&normalized);
        worker.has_explicit_project_id = true;
        worker.opfs = OpfsStore::new(normalized.clone());
        worker.idb = IdbStore::for_project(&normalized);
        worker
    }

    /// Creates a new worker wrapping an existing [`StudioCore`].
    #[must_use]
    pub fn with_core(core: StudioCore) -> Self {
        let jj_repo = crate::jj_vcs_bridge::build_initial_wasm_jj_repo(
            &core.state().code_text,
            core.state().transport.bpm,
        );
        Self {
            project_id: String::from("default_project"),
            has_explicit_project_id: false,
            core,
            opfs: OpfsStore::new("default_project"),
            idb: IdbStore::for_project("default_project"),
            last_format_is_postcard: false,
            is_initialized: true,
            last_audio_telemetry: None,
            audio_worklet_outbox: Vec::new(),
            sample_bank: BTreeMap::new(),
            sample_bank_generation: next_sample_bank_generation(),
            workspace_cache_epoch: next_workspace_cache_epoch(),
            sample_wav_blobs: BTreeMap::new(),
            samples_manifest_dirty: false,
            video_frame_counter: 0,
            jj_repo,
            jj_repo_dirty: false,
            jj_clock_ms: 1_700_000_000_000,
            active_span_index: tonalang::types::ActiveSourceSpanIndex::default(),
            active_span_index_dirty: false,
            compiled_loop_length_beats: 16.0,
            collab_joined: false,
            collab_local_peer_id: None,
            collab_last_heartbeat_ms: 0,
            peer_heartbeats_ms: BTreeMap::new(),
            has_remote_agent_transport: false,
            session_recording_armed: false,
            session_recording_start_beat: 0.0,
            session_recorded_spans: Vec::new(),
            selective_undo: selective_undo::SelectiveTextUndoHistory::default(),
            missing_policy: tonalang::capabilities::MissingPolicy::Error,
            imported_manifest_json: None,
        }
    }

    /// Scopes persistence (`OpfsStore` and `IdbStore`) to `raw_project_id` (`#s=<hash>`).
    /// When switching between two distinct explicit sessions, isolates snapshots so a fresh
    /// `#s=new_session` never inherits a previous session's draft.
    pub fn bind_or_switch_project(&mut self, raw_project_id: &str) {
        let trimmed = raw_project_id.trim();
        if trimmed.is_empty() {
            return;
        }
        let next_id = normalize_project_id(trimmed);
        if !self.has_explicit_project_id {
            self.project_id.clone_from(&next_id);
            self.opfs.set_project_id(next_id.clone());
            self.idb.set_project_id(&next_id);
            self.has_explicit_project_id = true;
            self.bump_workspace_cache_epoch();
            if self.core.state.code_text.trim().is_empty() && self.core.state.revision.0 <= 1 {
                self.hydrate_current_project_from_stores();
                self.selective_undo.clear();
            }
            return;
        }
        if self.project_id == next_id {
            return;
        }
        if !self.sample_wav_blobs.is_empty() {
            self.persist_samples_manifest_to_stores();
        }
        self.persist_jj_repo_to_stores();
        if !self.core.state.code_text.trim().is_empty() {
            match serde_json::to_vec(&self.core.state) {
                Ok(bytes) => {
                    if let Err(err) = self.opfs.save_snapshot(&bytes) {
                        tracing::warn!("bind_or_switch_project OPFS save warning: {err}");
                    }
                    self.idb.put_project_snapshot(
                        self.core.state.revision.0,
                        bytes,
                        now_epoch_ms() as f64,
                    );
                }
                Err(err) => {
                    tracing::warn!("bind_or_switch_project state serialize warning: {err}");
                }
            }
        }

        self.project_id.clone_from(&next_id);
        self.opfs.set_project_id(next_id.clone());
        self.idb.set_project_id(&next_id);
        self.last_audio_telemetry = None;
        self.active_span_index = tonalang::types::ActiveSourceSpanIndex::default();
        self.active_span_index_dirty = false;
        self.sample_bank.clear();
        self.bump_sample_bank_generation();
        self.bump_workspace_cache_epoch();
        self.sample_wav_blobs.clear();
        self.samples_manifest_dirty = false;
        self.imported_manifest_json = None;
        self.missing_policy = tonalang::capabilities::MissingPolicy::Error;
        crate::precompiled_worklet::invalidate_worklet_compile_cache();
        self.selective_undo.clear();
        self.core = StudioCore::new();
        self.selective_undo.clear();
        let bpm = self.core.state().transport.bpm;
        self.jj_repo = crate::jj_vcs_bridge::build_initial_wasm_jj_repo("", bpm);
        self.jj_repo_dirty = false;
        self.hydrate_current_project_from_stores();
    }

    pub(crate) fn bump_sample_bank_generation(&mut self) {
        self.sample_bank_generation = next_sample_bank_generation();
    }

    pub(crate) fn bump_workspace_cache_epoch(&mut self) {
        self.workspace_cache_epoch = next_workspace_cache_epoch();
    }

    pub(crate) fn hydrate_current_project_from_stores(&mut self) {
        self.bump_workspace_cache_epoch();
        let opfs_state: Option<tona_studio_core::StudioState> = match self.opfs.read_snapshot() {
            Ok(bytes) if !bytes.is_empty() => match serde_json::from_slice(&bytes) {
                Ok(state) => Some(state),
                Err(err) => {
                    tracing::warn!("hydrate_current_project_from_stores OPFS decode error: {err}");
                    None
                }
            },
            Ok(_) => None,
            Err(err) => {
                tracing::warn!("hydrate_current_project_from_stores OPFS read error: {err}");
                None
            }
        };
        let idb_state: Option<tona_studio_core::StudioState> = self
            .idb
            .get_project_snapshot()
            .filter(|rec| !rec.data.is_empty())
            .and_then(|rec| match serde_json::from_slice(&rec.data) {
                Ok(state) => Some(state),
                Err(err) => {
                    tracing::warn!("hydrate_current_project_from_stores IDB decode error: {err}");
                    None
                }
            });
        let restored_state = match (opfs_state, idb_state) {
            (Some(o), Some(i)) => {
                if i.revision.0 > o.revision.0 {
                    Some(i)
                } else {
                    Some(o)
                }
            }
            (Some(o), None) => Some(o),
            (None, Some(i)) => Some(i),
            (None, None) => None,
        };
        let had_snapshot = restored_state.is_some();
        if let Some(state) = restored_state {
            self.core = StudioCore::with_state(state);
            self.selective_undo.clear();
        }
        self.restore_project_samples_from_stores();
        self.restore_jj_repo_from_stores();
        if had_snapshot {
            self.refresh_active_span_index_from_code();
        }
    }

    pub(crate) fn refresh_active_span_index_from_code(&mut self) {
        if self.core.state().code_text.trim().is_empty() {
            self.active_span_index = tonalang::types::ActiveSourceSpanIndex::default();
            self.active_span_index_dirty = false;
            return;
        }
        let compiled = tonalang::lens::compile_cached_arc_with_virtual_files(
            &self.core.state().code_text,
            &self.core.state().workspace_files,
        );
        if let Some(ref graph) = compiled.graph {
            self.compiled_loop_length_beats = graph.loop_length_beats.max(4.0);
            self.active_span_index_dirty = true;
        }
    }

    pub(crate) fn ensure_active_span_index_ready(&mut self) {
        if !self.active_span_index_dirty {
            return;
        }
        self.active_span_index_dirty = false;
        if self.core.state().code_text.trim().is_empty() {
            self.active_span_index = tonalang::types::ActiveSourceSpanIndex::default();
            return;
        }
        let compiled = tonalang::lens::compile_cached_arc_with_virtual_files(
            &self.core.state().code_text,
            &self.core.state().workspace_files,
        );
        if let Some(ref graph) = compiled.graph {
            self.active_span_index = graph.build_active_source_span_index();
        }
    }

    /// Attaches a browser `MessagePort` connected to the `tonband_wasm` `AudioWorklet`
    /// and immediately synchronizes all custom samples, the active script, and transport state.
    pub fn set_audio_worklet_port(&mut self, port: JsValue) {
        AUDIO_WORKLET_PORT.with(|slot| {
            *slot.borrow_mut() = Some(port);
        });
        self.sync_all_samples_to_audio_worklet();
        self.sync_script_to_audio_worklet();
        self.sync_transport_to_audio_worklet();
    }

    /// Drains queued outbound `AudioWorklet` JSON messages for inspection or testing.
    pub fn drain_audio_worklet_messages(&mut self) -> Vec<String> {
        core::mem::take(&mut self.audio_worklet_outbox)
    }

    /// Serializes a strongly-typed `AudioWorklet` command DTO and posts it over `AUDIO_WORKLET_PORT`.
    pub(crate) fn post_worklet_cmd<T: Serialize>(&mut self, payload: &T) {
        let msg_json = match serde_json::to_string(payload) {
            Ok(json) => json,
            Err(err) => {
                tracing::warn!("Failed to serialize AudioWorklet command DTO: {err}");
                return;
            }
        };
        AUDIO_WORKLET_PORT.with(|slot| {
            let borrow = slot.borrow();
            let Some(port) = borrow.as_ref() else {
                return;
            };
            if !port.is_object() {
                return;
            }
            match js_sys::Reflect::get(port, &JsValue::from_str("postMessage")) {
                Ok(post_fn_val) => {
                    if let Some(post_fn) = post_fn_val.dyn_ref::<js_sys::Function>()
                        && let Err(err) = post_fn.call1(port, &JsValue::from_str(&msg_json))
                    {
                        tracing::debug!("AudioWorklet MessagePort postMessage error: {err:?}");
                    }
                }
                Err(err) => tracing::debug!("AudioWorklet MessagePort reflect error: {err:?}"),
            }
        });
        if self.audio_worklet_outbox.len() >= MAX_OUTBOX_MESSAGES {
            self.audio_worklet_outbox.remove(0);
        }
        self.audio_worklet_outbox.push(msg_json);
    }

    pub(crate) fn sync_script_to_audio_worklet(&mut self) {
        self.refresh_active_span_index_from_code();
        let code = self.core.state().code_text.clone();
        let rev = self.core.state().revision.0;
        self.post_worklet_cmd(&WorkletLoadScriptCmd {
            msg_type: "load_script",
            source: &code,
            rev,
        });
    }

    pub(crate) fn sync_transport_to_audio_worklet(&mut self) {
        let tr = self.core.state().transport.clone();
        let (num, den) = tr.time_signature;
        let beats_per_bar = if num > 0 && den > 0 {
            (f64::from(num) / f64::from(den) * 4.0).max(0.25)
        } else {
            4.0
        };
        self.post_worklet_cmd(&WorkletTransportCmd {
            msg_type: "transport",
            is_playing: tr.is_playing,
            is_recording: tr.is_recording,
            bpm: tr.bpm,
            beats_per_bar,
            playhead_beat: tr.playhead.0,
            loop_start: tr.loop_region.0.0,
            loop_end: tr.loop_region.1.0,
            loop_enabled: tr.loop_enabled,
        });
    }

    /// Handles an encoded [`ClientEnvelope`] payload (postcard or JSON)
    /// and returns the encoded [`ServerEnvelope`].
    pub fn handle_envelope_bytes(&mut self, envelope_bytes: &[u8]) -> Vec<u8> {
        let (envelope, is_postcard) = match decode_client_envelope(envelope_bytes) {
            Ok(pair) => pair,
            Err(reason) => {
                let reject = ServerEnvelope::Reject {
                    client_seq: ClientSeq(0),
                    code: 400,
                    reason,
                };
                return encode_server_envelope(&reject);
            }
        };

        self.last_format_is_postcard = is_postcard;
        let response = self.process_envelope(&envelope);
        encode_server_envelope(&response)
    }

    /// Dispatches a single decoded [`ClientEnvelope`] against [`StudioCore`].
    pub fn process_envelope(&mut self, envelope: &ClientEnvelope) -> ServerEnvelope {
        match &envelope.command {
            StudioCommand::ApplyIntent(intent) => {
                self.core.set_gesture_clock_ms(now_epoch_ms());
                let prev_code = self.core.state().code_text.clone();
                match self.core.apply_intent(intent.clone()) {
                    Ok(mut delta) => {
                        let next_code = self.core.state().code_text.clone();
                        if next_code != prev_code {
                            self.selective_undo
                                .record_local_edit(&prev_code, &next_code);
                        }
                        delta.last_applied_client_seq = Some(envelope.client_seq);
                        match intent {
                            StudioIntent::ToggleTrackSolo { track_id } => {
                                if let Some((name, soloed)) = self
                                    .core
                                    .state()
                                    .find_track(*track_id)
                                    .map(|t| (t.name.clone(), t.soloed))
                                {
                                    self.post_worklet_cmd(&WorkletSetTrackSoloCmd {
                                        msg_type: "set_track_solo",
                                        track_name: &name,
                                        solo: soloed,
                                    });
                                }
                            }
                            StudioIntent::ToggleTrackMute { track_id } => {
                                self.sync_script_to_audio_worklet();
                                if let Some((name, muted)) = self
                                    .core
                                    .state()
                                    .find_track(*track_id)
                                    .map(|t| (t.name.clone(), t.muted))
                                {
                                    self.post_worklet_cmd(&WorkletSetNodeParamCmd {
                                        msg_type: "set_node_parameter",
                                        node_name: &name,
                                        param_name: "muted",
                                        value: if muted { 1.0 } else { 0.0 },
                                    });
                                }
                            }
                            StudioIntent::SetTrackVolumeDb { track_id, volume } => {
                                self.sync_script_to_audio_worklet();
                                if let Some(name) = self
                                    .core
                                    .state()
                                    .find_track(*track_id)
                                    .map(|t| t.name.clone())
                                {
                                    self.post_worklet_cmd(&WorkletSetNodeParamCmd {
                                        msg_type: "set_node_parameter",
                                        node_name: &name,
                                        param_name: "volume_db",
                                        value: f64::from(volume.0),
                                    });
                                }
                            }
                            StudioIntent::SetTrackPan { track_id, pan } => {
                                self.sync_script_to_audio_worklet();
                                if let Some(name) = self
                                    .core
                                    .state()
                                    .find_track(*track_id)
                                    .map(|t| t.name.clone())
                                {
                                    self.post_worklet_cmd(&WorkletSetNodeParamCmd {
                                        msg_type: "set_node_parameter",
                                        node_name: &name,
                                        param_name: "pan",
                                        value: f64::from(pan.0),
                                    });
                                }
                            }
                            _ => {
                                self.sync_script_to_audio_worklet();
                            }
                        }
                        if matches!(
                            intent,
                            StudioIntent::SetTempoBpm { .. }
                                | StudioIntent::SetLoopRegion { .. }
                                | StudioIntent::ToggleLoop { .. }
                        ) || delta
                            .changed_slices
                            .iter()
                            .any(|s| matches!(s, StudioSlice::Transport(_)))
                        {
                            self.sync_transport_to_audio_worklet();
                        }
                        ServerEnvelope::StateDelta(delta)
                    }
                    Err(reject) => ServerEnvelope::Reject {
                        client_seq: envelope.client_seq,
                        code: reject.code,
                        reason: reject.reason,
                    },
                }
            }
            StudioCommand::Undo => self.apply_envelope_undo_or_redo(envelope.client_seq, false),
            StudioCommand::Redo => self.apply_envelope_undo_or_redo(envelope.client_seq, true),
            StudioCommand::Transport(cmd) => self.handle_transport(envelope.client_seq, cmd),
            StudioCommand::UpdatePreferences { preferences_json } => {
                self.handle_update_preferences(envelope.client_seq, preferences_json)
            }
            StudioCommand::BindShortcut {
                action,
                key_combination,
            } => self.handle_bind_shortcut(envelope.client_seq, action, key_combination),
            StudioCommand::SaveProject { .. } => {
                let raw_ops = self.core.state().op_seq;
                let op_count = raw_ops.min(u128::from(u32::MAX)) as u32;
                let save_result = match serde_json::to_vec(&self.core.state) {
                    Ok(snap) => {
                        self.idb.put_project_snapshot(
                            self.core.state.revision.0,
                            snap.clone(),
                            now_epoch_ms() as f64,
                        );
                        self.opfs.save_snapshot(&snap)
                    }
                    Err(err) => {
                        tracing::error!("Failed to serialize state snapshot: {err}");
                        Err(alloc::format!("Serialization error: {err}"))
                    }
                };

                let status = match save_result {
                    Ok(_) => SaveStatus::SavedLocal {
                        local_ops_count: op_count,
                    },
                    Err(storage_err) => {
                        tracing::error!(
                            "Failed to persist project snapshot to OPFS: {storage_err}"
                        );
                        SaveStatus::Error {
                            message: alloc::format!("OPFS storage error: {storage_err}"),
                        }
                    }
                };
                ServerEnvelope::SaveStatusChanged { status }
            }
            StudioCommand::OpenProject { path } => {
                self.handle_open_project(envelope.client_seq, path)
            }
            StudioCommand::ExportFile {
                format,
                output_path,
                sample_rate,
            } => self.handle_export_file(format, output_path, *sample_rate),
            StudioCommand::AgentChat(cmd) => self.handle_agent_chat(envelope.client_seq, cmd),
            StudioCommand::Collab(cmd) => self.handle_collab(envelope.client_seq, cmd),
        }
    }

    fn apply_envelope_undo_or_redo(
        &mut self,
        client_seq: ClientSeq,
        is_redo: bool,
    ) -> ServerEnvelope {
        let label = if is_redo { "Redo" } else { "Undo" };
        let jj_desc = if is_redo {
            "Redo working copy"
        } else {
            "Undo working copy"
        };
        let empty_reason = if is_redo {
            "Nothing to redo"
        } else {
            "Nothing to undo"
        };
        let delta_opt = if self.selective_undo.has_remote_edits() {
            let current_code = self.core.state().code_text.clone();
            self.selective_undo
                .apply_selective_step(&current_code, is_redo)
                .map(|next_code| {
                    self.core.apply_remote_code_sync(next_code);
                    let op_id = self.core.state_mut().next_op_id();
                    let mut delta = tona_studio_protocol::server::StateDelta::new(
                        op_id,
                        label,
                        tona_studio_protocol::server::DomainKind::Code,
                    );
                    delta.rev = self.core.state().revision;
                    delta.changed_slices =
                        tona_studio_core::slices::extract_all_slices(self.core.state());
                    delta
                })
        } else {
            let prev_code = self.core.state().code_text.clone();
            let res = if is_redo {
                self.core.redo()
            } else {
                self.core.undo()
            };
            if res.is_some() && self.core.state().code_text != prev_code {
                self.selective_undo.mirror_solo_step(is_redo);
            }
            res
        };
        if let Some(mut delta) = delta_opt {
            delta.last_applied_client_seq = Some(client_seq);
            self.sync_working_copy_to_jj_repo(jj_desc);
            self.sync_script_to_audio_worklet();
            if delta
                .changed_slices
                .iter()
                .any(|s| matches!(s, StudioSlice::Transport(_)))
            {
                self.sync_transport_to_audio_worklet();
            }
            ServerEnvelope::StateDelta(delta)
        } else {
            ServerEnvelope::Reject {
                client_seq,
                code: 400,
                reason: String::from(empty_reason),
            }
        }
    }
}

/// Decodes bytes into [`ClientEnvelope`], detecting whether it was JSON or Postcard.
fn decode_client_envelope(bytes: &[u8]) -> Result<(ClientEnvelope, bool), String> {
    let is_likely_json = bytes
        .iter()
        .find(|&&b| !b.is_ascii_whitespace())
        .is_some_and(|&b| b == b'{');

    if is_likely_json {
        match serde_json::from_slice::<ClientEnvelope>(bytes) {
            Ok(env) => Ok((env, false)),
            Err(json_err) => match postcard::from_bytes::<ClientEnvelope>(bytes) {
                Ok(env) => Ok((env, true)),
                Err(bin_err) => Err(format!(
                    "Failed to deserialize ClientEnvelope from JSON ({json_err}) or postcard ({bin_err})"
                )),
            },
        }
    } else {
        match postcard::from_bytes::<ClientEnvelope>(bytes) {
            Ok(env) => Ok((env, true)),
            Err(bin_err) => match serde_json::from_slice::<ClientEnvelope>(bytes) {
                Ok(env) => Ok((env, false)),
                Err(json_err) => Err(format!(
                    "Failed to deserialize ClientEnvelope from postcard ({bin_err}) or JSON ({json_err})"
                )),
            },
        }
    }
}

/// Encodes [`ServerEnvelope`] into JSON bytes for universal JS/Web Worker compatibility.
pub(super) fn encode_server_envelope(envelope: &ServerEnvelope) -> Vec<u8> {
    match serde_json::to_vec(envelope) {
        Ok(bytes) => bytes,
        Err(err) => {
            tracing::error!("Failed to encode ServerEnvelope: {err}");
            b"{}".to_vec()
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod wave_r4_selective_undo_tests {
    use tona_studio_protocol::{
        command::{ClientEnvelope, StudioCommand},
        ids::{ClientSeq, Rev},
        intent::StudioIntent,
    };

    use super::WasmStudioWorker;

    #[test]
    fn gate_r_wasm_solo_non_code_undo_preserves_selective_undo_and_remote_noop_and_hydration() {
        // 1. Solo non-code undo (ToggleTrackSolo) MUST NOT pop real code edits off selective_undo!
        let mut worker = WasmStudioWorker::new();
        let initial = r#"bpm: 120
kick = Drum(#kick, punch: 0.50)
bass = Saw(cutoff: 400hz)
"#;
        let (_init_resp, init_mut) = worker.apply_mutated_code_verbatim(String::from(initial));
        assert!(init_mut);
        let edited = r#"bpm: 120
kick = Drum(#kick, punch: 0.88)
bass = Saw(cutoff: 400hz)
"#;
        let (_edit_resp, edit_mut) = worker.apply_mutated_code_verbatim(String::from(edited));
        assert!(edit_mut);
        let track_id = worker
            .core
            .state()
            .tracks
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case("kick"))
            .expect("kick track")
            .id;
        let _solo = worker.process_envelope(&ClientEnvelope {
            client_seq: ClientSeq(1),
            base_rev: Rev(worker.core.state().revision.0),
            command: StudioCommand::ApplyIntent(StudioIntent::ToggleTrackSolo { track_id }),
        });
        // Undo the non-code ToggleTrackSolo via envelope Undo -> code_text unchanged, selective_undo MUST retain punch edit!
        let _undo_solo = worker.process_envelope(&ClientEnvelope {
            client_seq: ClientSeq(2),
            base_rev: Rev(worker.core.state().revision.0),
            command: StudioCommand::Undo,
        });
        assert_eq!(worker.core.state().code_text, edited);

        // Also test bridge execute_undo_or_redo path on a non-code ToggleTrackSolo!
        let _solo2 = worker.process_envelope(&ClientEnvelope {
            client_seq: ClientSeq(3),
            base_rev: Rev(worker.core.state().revision.0),
            command: StudioCommand::ApplyIntent(StudioIntent::ToggleTrackSolo { track_id }),
        });
        let (_resp, did_undo) = worker.execute_undo_or_redo(false);
        assert!(did_undo);
        assert_eq!(worker.core.state().code_text, edited);

        // Now receive a remote edit on bass; selective undo MUST still revert our local punch 0.88 -> 0.50 while keeping remote bass 900hz!
        let remote = r#"bpm: 120
kick = Drum(#kick, punch: 0.88)
bass = Saw(cutoff: 900hz)
"#;
        let (_r, _) = worker.apply_remote_code_sync_verbatim(String::from(remote));
        let (_u, did_sel) = worker.execute_undo_or_redo(false);
        assert!(did_sel);
        assert!(
            worker.core.state().code_text.contains("punch: 0.50"),
            "Selective undo must revert local punch edit after solo non-code undo, got:\n{}",
            worker.core.state().code_text
        );
        assert!(
            worker.core.state().code_text.contains("cutoff: 900hz"),
            "Selective undo must preserve concurrent remote bass edit, got:\n{}",
            worker.core.state().code_text
        );

        // 2. No-op remote sync (`prev_code == new_source`) MUST activate selective remote mode!
        let mut w_noop = WasmStudioWorker::new();
        let seed = r#"bpm: 124
lead = PolySynth(cutoff: 1000hz)
"#;
        let (_seed_resp, seed_mut) = w_noop.apply_mutated_code_verbatim(String::from(seed));
        assert!(seed_mut);
        assert!(!w_noop.selective_undo.has_remote_edits());
        let (_resp, mutated) = w_noop.apply_remote_code_sync_verbatim(String::from(seed));
        assert!(!mutated);
        assert!(
            w_noop.selective_undo.has_remote_edits(),
            "No-op remote sync must mark selective_undo remote edits active"
        );

        // 3. OPFS/IDB hydration on initial bind_or_switch_project MUST clear stale selective_undo!
        let mut w_hyd = WasmStudioWorker::new();
        let mut saved_state = tona_studio_core::StudioState::default();
        saved_state.code_text = String::from(
            r#"bpm: 132
lead = Saw()
"#,
        );
        let bytes = serde_json::to_vec(&saved_state).expect("ser state");
        let mut opfs_seed = crate::OpfsStore::new("hyd_proj");
        let _saved_bytes = opfs_seed.save_snapshot(&bytes).expect("seed opfs");
        w_hyd
            .selective_undo
            .record_local_edit("bpm: 120\n", "bpm: 128\n");
        w_hyd
            .selective_undo
            .observe_remote_edit("bpm: 128\n", "bpm: 128\n");
        assert!(w_hyd.selective_undo.has_remote_edits());
        w_hyd.bind_or_switch_project("hyd_proj");
        assert!(
            !w_hyd.selective_undo.has_remote_edits(),
            "Hydrating snapshot from OPFS/IDB must clear selective_undo"
        );
        assert!(
            w_hyd
                .selective_undo
                .apply_selective_step(&w_hyd.core.state().code_text, false)
                .is_none(),
            "Stale selective_undo entries must be cleared after hydration"
        );
    }
}
