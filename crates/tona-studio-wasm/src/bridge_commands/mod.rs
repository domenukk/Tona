//! Strongly-typed Web Worker message router and `StudioBridgeWeb` command executor in Rust.
//!
//! Eliminates handwritten JavaScript command/envelope dispatch logic by executing
//! `bridge_command` (`get_studio_state`, `load_script`, `format_script`, `get_module_catalog`,
//! `get_touch_completions`, `get_workspace_lens`, `save_project`, etc.) and `MessageEvent`
//! envelope routing directly inside `crates/tona-studio-wasm`.

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use tona_studio_protocol::ids::Rev;

use crate::worker::WasmStudioWorker;

mod envelope_dispatch;
#[cfg(test)]
mod tests;

#[derive(Deserialize)]
#[serde(untagged)]
enum StringOrUnsigned {
    Str(String),
    Unsigned(u64),
    Signed(i64),
}

pub(crate) fn deserialize_opt_string_or_int<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: Option<StringOrUnsigned> = Option::deserialize(deserializer)?;
    Ok(raw.map(|v| match v {
        StringOrUnsigned::Str(s) => s,
        StringOrUnsigned::Unsigned(n) => alloc::format!("{n}"),
        StringOrUnsigned::Signed(n) => alloc::format!("{n}"),
    }))
}

pub(crate) fn deserialize_opt_u32_or_str<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: Option<StringOrUnsigned> = Option::deserialize(deserializer)?;
    Ok(match raw {
        None => None,
        Some(StringOrUnsigned::Unsigned(n)) => match u32::try_from(n) {
            Ok(val) => Some(val),
            Err(err) => {
                tracing::debug!("u32 overflow deserializing device_id '{n}': {err}");
                None
            }
        },
        Some(StringOrUnsigned::Signed(n)) => match u32::try_from(n) {
            Ok(val) => Some(val),
            Err(err) => {
                tracing::debug!("negative/overflow signed device_id '{n}': {err}");
                None
            }
        },
        Some(StringOrUnsigned::Str(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                match trimmed.parse::<u32>() {
                    Ok(val) => Some(val),
                    Err(err) => {
                        tracing::debug!("non-u32 string device_id '{trimmed}': {err}");
                        None
                    }
                }
            }
        }
    })
}

fn deserialize_opt_string_or_number_vec<'de, D>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: Option<Vec<serde_json::Value>> = Option::deserialize(deserializer)?;
    let Some(items) = raw else {
        return Ok(None);
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            serde_json::Value::String(s) => out.push(s),
            serde_json::Value::Number(n) => out.push(alloc::format!("{n}")),
            _ => {}
        }
    }
    Ok(Some(out))
}

