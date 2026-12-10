//! Extended `ClientEnvelope` / `StudioCommand` handlers for [`WasmStudioWorker`] (`M27.2`).
//!
//! Closes `UpdatePreferences`, `BindShortcut`, `OpenProject`, `TransportCommand::SetRecording`,
//! `AgentCommand::{Prompt, AcceptDiff, RejectDiff, Cancel}`, and
//! `CollabCommand::{Join, Leave, Heartbeat, SendChat}` (export handlers live in `export_ext`).

use alloc::{format, string::String};

use serde::Deserialize;
use tona_studio_core::{
    apply_shortcut_binding_json, extract_all_slices, extract_arrangement_slice,
    extract_preferences_slice, extract_transport_slice, extract_workspace_slice,
    merge_preferences_json,
};
use tona_studio_protocol::{
    command::TransportCommand,
    ids::{Beat, ClientSeq},
    server::{SaveStatus, ServerEnvelope, StateDelta, StudioSlice},
};

#[cfg(target_arch = "wasm32")]
use super::AUDIO_WORKLET_PORT;
use super::{MAX_OUTBOX_MESSAGES, WasmStudioWorker, now_epoch_ms};
use crate::{
    idb_store::IdbRecord,
    opfs_store::{
        GLOBAL_USER_DEVICE_PRESETS_KEY, GLOBAL_USER_SONG_PRESETS_KEY, JJ_REPO_NAMED_BLOB,
        normalize_project_id,
    },
    wasm_dtos::{
        WorkletCalibrationToneCmd, WorkletSetMetronomeCmd, WorkletStartTakeRecCmd,
        WorkletStopTakeRecCmd,
    },
};

mod agent_and_collab;
const DEFAULT_RECORDING_INPUT_TRACK: &str = "input_1";
pub(super) const REJECT_BAD_REQUEST: u32 = 400;

/// Friendly user-facing inline guidance emitted when no Co-Producer LLM endpoint is configured (`M40.1`).
pub(super) const WASM_AGENT_CONFIG_REQUIRED_GUIDANCE: &str = "AI Co-Producer needs a compatible OpenAI or Gemini API endpoint. Open Studio Settings -> AI Co-Producer to enter your Endpoint URL and model name, or configure TONA_LLM_ENDPOINT or OPENAI_BASE_URL on the server.";

/// Global `IdbStore` key holding the durable multi-project catalog (`M39.9`).
pub(super) const PROJECT_CATALOG_IDB_KEY: &str = "__tona_projects_catalog__";

#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct WasmAudioPreferencesPayload {
    #[serde(default)]
    theme: Option<String>,
    #[serde(default, alias = "quantize_grid")]
    default_quantize_grid: Option<String>,
    #[serde(default, alias = "metronomeEnabled")]
    metronome_enabled: Option<bool>,
    #[serde(default, alias = "metronomeVolumeDb")]
    metronome_volume_db: Option<f32>,
    #[serde(
        default,
        alias = "test_tone_enabled",
        alias = "testToneEnabled",
        alias = "calibrationTestToneActive",
        alias = "calibrationTestToneEnabled",
        alias = "calibration_test_tone"
    )]
    calibration_test_tone_enabled: Option<bool>,
    #[serde(
        default,
        alias = "test_tone_frequency_hz",
        alias = "testToneFrequencyHz",
        alias = "calibrationTestToneFrequencyHz",
        alias = "frequency_hz"
    )]
    calibration_test_tone_frequency_hz: Option<f32>,
    #[serde(
        default,
        alias = "test_tone_level_db",
        alias = "testToneLevelDb",
        alias = "calibrationTestToneLevelDb",
        alias = "level_db"
    )]
    calibration_test_tone_level_db: Option<f32>,
}