/// Strongly-typed request payload sent via `type: "bridge_command"`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BridgeCommandRequest {
    #[serde(default)]
    pub cmd: String,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub revision: Option<u64>,
    #[serde(default)]
    pub is_remote: Option<bool>,
    #[serde(default)]
    pub cursor_byte: Option<usize>,
    #[serde(default)]
    pub cursor_offset: Option<usize>,
    #[serde(default)]
    pub start_byte: Option<usize>,
    #[serde(default)]
    pub end_byte: Option<usize>,
    #[serde(default)]
    pub new_value: Option<f64>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default, alias = "tag")]
    pub new_tag: Option<String>,
    #[serde(default)]
    pub line: Option<usize>,
    #[serde(default)]
    pub col: Option<usize>,
    #[serde(default)]
    pub delta: Option<f64>,
    #[serde(default)]
    pub seq_index: Option<usize>,
    #[serde(default)]
    pub step_index: Option<usize>,
    #[serde(default)]
    pub pitch: Option<i32>,
    #[serde(default)]
    pub note_name: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default, alias = "durationSec")]
    pub duration_sec: Option<f64>,
    #[serde(default)]
    pub note_names: Option<Vec<String>>,
    #[serde(default)]
    pub from_note: Option<String>,
    #[serde(default)]
    pub to_note: Option<String>,
    #[serde(default)]
    pub slide_ticks: Option<u32>,
    #[serde(default)]
    pub root_note: Option<String>,
    #[serde(default)]
    pub chord_quality: Option<String>,
    #[serde(default)]
    pub velocity: Option<f32>,
    #[serde(default)]
    pub duration_beats: Option<f32>,
    #[serde(default)]
    pub duration_steps: Option<f32>,
    #[serde(default)]
    pub probability: Option<f32>,
    #[serde(default)]
    pub semitones: Option<i32>,
    #[serde(default)]
    pub pattern_index: Option<usize>,
    #[serde(default)]
    pub track_index: Option<usize>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub chance: Option<f32>,
    #[serde(default)]
    pub ratchet: Option<u8>,
    #[serde(default)]
    pub hits: Option<usize>,
    #[serde(default)]
    pub steps: Option<usize>,
    #[serde(default)]
    pub rotation: Option<i32>,
    #[serde(default)]
    pub section_index: Option<usize>,
    #[serde(default)]
    pub voice_name: Option<String>,
    #[serde(default)]
    pub from_idx: Option<usize>,
    #[serde(default)]
    pub to_idx: Option<usize>,
    #[serde(default)]
    pub section_idx: Option<usize>,
    #[serde(default)]
    pub new_duration_beats: Option<f64>,
    #[serde(default)]
    pub length_bars: Option<f64>,
    #[serde(default)]
    pub old_name: Option<String>,
    #[serde(default)]
    pub new_name: Option<String>,
    #[serde(default)]
    pub instrument_id: Option<String>,
    #[serde(default)]
    pub effect_id: Option<String>,
    #[serde(default)]
    pub effect_module: Option<String>,
    #[serde(default)]
    pub slot_index: Option<usize>,
    #[serde(default)]
    pub patch_json: Option<String>,
    #[serde(default, alias = "missing_policy")]
    pub policy: Option<String>,
    #[serde(default, alias = "stemMode")]
    pub stem_mode: Option<String>,
    #[serde(default)]
    pub from_index: Option<usize>,
    #[serde(default)]
    pub to_index: Option<usize>,
    #[serde(default)]
    pub var_name: Option<String>,
    #[serde(default)]
    pub module_type: Option<String>,
    #[serde(default)]
    pub sample_path: Option<String>,
    #[serde(default)]
    pub slice_count: Option<usize>,
    #[serde(default)]
    pub slice_index: Option<usize>,
    #[serde(default, deserialize_with = "deserialize_opt_string_or_int")]
    pub track_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_u32_or_str")]
    pub device_id: Option<u32>,
    #[serde(default)]
    pub track_name: Option<String>,
    #[serde(default)]
    pub device_type: Option<String>,
    #[serde(default)]
    pub preset_args: Option<String>,
    #[serde(default)]
    pub args: Option<String>,
    #[serde(default)]
    pub bypassed: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_opt_string_or_number_vec")]
    pub clip_ids: Option<Vec<String>>,
    #[serde(default)]
    pub start_beat: Option<f64>,
    /// Absolute transport target beat for `seek_to_beat` / `seek_to_beat_warm` commands.
    #[serde(default)]
    pub target_beat: Option<f64>,
    /// Legacy spelling of [`Self::target_beat`] sent alongside it by older clients (kept as a
    /// separate field because serde aliases reject payloads carrying both keys).
    #[serde(default)]
    pub beat: Option<f64>,
    /// Transport playing state carried by `seek_to_beat_warm` sync commands.
    #[serde(default)]
    pub is_playing: Option<bool>,
    /// When `false`, a seek only updates the worker's `StudioCore` transport state and is not
    /// forwarded to the `AudioWorklet` (the browser main thread already drives the worklet).
    #[serde(default)]
    pub forward_to_audio_worklet: Option<bool>,
    #[serde(default)]
    pub end_beat: Option<f64>,
    #[serde(default)]
    pub section_name: Option<String>,
    #[serde(default)]
    pub duration_seconds: Option<f32>,
    #[serde(default, alias = "durationMs")]
    pub duration_ms: Option<f64>,
    #[serde(default)]
    pub bit_depth: Option<u16>,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub include_wav: Option<bool>,
    #[serde(default)]
    pub include_pcm: Option<bool>,
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub sample_name: Option<String>,
    #[serde(default)]
    pub wav_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub midi_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub append: Option<bool>,
    #[serde(default)]
    pub open_as_new_project: Option<bool>,
    #[serde(default)]
    pub als_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub als_xml: Option<String>,
    #[serde(default)]
    pub bundle_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub zip_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub fx_method: Option<String>,
    #[serde(default)]
    pub args_code: Option<String>,
    #[serde(default)]
    pub session_hash: Option<String>,
    #[serde(default)]
    pub track_file: Option<String>,
    #[serde(default)]
    pub relative_path: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub replacement_text: Option<String>,
    #[serde(default)]
    pub stem_source: Option<String>,
    #[serde(default)]
    pub main_source: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default, alias = "humanize")]
    pub humanize_pct: Option<f32>,
    #[serde(default, alias = "harmonic_tension")]
    pub harmonic_tension_pct: Option<f32>,
    #[serde(default)]
    pub strum_ms: Option<f32>,
    #[serde(default)]
    pub euclidean_density: Option<u32>,
    #[serde(default, alias = "syncopation")]
    pub syncopation_pct: Option<f32>,
    #[serde(default)]
    pub event: Option<serde_json::Value>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub fps: Option<f32>,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub shader_params: Option<Vec<f32>>,
    #[serde(default)]
    pub video_duration_seconds: Option<f64>,
    #[serde(default)]
    pub target_rev: Option<String>,
    #[serde(default)]
    pub change_id: Option<String>,
    #[serde(default)]
    pub commit_id: Option<String>,
    #[serde(default, alias = "bookmark")]
    pub bookmark_name: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub op_id: Option<usize>,
    #[serde(default)]
    pub conflict_id: Option<String>,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub kept_side: Option<String>,
    #[serde(default)]
    pub chosen_side_index: Option<usize>,
    #[serde(default)]
    pub side_index: Option<usize>,
    #[serde(default)]
    pub expression: Option<String>,
    #[serde(default)]
    pub base_commit_id: Option<String>,
    #[serde(default)]
    pub side_a_commit_id: Option<String>,
    #[serde(default)]
    pub side_b_commit_id: Option<String>,
    #[serde(default, alias = "branch_name")]
    pub fork_name: Option<String>,
    #[serde(default)]
    pub workspace_files: Option<alloc::collections::BTreeMap<String, String>>,
    #[serde(default)]
    pub is_project_switch: Option<bool>,
}