impl WasmStudioWorker {
    /// Friendly user-facing inline guidance emitted when no Co-Producer LLM endpoint is configured (`M40.1`).
    pub const AGENT_CONFIG_REQUIRED_GUIDANCE: &str = WASM_AGENT_CONFIG_REQUIRED_GUIDANCE;
    /// Persists the current `StudioCore` state snapshot to `OpfsStore` and `IdbStore`,
    /// returning [`SaveStatus::Error`] honestly if OPFS or JSON serialization fails.
    pub fn persist_state_to_opfs_and_idb(&mut self) -> SaveStatus {
        if self.project_id.trim().is_empty() {
            let message = String::from("OPFS storage error: project_id is unmounted or empty");
            tracing::error!("{message}");
            return SaveStatus::Error { message };
        }
        let raw_ops = self.core.state().op_seq;
        let local_ops_count = raw_ops.min(u128::from(u32::MAX)) as u32;
        let snap_bytes = match serde_json::to_vec(&self.core.state) {
            Ok(bytes) => bytes,
            Err(err) => {
                let message = format!("State snapshot serialization error: {err}");
                tracing::error!("{message}");
                return SaveStatus::Error { message };
            }
        };
        if let Err(err) = self.opfs.save_snapshot(&snap_bytes) {
            let message = format!("OPFS snapshot save error: {err}");
            tracing::error!("{message}");
            return SaveStatus::Error { message };
        }
        self.idb.put_project_snapshot(
            self.core.state.revision.0,
            snap_bytes,
            now_epoch_ms() as f64,
        );
        SaveStatus::SavedLocal { local_ops_count }
    }

    pub fn persist_preferences_to_stores(&mut self) -> SaveStatus {
        if self.project_id.trim().is_empty() {
            let message = String::from("OPFS storage error: project_id is unmounted or empty");
            tracing::error!("{message}");
            return SaveStatus::Error { message };
        }
        let prefs_bytes = self.core.state().preferences_json.as_bytes().to_vec();
        if let Err(err) = self.opfs.save_named_blob("preferences.json", &prefs_bytes) {
            let message = format!("OPFS preferences save error: {err}");
            tracing::error!("{message}");
            return SaveStatus::Error { message };
        }
        let pref_key = self.idb.scoped_key("preferences");
        self.idb.put(IdbRecord::new(
            pref_key,
            self.core.state().revision.0,
            prefs_bytes,
            now_epoch_ms() as f64,
        ));
        self.persist_state_to_opfs_and_idb()
    }

    /// Persists serialized user device presets JSON under the project-independent global key
    /// (`__tona_user_device_presets__`) so presets survive browser reloads and are shared across
    /// all projects (`M39.5`, `M40.1`).
    pub fn persist_user_device_presets_json(&mut self, presets_json: &str) -> SaveStatus {
        if self.project_id.trim().is_empty() {
            let message = String::from("OPFS storage error: project_id is unmounted or empty");
            tracing::error!("{message}");
            return SaveStatus::Error { message };
        }
        let bytes = presets_json.as_bytes().to_vec();
        if let Err(err) = self
            .opfs
            .save_global_blob(GLOBAL_USER_DEVICE_PRESETS_KEY, &bytes)
        {
            let message = format!("Global user device presets save error: {err}");
            tracing::error!("{message}");
            return SaveStatus::Error { message };
        }
        self.idb.put(IdbRecord::new(
            String::from(GLOBAL_USER_DEVICE_PRESETS_KEY),
            self.core.state().revision.0,
            bytes,
            now_epoch_ms() as f64,
        ));
        self.sync_global_presets_into_preferences_json(presets_json);
        self.core.state_mut().bump_revision();
        self.core.state_mut().slice_versions.bump_preferences();
        self.persist_preferences_to_stores()
    }

    pub(crate) fn sync_global_presets_into_preferences_json(&mut self, presets_json: &str) {
        let trimmed = presets_json.trim();
        if trimmed.is_empty() {
            return;
        }
        let wrapped = format!(r#"{{"user_device_presets":{trimmed}}}"#);
        let merged = merge_preferences_json(&self.core.state().preferences_json, &wrapped);
        self.core.state_mut().preferences_json = merged;
    }

    /// Loads persisted user device presets JSON from the project-independent global store
    /// (`__tona_user_device_presets__`), with seamless fallback for legacy project-scoped presets (`M40.1`).
    #[must_use]
    pub fn load_user_device_presets_json(&self) -> String {
        if let Some(bytes) = self.opfs.read_global_blob(GLOBAL_USER_DEVICE_PRESETS_KEY) {
            match String::from_utf8(bytes) {
                Ok(text) if !text.trim().is_empty() => return text,
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!("Invalid UTF-8 in global user_device_presets: {err}");
                }
            }
        }
        if let Some(rec) = self.idb.get(GLOBAL_USER_DEVICE_PRESETS_KEY) {
            match String::from_utf8(rec.data.clone()) {
                Ok(text) if !text.trim().is_empty() => return text,
                Ok(_) => {}
                Err(err) => tracing::warn!("Invalid UTF-8 in IDB global presets: {err}"),
            }
        }
        if let Some(bytes) = self.opfs.read_named_blob("user_device_presets.json") {
            match String::from_utf8(bytes) {
                Ok(text) if !text.trim().is_empty() => return text,
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!("Invalid UTF-8 in legacy OPFS user_device_presets.json: {err}");
                }
            }
        }
        let legacy_key = self.idb.scoped_key("user_device_presets");
        if let Some(rec) = self.idb.get(&legacy_key) {
            match String::from_utf8(rec.data.clone()) {
                Ok(text) if !text.trim().is_empty() => return text,
                Ok(_) => {}
                Err(err) => tracing::warn!("Invalid UTF-8 in legacy IDB presets: {err}"),
            }
        }
        match serde_json::from_str::<serde_json::Value>(&self.core.state().preferences_json) {
            Ok(val) => {
                if let Some(arr) = val.get("user_device_presets").filter(|v| v.is_array()) {
                    match serde_json::to_string(arr) {
                        Ok(serialized) => return serialized,
                        Err(err) => {
                            tracing::debug!("user_device_presets serialize fallback: {err}");
                        }
                    }
                }
            }
            Err(err) => tracing::debug!("preferences_json parse fallback: {err}"),
        }
        String::from("[]")
    }

    /// Persists serialized user song/template presets JSON under the project-independent global key
    /// (`__tona_user_song_presets__`) so saved song presets survive browser reloads across projects.
    pub fn persist_user_song_presets_json(&mut self, presets_json: &str) -> SaveStatus {
        if self.project_id.trim().is_empty() {
            let message = String::from("OPFS storage error: project_id is unmounted or empty");
            tracing::error!("{message}");
            return SaveStatus::Error { message };
        }
        let bytes = presets_json.as_bytes().to_vec();
        if let Err(err) = self
            .opfs
            .save_global_blob(GLOBAL_USER_SONG_PRESETS_KEY, &bytes)
        {
            let message = format!("Global user song presets save error: {err}");
            tracing::error!("{message}");
            return SaveStatus::Error { message };
        }
        self.idb.put(IdbRecord::new(
            String::from(GLOBAL_USER_SONG_PRESETS_KEY),
            self.core.state().revision.0,
            bytes,
            now_epoch_ms() as f64,
        ));
        self.sync_global_song_presets_into_preferences_json(presets_json);
        self.core.state_mut().bump_revision();
        self.core.state_mut().slice_versions.bump_preferences();
        self.persist_preferences_to_stores()
    }

    pub(crate) fn sync_global_song_presets_into_preferences_json(&mut self, presets_json: &str) {
        let trimmed = presets_json.trim();
        if trimmed.is_empty() {
            return;
        }
        let wrapped = format!(r#"{{"user_song_presets":{trimmed}}}"#);
        let merged = merge_preferences_json(&self.core.state().preferences_json, &wrapped);
        self.core.state_mut().preferences_json = merged;
    }

    /// Loads persisted user song presets JSON from `__tona_user_song_presets__`.
    #[must_use]
    pub fn load_user_song_presets_json(&self) -> String {
        if let Some(bytes) = self.opfs.read_global_blob(GLOBAL_USER_SONG_PRESETS_KEY) {
            match String::from_utf8(bytes) {
                Ok(text) if !text.trim().is_empty() => return text,
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!("Invalid UTF-8 in global user_song_presets: {err}");
                }
            }
        }
        if let Some(rec) = self.idb.get(GLOBAL_USER_SONG_PRESETS_KEY) {
            match String::from_utf8(rec.data.clone()) {
                Ok(text) if !text.trim().is_empty() => return text,
                Ok(_) => {}
                Err(err) => tracing::warn!("Invalid UTF-8 in IDB global song presets: {err}"),
            }
        }
        String::from("[]")
    }

    /// Hydrates a durable named blob (`__tona_user_device_presets__`, `__tona_user_song_presets__`,
    /// `<project>/jj_repo.json`, `<project>/preferences.json`, etc.) into [`crate::OpfsStore`].
    pub fn hydrate_persisted_named_blob(&mut self, key: &str, data: &[u8]) -> bool {
        let trimmed = key.trim();
        if trimmed.is_empty() || !self.opfs.hydrate_persisted_blob(trimmed, data) {
            return false;
        }
        if trimmed == GLOBAL_USER_DEVICE_PRESETS_KEY {
            self.idb.put(IdbRecord::new(
                String::from(GLOBAL_USER_DEVICE_PRESETS_KEY),
                self.core.state().revision.0,
                data.to_vec(),
                now_epoch_ms() as f64,
            ));
            match core::str::from_utf8(data) {
                Ok(text) if !text.trim().is_empty() => {
                    self.sync_global_presets_into_preferences_json(text);
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!("hydrate_persisted_named_blob preset UTF-8 warning: {err}");
                }
            }
            return true;
        }
        if trimmed == GLOBAL_USER_SONG_PRESETS_KEY {
            self.idb.put(IdbRecord::new(
                String::from(GLOBAL_USER_SONG_PRESETS_KEY),
                self.core.state().revision.0,
                data.to_vec(),
                now_epoch_ms() as f64,
            ));
            match core::str::from_utf8(data) {
                Ok(text) if !text.trim().is_empty() => {
                    self.sync_global_song_presets_into_preferences_json(text);
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!("hydrate_persisted_named_blob song preset UTF-8 warning: {err}");
                }
            }
            return true;
        }
        let active_jj_key = self.opfs.scoped_blob_key(JJ_REPO_NAMED_BLOB);
        if trimmed == active_jj_key {
            self.restore_jj_repo_from_stores();
        }
        true
    }

    /// Posts decoded sample PCM to `AudioWorklet` as a zero-JSON binary `Float32Array` with
    /// transferable `ArrayBuffer` (`M40.1`).
    pub(crate) fn post_worklet_sample_pcm_binary(
        &mut self,
        sample_name: &str,
        decoded: &tonalang::runtime::SampleBuffer,
    ) {
        self.post_worklet_sample_pcm_binary_with_aliases(sample_name, &[], decoded);
    }

    /// Posts decoded sample PCM once to `AudioWorklet` with an optional list of deduplicated
    /// logical path `aliases` sharing the exact same SHA-256 audio buffer (`M40.1`).
    pub(crate) fn post_worklet_sample_pcm_binary_with_aliases(
        &mut self,
        sample_name: &str,
        aliases: &[String],
        decoded: &tonalang::runtime::SampleBuffer,
    ) {
        #[derive(serde::Serialize)]
        struct WorkletLoadSamplePcmAliasSummary<'a> {
            #[serde(rename = "type")]
            msg_type: &'static str,
            #[serde(rename = "sampleName")]
            sample_name: &'a str,
            #[serde(skip_serializing_if = "<[String]>::is_empty")]
            aliases: &'a [String],
            pcm: &'a [f32],
            #[serde(rename = "sampleRate")]
            sample_rate: f32,
            channels: usize,
        }

        let channels = decoded.channels.max(1);
        let serialized_summary = if aliases.is_empty() {
            serde_json::to_string(&crate::wasm_dtos::WorkletLoadSamplePcmCmd {
                msg_type: "load_sample_pcm",
                sample_name,
                pcm: &[],
                sample_rate: decoded.sample_rate,
                channels,
            })
        } else {
            serde_json::to_string(&WorkletLoadSamplePcmAliasSummary {
                msg_type: "load_sample_pcm",
                sample_name,
                aliases,
                pcm: &[],
                sample_rate: decoded.sample_rate,
                channels,
            })
        };
        match serialized_summary {
            Ok(summary_json) => {
                if self.audio_worklet_outbox.len() >= MAX_OUTBOX_MESSAGES {
                    self.audio_worklet_outbox.remove(0);
                }
                self.audio_worklet_outbox.push(summary_json);
            }
            Err(err) => tracing::debug!("WorkletLoadSamplePcmCmd summary error: {err}"),
        }

        #[cfg(target_arch = "wasm32")]
        AUDIO_WORKLET_PORT.with(|slot| {
            let borrow = slot.borrow();
            let Some(port) = borrow.as_ref() else {
                return;
            };
            if !port.is_object() {
                return;
            }
            let post_fn_val =
                match js_sys::Reflect::get(port, &wasm_bindgen::JsValue::from_str("postMessage")) {
                    Ok(v) => v,
                    Err(err) => {
                        tracing::debug!("AudioWorklet MessagePort reflect error: {err:?}");
                        return;
                    }
                };
            let Some(post_fn) = wasm_bindgen::JsCast::dyn_ref::<js_sys::Function>(&post_fn_val)
            else {
                return;
            };
            let msg_obj = js_sys::Object::new();
            let pcm_js = js_sys::Float32Array::from(decoded.data.as_slice());
            let transfer_arr = js_sys::Array::of1(&pcm_js.buffer());
            let set_prop = |k: &str, v: &wasm_bindgen::JsValue| -> bool {
                match js_sys::Reflect::set(&msg_obj, &wasm_bindgen::JsValue::from_str(k), v) {
                    Ok(flag) => flag,
                    Err(err) => {
                        tracing::debug!("post_worklet_sample_pcm_binary set '{k}' error: {err:?}");
                        false
                    }
                }
            };
            let mut props_ok =
                set_prop("type", &wasm_bindgen::JsValue::from_str("load_sample_pcm"))
                    && set_prop("sampleName", &wasm_bindgen::JsValue::from_str(sample_name))
                    && set_prop("pcm", pcm_js.as_ref())
                    && set_prop(
                        "sampleRate",
                        &wasm_bindgen::JsValue::from_f64(f64::from(decoded.sample_rate)),
                    )
                    && set_prop(
                        "channels",
                        &wasm_bindgen::JsValue::from_f64(channels as f64),
                    );
            if props_ok && !aliases.is_empty() {
                let aliases_js = js_sys::Array::new();
                for alias in aliases {
                    aliases_js.push(&wasm_bindgen::JsValue::from_str(alias));
                }
                props_ok = set_prop("aliases", aliases_js.as_ref());
            }
            if !props_ok {
                return;
            }
            if let Err(xfer_err) = post_fn.call2(port, msg_obj.as_ref(), transfer_arr.as_ref()) {
                tracing::debug!("AudioWorklet binary PCM transfer fallback: {xfer_err:?}");
                if let Err(err) = post_fn.call1(port, msg_obj.as_ref()) {
                    tracing::debug!("AudioWorklet binary PCM postMessage error: {err:?}");
                }
            }
        });
    }

    pub(super) fn handle_update_preferences(
        &mut self,
        client_seq: ClientSeq,
        preferences_json: &str,
    ) -> ServerEnvelope {
        let prev_metro_enabled = self.core.state().transport.metronome_enabled;
        let prev_metro_vol = self.core.state().transport.metronome_volume_db;

        let merged = merge_preferences_json(&self.core.state().preferences_json, preferences_json);
        self.core.state_mut().preferences_json = merged;

        let mut parsed = match serde_json::from_str::<WasmAudioPreferencesPayload>(preferences_json)
        {
            Ok(p) => p,
            Err(err) => {
                tracing::warn!("UpdatePreferences payload parse warning: {err}");
                WasmAudioPreferencesPayload::default()
            }
        };
        if parsed.calibration_test_tone_enabled.is_none()
            || parsed.metronome_enabled.is_none()
            || parsed.metronome_volume_db.is_none()
        {
            match serde_json::from_str::<serde_json::Value>(preferences_json) {
                Ok(serde_json::Value::Object(root_obj)) => {
                    for nested_key in ["audio", "device", "calibration", "warp"] {
                        if let Some(sub_val) = root_obj.get(nested_key) {
                            match serde_json::from_value::<WasmAudioPreferencesPayload>(
                                sub_val.clone(),
                            ) {
                                Ok(sub_parsed) => {
                                    if parsed.calibration_test_tone_enabled.is_none() {
                                        parsed.calibration_test_tone_enabled =
                                            sub_parsed.calibration_test_tone_enabled;
                                    }
                                    if parsed.calibration_test_tone_frequency_hz.is_none() {
                                        parsed.calibration_test_tone_frequency_hz =
                                            sub_parsed.calibration_test_tone_frequency_hz;
                                    }
                                    if parsed.calibration_test_tone_level_db.is_none() {
                                        parsed.calibration_test_tone_level_db =
                                            sub_parsed.calibration_test_tone_level_db;
                                    }
                                    if parsed.metronome_enabled.is_none() {
                                        parsed.metronome_enabled = sub_parsed.metronome_enabled;
                                    }
                                    if parsed.metronome_volume_db.is_none() {
                                        parsed.metronome_volume_db = sub_parsed.metronome_volume_db;
                                    }
                                }
                                Err(err) => {
                                    tracing::debug!(
                                        "Nested '{nested_key}' preferences parse notice: {err}"
                                    );
                                }
                            }
                        }
                    }
                }
                Ok(_non_obj) => {}
                Err(err) => {
                    tracing::debug!("Preferences root JSON object parse notice: {err}");
                }
            }
        }

        if let Some(theme) = parsed.theme {
            self.core.state_mut().theme = theme;
        }
        if let Some(q) = parsed.default_quantize_grid {
            self.core
                .state_mut()
                .preferences
                .project
                .default_quantize_grid = q;
        }
        if let Some(metro_enabled) = parsed.metronome_enabled {
            self.core.state_mut().transport.metronome_enabled = metro_enabled;
        }
        if let Some(metro_vol_db) = parsed.metronome_volume_db {
            self.core.state_mut().transport.metronome_volume_db = metro_vol_db;
        }
        if parsed.metronome_enabled.is_some() || parsed.metronome_volume_db.is_some() {
            let cmd = WorkletSetMetronomeCmd {
                msg_type: "set_metronome",
                enabled: self.core.state().transport.metronome_enabled,
                volume_db: self.core.state().transport.metronome_volume_db,
            };
            self.post_worklet_cmd(&cmd);
        }
        if let Some(tone_enabled) = parsed.calibration_test_tone_enabled {
            let cmd = WorkletCalibrationToneCmd {
                msg_type: "set_calibration_test_tone",
                enabled: tone_enabled,
                frequency_hz: f64::from(parsed.calibration_test_tone_frequency_hz.unwrap_or(440.0)),
                level_db: f64::from(parsed.calibration_test_tone_level_db.unwrap_or(-12.0)),
            };
            self.post_worklet_cmd(&cmd);
        }

        self.core.state_mut().bump_revision();
        self.core.state_mut().slice_versions.bump_preferences();
        let mut slices = alloc::vec![StudioSlice::Preferences(extract_preferences_slice(
            self.core.state(),
        ))];
        if self.core.state().transport.metronome_enabled != prev_metro_enabled
            || (self.core.state().transport.metronome_volume_db - prev_metro_vol).abs()
                > f32::EPSILON
        {
            self.core.state_mut().slice_versions.bump_transport();
            slices.push(StudioSlice::Transport(extract_transport_slice(
                self.core.state(),
            )));
        }
        if let status @ SaveStatus::Error { .. } = self.persist_preferences_to_stores() {
            return ServerEnvelope::SaveStatusChanged { status };
        }

        ServerEnvelope::StateDelta(StateDelta::new_slices(
            self.core.state().revision,
            Some(client_seq),
            slices,
        ))
    }

    pub(super) fn handle_bind_shortcut(
        &mut self,
        client_seq: ClientSeq,
        action: &str,
        key_combination: &str,
    ) -> ServerEnvelope {
        let clean_action = action.trim();
        if clean_action.is_empty() {
            return ServerEnvelope::Reject {
                client_seq,
                code: REJECT_BAD_REQUEST,
                reason: String::from("Shortcut action identifier must not be empty"),
            };
        }
        let clean_chord = key_combination.trim();
        {
            let bindings = &mut self.core.state_mut().preferences.user.key_bindings;
            if clean_chord.is_empty() {
                bindings.remove(clean_action);
            } else {
                bindings.retain(|k, v| k == clean_action || v != clean_chord);
                bindings.insert(String::from(clean_action), String::from(clean_chord));
            }
        }
        let updated_prefs = apply_shortcut_binding_json(
            &self.core.state().preferences_json,
            clean_action,
            clean_chord,
        );
        self.core.state_mut().preferences_json = updated_prefs;
        self.core.state_mut().bump_revision();
        self.core.state_mut().slice_versions.bump_preferences();
        if let status @ SaveStatus::Error { .. } = self.persist_preferences_to_stores() {
            return ServerEnvelope::SaveStatusChanged { status };
        }

        let prefs = extract_preferences_slice(self.core.state());
        ServerEnvelope::StateDelta(StateDelta::new_slices(
            self.core.state().revision,
            Some(client_seq),
            alloc::vec![StudioSlice::Preferences(prefs)],
        ))
    }

    pub(super) fn handle_open_project(
        &mut self,
        client_seq: ClientSeq,
        path: &str,
    ) -> ServerEnvelope {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return ServerEnvelope::Reject {
                client_seq,
                code: REJECT_BAD_REQUEST,
                reason: String::from("Project path must not be empty"),
            };
        }
        let target_id = normalize_project_id(trimmed);
        let same_project = self.has_explicit_project_id && self.project_id == target_id;
        self.has_explicit_project_id = true;
        self.bind_or_switch_project(trimmed);
        if same_project {
            self.hydrate_current_project_from_stores();
        }
        self.bump_workspace_cache_epoch();
        if std::path::Path::new(trimmed)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tona") || ext.eq_ignore_ascii_case("vs"))
        {
            self.core.state_mut().active_file = String::from(trimmed);
        }
        self.core.state_mut().bump_revision();
        self.sync_all_samples_to_audio_worklet();
        self.sync_script_to_audio_worklet();
        self.sync_transport_to_audio_worklet();

        let all_slices = extract_all_slices(self.core.state());
        ServerEnvelope::StateDelta(StateDelta::new_slices(
            self.core.state().revision,
            Some(client_seq),
            all_slices,
        ))
    }

    pub(super) fn handle_transport(
        &mut self,
        client_seq: ClientSeq,
        cmd: &TransportCommand,
    ) -> ServerEnvelope {
        match cmd {
            TransportCommand::Play => {
                self.core.state_mut().transport.is_playing = true;
                if let Some(ref mut snap) = self.last_audio_telemetry {
                    snap.is_playing = Some(true);
                }
            }
            TransportCommand::Pause => {
                self.core.state_mut().transport.is_playing = false;
                if let Some(ref mut snap) = self.last_audio_telemetry {
                    snap.is_playing = Some(false);
                }
            }
            TransportCommand::Stop => {
                self.core.state_mut().transport.is_playing = false;
                self.core.state_mut().transport.playhead = Beat(0.0);
                if let Some(ref mut snap) = self.last_audio_telemetry {
                    snap.is_playing = Some(false);
                    snap.playhead_beat = Some(0.0);
                }
            }
            TransportCommand::TogglePlay => {
                let next_playing = !self.core.state().transport.is_playing;
                self.core.state_mut().transport.is_playing = next_playing;
                if let Some(ref mut snap) = self.last_audio_telemetry {
                    snap.is_playing = Some(next_playing);
                }
            }
            TransportCommand::Seek { position } => {
                self.core.state_mut().transport.playhead = *position;
                if let Some(ref mut snap) = self.last_audio_telemetry {
                    snap.playhead_beat = Some(position.0);
                }
            }
            TransportCommand::SetLoop {
                start,
                end,
                enabled,
            } => {
                self.core.state_mut().transport.loop_region = (*start, *end);
                self.core.state_mut().transport.loop_enabled = *enabled;
            }
            TransportCommand::ToggleLoop => {
                let enabled = self.core.state().transport.loop_enabled;
                self.core.state_mut().transport.loop_enabled = !enabled;
            }
            TransportCommand::SetBpm { bpm } => {
                self.core.state_mut().transport.bpm = *bpm;
                if let Some(ref mut snap) = self.last_audio_telemetry {
                    snap.bpm = Some(*bpm);
                }
            }
            TransportCommand::SetRecording { enabled } => {
                let was_recording = self.core.state().transport.is_recording;
                self.core.state_mut().transport.is_recording = *enabled;
                let beat = self.core.state().transport.playhead.0;
                let armed_track = self
                    .core
                    .state()
                    .tracks
                    .iter()
                    .find(|t| t.armed && !t.name.eq_ignore_ascii_case("master"))
                    .map_or_else(
                        || String::from(DEFAULT_RECORDING_INPUT_TRACK),
                        |t| t.name.clone(),
                    );
                if *enabled && !was_recording {
                    self.record_take_punch_in(&armed_track, beat);
                    self.post_worklet_cmd(&WorkletStartTakeRecCmd {
                        msg_type: "start_take_recording",
                        track_id: &armed_track,
                        start_beat: beat,
                    });
                } else if !*enabled && was_recording {
                    self.post_worklet_cmd(&WorkletStopTakeRecCmd {
                        msg_type: "stop_take_recording",
                        track_id: &armed_track,
                        end_beat: beat,
                    });
                }
            }
        }

        self.sync_transport_to_audio_worklet();
        self.core.state_mut().bump_revision();
        self.core.state_mut().slice_versions.bump_transport();
        let mut slices = alloc::vec![StudioSlice::Transport(extract_transport_slice(
            self.core.state(),
        ))];
        if matches!(cmd, TransportCommand::SetRecording { enabled: false }) {
            self.core.state_mut().slice_versions.bump_arrangement();
            self.core.state_mut().slice_versions.bump_workspace();
            slices.push(StudioSlice::Arrangement(extract_arrangement_slice(
                self.core.state(),
            )));
            slices.push(StudioSlice::Workspace(extract_workspace_slice(
                self.core.state(),
            )));
        }
        ServerEnvelope::StateDelta(StateDelta::new_slices(
            self.core.state().revision,
            Some(client_seq),
            slices,
        ))
    }
}