/// Strongly-typed outcome returned by [`WasmStudioWorker::dispatch_worker_message_json`]
/// and [`WasmStudioWorker::dispatch_js_event`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerDispatchOutcome {
    /// Outbound message JSON object to post back via `self.postMessage(response)` if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response: Option<serde_json::Value>,
    /// True when state changed and snapshot should be persisted to `IndexedDB`.
    pub should_persist: bool,
    /// Serialized `StudioState` JSON snapshot when `should_persist` is true.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub persisted_state_json: Option<String>,
    /// Serialized `SamplesManifestDto` JSON snapshot when custom samples or recorded takes changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub persisted_samples_json: Option<String>,
    /// `ServerEnvelope` JSON to broadcast on `BroadcastChannel` if a state delta occurred.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broadcast_envelope: Option<serde_json::Value>,
    /// Optional telemetry ticker command (`"start"` or `"stop"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub telemetry_action: Option<String>,
}

impl WasmStudioWorker {
    /// Persists the current `StudioCore` state to `OpfsStore` and `IdbStore`, returning the serialized JSON.
    pub fn persist_snapshot_and_state_json(&mut self) -> Option<String> {
        match serde_json::to_string(&self.core.state) {
            Ok(json) => {
                if let Err(err) = self.opfs.save_snapshot(json.as_bytes()) {
                    tracing::warn!("WasmStudioWorker OPFS snapshot save error: {err}");
                }
                self.idb.put_project_snapshot(
                    self.core.state.revision.0,
                    json.as_bytes().to_vec(),
                    0.0,
                );
                Some(json)
            }
            Err(err) => {
                tracing::error!("WasmStudioWorker state serialization error: {err}");
                None
            }
        }
    }

    /// Executes a [`BridgeCommandRequest`] in pure Rust against `StudioCore` and [`tonalang`].
    ///
    /// Returns `(response_json_value, state_mutated)`.
    pub fn execute_bridge_command(
        &mut self,
        req: &BridgeCommandRequest,
        project_id: &str,
    ) -> (serde_json::Value, bool) {
        self.bind_or_switch_project(project_id);
        match req.cmd.as_str() {
            "get_studio_state" => {
                let (mut resp, _) = self.build_document_updated_response(false);
                match serde_json::to_value(self.core.state()) {
                    Ok(mut state_val) => {
                        let existing_ss = resp.get("studio_state").cloned();
                        if let Some(obj) = state_val.as_object_mut() {
                            if let Some(prev_obj) =
                                existing_ss.as_ref().and_then(serde_json::Value::as_object)
                            {
                                for (k, v) in prev_obj {
                                    obj.entry(k.clone()).or_insert_with(|| v.clone());
                                }
                                if let Some(meta) = prev_obj.get("metadata") {
                                    obj.insert(String::from("metadata"), meta.clone());
                                }
                            }
                            obj.insert(
                                String::from("source"),
                                serde_json::Value::String(self.core.state().code_text.clone()),
                            );
                            obj.insert(
                                String::from("revision"),
                                serde_json::Value::from(self.core.state().revision.0),
                            );
                        }
                        if let Some(resp_obj) = resp.as_object_mut() {
                            resp_obj.insert(String::from("studio_state"), state_val);
                        }
                    }
                    Err(err) => tracing::warn!("get_studio_state serialize error: {err}"),
                }
                (resp, false)
            }
            "load_script" => {
                let was_empty_baseline =
                    self.core.state().code_text.trim().is_empty() && !self.core.can_undo();
                let code = req.code.as_deref().or(req.source.as_deref()).unwrap_or("");
                let new_code = String::from(code);
                if req.workspace_files.is_some() || req.is_project_switch == Some(true) {
                    self.core.state_mut().workspace_files.retain(|k, _| {
                        !tonalang::evaluator::modules::virtual_files::is_virtual_import_file_key(k)
                    });
                    if let Some(ref extra_files) = req.workspace_files {
                        for (path, content) in extra_files {
                            if tonalang::evaluator::modules::virtual_files::is_virtual_import_file_key(path)
                                || tonalang::lens::is_workspace_patch_sidecar_key(path)
                                || tonalang::lens::is_workspace_nam_model_key(path)
                            {
                                self.core
                                    .state_mut()
                                    .workspace_files
                                    .insert(path.clone(), content.clone());
                            }
                        }
                    }
                    crate::precompiled_worklet::invalidate_worklet_compile_cache();
                    self.bump_workspace_cache_epoch();
                }
                if was_empty_baseline && !new_code.trim().is_empty() {
                    let seeded_companions = self.core.state().workspace_files.clone();
                    if let Err(err) = self.core.open_project_baseline(new_code.clone()) {
                        tracing::warn!("load_script open_project_baseline fallback: {err}");
                        self.core.state_mut().code_text.clone_from(&new_code);
                        self.core.state_mut().workspace_files =
                            tonalang::lens::workspace_files_from_source(&new_code);
                    }
                    tonalang::lens::preserve_workspace_companion_files(
                        &seeded_companions,
                        &mut self.core.state_mut().workspace_files,
                    );
                    if tonalang::evaluator::modules::virtual_files::has_virtual_import_files(
                        &self.core.state().workspace_files,
                    ) {
                        self.core.sync_from_code_lens();
                    }
                    if let Some(explicit_rev) = req.revision {
                        self.core.state_mut().revision = Rev(explicit_rev);
                    }
                    self.core.clear_history();
                    self.bump_workspace_cache_epoch();
                    let baseline_code = self.core.state().code_text.clone();
                    let baseline_bpm = self.core.state().transport.bpm;
                    self.jj_repo = crate::jj_vcs_bridge::build_initial_wasm_jj_repo(
                        &baseline_code,
                        baseline_bpm,
                    );
                    self.persist_jj_repo_to_stores();
                    let (mut resp, mutated) = self.build_document_updated_response(true);
                    if let Some(explicit_rev) = req.revision
                        && let Some(obj) = resp.as_object_mut()
                    {
                        obj.insert(
                            String::from("revision"),
                            serde_json::Value::from(explicit_rev),
                        );
                    }
                    return (resp, mutated);
                }
                let (mut resp, mutated) = if req.is_remote == Some(true) {
                    self.apply_remote_code_sync_verbatim(new_code)
                } else {
                    self.apply_mutated_code_verbatim(new_code)
                };
                if let Some(explicit_rev) = req.revision {
                    self.core.adopt_explicit_revision(Rev(explicit_rev));
                    if let Some(obj) = resp.as_object_mut() {
                        obj.insert(
                            String::from("revision"),
                            serde_json::Value::from(explicit_rev),
                        );
                    }
                }
                (resp, mutated)
            }
            "format_script" => {
                let raw_code = req
                    .code
                    .as_deref()
                    .or(req.source.as_deref())
                    .unwrap_or(&self.core.state.code_text);
                let code = tonalang::format_script(raw_code);
                let (mut resp, mutated) = self.apply_mutated_code(code);
                if let Some(explicit_rev) = req.revision {
                    self.core.adopt_explicit_revision(Rev(explicit_rev));
                    if let Some(obj) = resp.as_object_mut() {
                        obj.insert(
                            String::from("revision"),
                            serde_json::Value::from(explicit_rev),
                        );
                    }
                }
                (resp, mutated)
            }
            "get_module_catalog" => {
                let modules = tonalang::lens::get_module_library_catalog();
                let presets = tonalang::presets::get_presets();
                let library = tonalang::stdlib::catalog();
                (
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::ModuleCatalogDto {
                        status: "catalog",
                        modules,
                        scales: tonalang::lens::SUPPORTED_SCALES,
                        presets,
                        library,
                    }),
                    false,
                )
            }
            "get_touch_completions" => {
                const DEFAULT_CURSOR_BYTE: usize = 0;
                let cursor_byte = req
                    .cursor_byte
                    .or(req.cursor_offset)
                    .unwrap_or(DEFAULT_CURSOR_BYTE);
                let source = req
                    .code
                    .as_deref()
                    .or(req.source.as_deref())
                    .unwrap_or(&self.core.state.code_text);
                let completions = tonalang::lens::get_touch_completions(source, cursor_byte);
                (
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::TouchCompletionsDto {
                        status: "touch_completions_loaded",
                        completions,
                    }),
                    false,
                )
            }
            "get_workspace_lens" | "get_lens" => {
                let code = self.core.state().code_text.clone();
                let rev = self.core.state().revision.0;
                let mut workspace_files = tonalang::lens::workspace_files_from_source(&code);
                tonalang::lens::preserve_workspace_companion_files(
                    &self.core.state().workspace_files,
                    &mut workspace_files,
                );
                let lens = (*tonalang::lens::extract_document_lens_arc_with_virtual_files(
                    &code,
                    &workspace_files,
                ))
                .clone();
                let mut track_sources = serde_json::Map::new();
                for (path, file_src) in &workspace_files {
                    if let Some(stem) = path
                        .strip_prefix("tracks/")
                        .and_then(|s| s.strip_suffix(".tona"))
                    {
                        track_sources.insert(
                            String::from(stem),
                            serde_json::Value::String(file_src.clone()),
                        );
                        track_sources
                            .insert(path.clone(), serde_json::Value::String(file_src.clone()));
                    } else if tonalang::evaluator::modules::virtual_files::is_virtual_import_file_key(
                        path,
                    ) {
                        track_sources
                            .insert(path.clone(), serde_json::Value::String(file_src.clone()));
                    }
                }
                let master_source = workspace_files
                    .get("main.tona")
                    .cloned()
                    .unwrap_or_else(|| code.clone());
                let workspace_rev = self.core.state().workspace_rev;
                let changed_files = self.core.state().last_changed_files.clone();
                let changed_slices = alloc::vec![
                    String::from("code"),
                    String::from("tracks"),
                    String::from("clips"),
                    String::from("workspace"),
                ];
                (
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::WorkspaceLensUpdatedDto {
                        status: "workspace_updated",
                        lens,
                        code: code.clone(),
                        source: code,
                        master_source,
                        track_sources,
                        workspace_files,
                        workspace_rev,
                        changed_files,
                        changed_slices,
                        revision: rev,
                    }),
                    false,
                )
            }
            "focus_workspace_file" | "select_workspace_file" => {
                let relative_path = req
                    .relative_path
                    .as_deref()
                    .or(req.track_file.as_deref())
                    .unwrap_or("main.tona");
                let main_code = req
                    .main_source
                    .as_deref()
                    .or(req.code.as_deref())
                    .or(req.source.as_deref())
                    .unwrap_or(&self.core.state.code_text);
                let workspace_files = tonalang::lens::workspace_files_from_source(main_code);
                let file_source =
                    tonalang::lens::extract_lane_source_from_main(relative_path, main_code);
                let mut track_sources = serde_json::Map::new();
                for (path, file_src) in &workspace_files {
                    if let Some(stem) = path
                        .strip_prefix("tracks/")
                        .and_then(|s| s.strip_suffix(".tona"))
                    {
                        track_sources.insert(
                            String::from(stem),
                            serde_json::Value::String(file_src.clone()),
                        );
                        track_sources
                            .insert(path.clone(), serde_json::Value::String(file_src.clone()));
                    }
                }
                let master_source = workspace_files
                    .get("main.tona")
                    .cloned()
                    .unwrap_or_else(|| String::from(main_code));
                (
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::WorkspaceFileFocusedDto {
                        status: "workspace_updated",
                        relative_path,
                        track_file: relative_path,
                        content: file_source.clone(),
                        stem_source: file_source,
                        master_source,
                        track_sources,
                        workspace_files,
                        workspace_rev: self.core.state().workspace_rev,
                        changed_files: [relative_path],
                        changed_slices: ["workspace"],
                        revision: self.core.state().revision.0,
                    }),
                    false,
                )
            }
            "apply_workspace_file_edit"
            | "apply_surgical_edit"
            | "apply_workspace_surgical_edit" => {
                let relative_path = req
                    .relative_path
                    .as_deref()
                    .or(req.track_file.as_deref())
                    .unwrap_or("main.tona");
                let main_code = if relative_path != "main.tona"
                    && !self.core.state.code_text.trim().is_empty()
                {
                    &self.core.state.code_text
                } else {
                    req.main_source
                        .as_deref()
                        .unwrap_or(&self.core.state.code_text)
                };
                let edit_res = if let (Some(start), Some(end), Some(rep)) = (
                    req.start_byte,
                    req.end_byte,
                    req.replacement_text.as_deref(),
                ) {
                    tonalang::lens::apply_workspace_byte_range_edit_to_source(
                        main_code,
                        relative_path,
                        start,
                        end,
                        rep,
                    )
                } else {
                    let content = req
                        .content
                        .as_deref()
                        .or(req.stem_source.as_deref())
                        .or(req.code.as_deref())
                        .or(req.source.as_deref())
                        .unwrap_or("");
                    tonalang::lens::apply_workspace_file_edit_to_source(
                        main_code,
                        relative_path,
                        content,
                    )
                };
                match edit_res {
                    Ok((joined, _, _)) => self.apply_mutated_code(joined),
                    Err(message) => (crate::wasm_dtos::error_response_val(message), false),
                }
            }
            "dispatch_studio_event" => self.run_with_comp_and_cas_sync(
                req.event
                    .as_ref()
                    .and_then(|ev| ev.get("event_kind"))
                    .and_then(serde_json::Value::as_str)
                    == Some("render_comp_takes"),
                |w| w.execute_dispatch_studio_event(req),
            ),
            "collab_create_or_join" => {
                let hash = req
                    .session_hash
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(project_id);
                (
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::CollabJoinedDto {
                        status: "collab_joined",
                        session_hash: hash,
                    }),
                    false,
                )
            }
            "save_project" | "retry_save" | "sync_outbox" => {
                if let Some(code) = req.code.as_deref().or(req.source.as_deref()) {
                    self.sync_saved_code_into_workspace(code);
                }
                if let Some(explicit_rev) = req.revision {
                    self.core.state_mut().revision = Rev(explicit_rev);
                }
                self.sync_working_copy_to_jj_repo("Save project");
                let code = self.core.state().code_text.clone();
                let rev = self.core.state().revision.0;
                (
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::ProjectSavedDto {
                        status: "project_saved",
                        success: true,
                        code,
                        revision: rev,
                    }),
                    true,
                )
            }
            "scrub_in_code_value" | "scrub_in_code_value_at_line" => {
                self.execute_scrub_in_code_value(req)
            }
            "note_off" => self.handle_lightweight_note_off(req.event.as_ref(), req),
            "preview_sample" => self.handle_preview_sample_worklet(req.event.as_ref(), req),
            "preview_instrument" => self.handle_preview_instrument_worklet(req.event.as_ref(), req),
            "spawn_instrument" => self.execute_spawn_instrument_command(req),
            "set_missing_policy" => {
                let raw_policy = req.policy.as_deref().unwrap_or("");
                self.handle_set_missing_policy(raw_policy)
            }
            "get_missing_capabilities" => {
                self.handle_get_missing_capabilities(req.code.as_deref().or(req.source.as_deref()))
            }
            tona_studio_protocol::tonarack_patch::CMD_GET_TONARACK_PATCH => {
                self.execute_get_tonarack_patch(req)
            }
            tona_studio_protocol::tonarack_patch::CMD_SAVE_TONARACK_PATCH => {
                self.execute_save_tonarack_patch(req)
            }
            "render_video_stage_frame" => self.execute_render_video_stage_frame(req),
            "export_video" => self.execute_export_video(req),
            "" => (
                crate::wasm_dtos::error_response_val("Unknown studio bridge command: <empty>"),
                false,
            ),
            _ => self.run_with_comp_and_cas_sync(req.cmd.trim() == "render_comp_takes", |w| {
                w.execute_surgical_ast_command(req)
            }),
        }
    }

    pub(crate) fn execute_spawn_instrument_command(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        use tonalang::lens::arrangement_and_fx::chain_mutations::resolve_drum_or_rack_constructor;

        let var_name = req
            .var_name
            .as_deref()
            .or(req.instrument_id.as_deref())
            .unwrap_or("synth_1");
        let raw_mod = req
            .module_type
            .as_deref()
            .or(req.effect_module.as_deref())
            .unwrap_or("PolySynth")
            .trim();
        let mod_low = raw_mod.to_ascii_lowercase();
        let effective_mod = if resolve_drum_or_rack_constructor(raw_mod) == Some("DrumRack()") {
            String::from("DrumRack")
        } else if let Some(tag) = req
            .new_tag
            .as_deref()
            .map(str::trim)
            .filter(|t| t.starts_with('#'))
        {
            alloc::format!("Drum({tag})")
        } else if matches!(mod_low.as_str(), "" | "drum" | "drummachine" | "drumsynth")
            && let Some(by_var) = resolve_drum_or_rack_constructor(&var_name.to_ascii_lowercase())
            && by_var != "DrumRack()"
        {
            String::from(by_var)
        } else {
            String::from(raw_mod)
        };
        let code_snapshot = self.core.state().code_text.clone();
        self.apply_surgical_result(tonalang::lens::spawn_instrument_in_script(
            &code_snapshot,
            var_name,
            &effective_mod,
        ))
    }

    fn execute_get_tonarack_patch(&self, req: &BridgeCommandRequest) -> (serde_json::Value, bool) {
        #[derive(Serialize)]
        struct TonaRackPatchLoadedDto<'a> {
            status: &'static str,
            track_name: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            patch_path: Option<String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            patch_json: Option<String>,
        }

        let track_name = req
            .track_name
            .as_deref()
            .or(req.instrument_id.as_deref())
            .unwrap_or("")
            .trim();
        if track_name.is_empty() {
            return (
                crate::wasm_dtos::error_response_val("get_tonarack_patch requires track_name"),
                false,
            );
        }
        let state = self.core.state();
        let raw_ref = tonalang::lens::extract_tonarack_patch_ref(&state.code_text, track_name);
        let patch_path = raw_ref
            .as_deref()
            .filter(|r| {
                !tona_studio_protocol::tonarack_patch::is_inline_json_patch(r)
                    && tona_studio_protocol::tonarack_patch::is_safe_workspace_patch_path(r)
            })
            .map(String::from);
        let patch_json = raw_ref.as_deref().and_then(|r| {
            tonalang::lens::resolve_tonarack_patch_json_in_memory(r, &state.workspace_files)
        });
        (
            crate::wasm_dtos::to_json_val(&TonaRackPatchLoadedDto {
                status: "tonarack_patch_loaded",
                track_name,
                patch_path,
                patch_json,
            }),
            false,
        )
    }

    fn execute_save_tonarack_patch(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let track_name = req
            .track_name
            .as_deref()
            .or(req.instrument_id.as_deref())
            .unwrap_or("")
            .trim();
        let Some(patch_json) = req.patch_json.as_deref() else {
            return (
                crate::wasm_dtos::error_response_val("save_tonarack_patch requires patch_json"),
                false,
            );
        };
        let source_snapshot = self.core.state().code_text.clone();
        match tonalang::lens::save_tonarack_patch_sidecar(&source_snapshot, track_name, patch_json)
        {
            Ok(saved) => {
                self.core
                    .state_mut()
                    .workspace_files
                    .insert(saved.patch_path, saved.pretty_json);
                crate::precompiled_worklet::invalidate_worklet_compile_cache();
                self.bump_workspace_cache_epoch();
                self.apply_mutated_code_verbatim(saved.updated_source)
            }
            Err(err) => (crate::wasm_dtos::error_response_val(&err), false),
        }
    }

    fn run_with_comp_and_cas_sync(
        &mut self,
        is_comp: bool,
        op: impl FnOnce(&mut Self) -> (serde_json::Value, bool),
    ) -> (serde_json::Value, bool) {
        if is_comp {
            self.opfs.set_last_comp_path(None);
        }
        let (mut resp, mutated) = op(self);
        if let Some(obj) = resp.as_object_mut() {
            if is_comp && let Some(path) = self.opfs.take_last_comp_path() {
                obj.insert(String::from("comp_path"), serde_json::Value::String(path));
            }
            if obj.contains_key("retired_wav_path")
                && let Some(meta) = obj
                    .get_mut("studio_state")
                    .and_then(|ss| ss.get_mut("metadata"))
                    .and_then(serde_json::Value::as_object_mut)
            {
                let refs = self.opfs.active_sample_cas_refs_map();
                meta.insert(
                    String::from("sample_cas_refs"),
                    crate::wasm_dtos::to_json_val(&refs),
                );
            }
        }
        (resp, mutated)
    }
}
