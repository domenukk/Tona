//! Thread-Safe C-ABI FFI Surface & Unified `StudioBridgeRequest` / `StudioBridgeResponse`
//! Handler for Native Flutter (`dart:ffi`) and Web (`HTTP/WebSocket`).

pub(crate) mod ffi_collab_dispatch;
mod host_capabilities;
pub(crate) use host_capabilities::{
    clear_imported_frozen_stems, compile_studio_source, hydrate_persisted_frozen_stems,
    mirror_imported_manifest_to_storage_dir, record_imported_frozen_stem_if_applicable,
};
mod request;
mod response;

use std::{
    ffi::{CStr, CString, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::Mutex,
};

pub use request::StudioBridgeRequest;
pub use response::StudioBridgeResponse;

pub use crate::execute_studio_command_json;
use crate::{
    collab::{CollabClientMessage, CollabSessionManager},
    lens::TonaDocumentLens,
    runtime::AudioRuntime,
};

/// Default audio block size rendered when stepping telemetry on native FFI calls.
pub(crate) const DEFAULT_STEP_FRAMES: usize = 512;

/// Frame-counted deferred MIDI `NoteOff` scheduled by live note/slice audition so notes sustain
/// naturally across multiple 512-frame FFI telemetry blocks instead of truncating at ~10 ms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingNoteOff {
    pub(crate) instrument_id: String,
    pub(crate) channel: u8,
    pub(crate) note: u8,
    pub(crate) remaining_frames: usize,
}

/// Ephemeral punch-in state for an in-progress studio take recording (`SPEC §13.2`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PendingTakeState {
    pub(crate) punch_in_beat: f64,
    pub(crate) punch_in_ms: i64,
}

pub(crate) struct StudioInnerState {
    pub(crate) storage_dir: PathBuf,
    pub(crate) source: String,
    pub(crate) workspace: crate::workspace::TonaWorkspace,
    pub(crate) jj_repo: crate::workspace::TonaJjRepo,
    pub(crate) metadata: crate::ffi_studio_state::StudioProjectMetadata,
    pub(crate) event_log: Vec<crate::ffi_studio_state::StudioEventLogEntry>,
    pub(crate) last_keyframe_revision: u64,
    pub(crate) revision: u64,
    pub(crate) sha256_hex: String,
    pub(crate) lens: TonaDocumentLens,
    pub(crate) runtime: AudioRuntime,
    pub(crate) link_sync: audio_engine::link_sync::LinkTransportSync,
    pub(crate) session_launcher: crate::runtime::live_control::LiveSessionLauncher,
    pub(crate) session_launcher_graph_epoch: u64,
    pub(crate) master_punch_in_fx: crate::runtime::live_control::MasterPunchInFxProcessor,
    pub(crate) last_left: Vec<f32>,
    pub(crate) last_right: Vec<f32>,
    pub(crate) collab_manager: CollabSessionManager,
    pub(crate) active_session_hash: Option<String>,
    pub(crate) video_subsystem_enabled: bool,
    pub(crate) video_dispatch_count: u64,
    #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
    pub(crate) live_gpu_renderer: Option<tona_video::GpuVideoRenderer>,
    pub(crate) remote_vst_sessions:
        alloc::collections::BTreeMap<String, audio_engine::remote_vst::RemoteHostSession>,
    pub(crate) route_manager: audio_engine::engine::rt_os::AudioRouteManager,
    pub(crate) calibration_test_tone_enabled: bool,
    pub(crate) spatial_head_quaternion: (f32, f32, f32, f32),
    pub(crate) spatial_output_mode: String,
    pub(crate) active_track_id: Option<String>,
    pub(crate) active_track_file: String,
    pub(crate) active_project_id: String,
    pub(crate) deep_link_mode: String,
    pub(crate) cue_audition_rms: f32,
    pub(crate) last_save_error: Option<String>,
    pub(crate) last_known_good_rev: u64,
    pub(crate) last_known_good_source: String,
    pub(crate) last_known_good_lens_json: String,
    pub(crate) active_diagnostics: Vec<crate::ffi_studio_state::StudioCompileDiagnostic>,
    pub(crate) holding_last_known_good: bool,
    pub(crate) redo_stack: Vec<(
        String,
        crate::workspace::JjCommitId,
        crate::workspace::JjChangeId,
    )>,
    /// SHA-256 of the bytes last durably written to each workspace `.tona` file, so persistence
    /// only rewrites (and fsyncs) files whose content actually changed.
    pub(crate) persisted_file_digests: alloc::collections::BTreeMap<PathBuf, String>,
    pub(crate) workspace_files: alloc::collections::BTreeMap<String, String>,
    pub(crate) workspace_rev: u64,
    pub(crate) last_changed_files: Vec<String>,
    pub(crate) last_changed_slices: Vec<String>,
    pub(crate) pending_take: Option<PendingTakeState>,
    pub(crate) pending_note_offs: Vec<PendingNoteOff>,
    pub(crate) missing_policy: crate::capabilities::MissingPolicy,
    pub(crate) frozen_stem_blobs: alloc::collections::BTreeMap<String, Vec<u8>>,
}

struct StudioInstanceBundle {
    state: StudioInnerState,
    selective_undo: crate::ffi_studio_events::jj_dispatch::NativeSelectiveUndoHistory,
}

/// Thread-safe native studio instance exposed across the C-ABI boundary (`*mut TonaNativeStudioInstance`).
pub struct TonaNativeStudioInstance {
    inner: Mutex<StudioInstanceBundle>,
}

impl core::fmt::Debug for TonaNativeStudioInstance {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TonaNativeStudioInstance")
            .finish_non_exhaustive()
    }
}

fn session_sample_search_dirs_for_storage(storage_dir: &std::path::Path) -> [PathBuf; 2] {
    [
        storage_dir.to_path_buf(),
        storage_dir.join("samples").join("uploads"),
    ]
}

fn execute_studio_command_locked(
    bundle: &mut StudioInstanceBundle,
    request: StudioBridgeRequest,
) -> StudioBridgeResponse {
    use crate::{
        ffi_studio_events::jj_dispatch::apply_live_source_without_jj_undo,
        ffi_studio_state::StudioDomainEvent,
    };

    let search_dirs = session_sample_search_dirs_for_storage(&bundle.state.storage_dir);
    crate::runtime::sampler_loader::with_session_sample_search_dirs(&search_dirs, || {
        let prev_source = bundle.state.source.clone();
        let prev_project_id = bundle.state.active_project_id.clone();
        let prev_session_hash = bundle.state.active_session_hash.clone();

        let is_project_reset = matches!(
            request,
            StudioBridgeRequest::SwitchProject(_)
                | StudioBridgeRequest::CreateProject(_)
                | StudioBridgeRequest::ImportTonaFile(_)
                | StudioBridgeRequest::ImportSeekableTonaBundleV3 { .. }
                | StudioBridgeRequest::ImportProjectTreeZip { .. }
                | StudioBridgeRequest::ImportAlsXml { .. }
                | StudioBridgeRequest::ImportMidiBytes { .. }
                | StudioBridgeRequest::CollabCreateOrJoin { .. }
                | StudioBridgeRequest::JjCheckoutRevision { .. }
                | StudioBridgeRequest::CollabRestoreRevision { .. }
                | StudioBridgeRequest::DispatchStudioEvent {
                    event: StudioDomainEvent::JjRestoreOp { .. }
                        | StudioDomainEvent::JjCheckoutRevision { .. }
                        | StudioDomainEvent::ResetProjectToStarter
                }
        );
        let resp = match request {
            StudioBridgeRequest::LoadRemoteScript { code, quantized } => {
                if code == prev_source {
                    bundle.selective_undo.mark_remote_edits_active();
                    return snapshot_document_response(&bundle.state);
                }
                let resp =
                    apply_live_source_without_jj_undo(&mut bundle.state, code, quantized, None);
                bundle
                    .selective_undo
                    .observe_remote_edit(&prev_source, &bundle.state.source);
                return resp;
            }
            StudioBridgeRequest::DispatchStudioEvent {
                event: StudioDomainEvent::JjUndo,
            } => {
                if bundle.selective_undo.has_remote_edits() {
                    if let Some(next_code) = bundle
                        .selective_undo
                        .apply_selective_step(&bundle.state.source, false)
                    {
                        return apply_live_source_without_jj_undo(
                            &mut bundle.state,
                            next_code,
                            false,
                            Some("Selective undo"),
                        );
                    }
                    return snapshot_document_response(&bundle.state);
                }
                let resp = crate::ffi_studio_state::handle_dispatch_studio_event(
                    &mut bundle.state,
                    StudioDomainEvent::JjUndo,
                );
                if bundle.state.source != prev_source {
                    bundle.selective_undo.mirror_solo_step(false);
                }
                return resp;
            }
            StudioBridgeRequest::DispatchStudioEvent {
                event: StudioDomainEvent::Redo,
            } => {
                if bundle.selective_undo.has_remote_edits() {
                    if let Some(next_code) = bundle
                        .selective_undo
                        .apply_selective_step(&bundle.state.source, true)
                    {
                        return apply_live_source_without_jj_undo(
                            &mut bundle.state,
                            next_code,
                            false,
                            Some("Selective redo"),
                        );
                    }
                    return snapshot_document_response(&bundle.state);
                }
                let resp = crate::ffi_studio_state::handle_dispatch_studio_event(
                    &mut bundle.state,
                    StudioDomainEvent::Redo,
                );
                if bundle.state.source != prev_source {
                    bundle.selective_undo.mirror_solo_step(true);
                }
                return resp;
            }
            StudioBridgeRequest::LoadScript { code, quantized } => {
                apply_new_source(&mut bundle.state, code, quantized, "Load script")
            }
            StudioBridgeRequest::LoadScriptWithFiles {
                code,
                quantized,
                workspace_files,
                is_project_switch,
            } => {
                if is_project_switch || !workspace_files.is_empty() {
                    bundle.state.workspace_files.retain(|k, _| {
                        !crate::evaluator::modules::virtual_files::is_virtual_import_file_key(k)
                    });
                    let ws_root = bundle.state.storage_dir.join("workspace");
                    for (path, content) in workspace_files {
                        let is_vmod =
                            crate::evaluator::modules::virtual_files::is_virtual_import_file_key(
                                &path,
                            );
                        let is_sidecar = crate::lens::is_workspace_sidecar_asset_key(&path);
                        if !is_vmod && !is_sidecar {
                            continue;
                        }
                        if is_sidecar {
                            bundle
                                .state
                                .runtime
                                .set_workspace_patch_file(path.clone(), content.clone());
                        }
                        if is_vmod
                            && let Some(safe_rel) =
                                crate::evaluator::modules::virtual_files::normalize_virtual_rel_path(
                                    &path,
                                )
                        {
                            let disk_path = ws_root.join(&safe_rel);
                            if let Some(parent) = disk_path.parent()
                                && let Err(err) = std::fs::create_dir_all(parent)
                            {
                                tracing::warn!(
                                    path = %parent.display(),
                                    error = %err,
                                    "Failed creating workspace subdir for companion .tona file"
                                );
                            }
                            if let Err(err) = std::fs::write(&disk_path, &content) {
                                tracing::warn!(
                                    path = %disk_path.display(),
                                    error = %err,
                                    "Failed mirroring companion .tona file to workspace"
                                );
                            }
                        }
                        bundle.state.workspace_files.insert(path, content);
                    }
                }
                apply_new_source(&mut bundle.state, code, quantized, "Load script")
            }
            StudioBridgeRequest::FormatScript => {
                let formatted = crate::formatter::format_script(&bundle.state.source);
                apply_new_source(&mut bundle.state, formatted, true, "Format script")
            }
            StudioBridgeRequest::RetrySave | StudioBridgeRequest::SyncOutbox => {
                crate::ffi_studio_state::persist_studio_state_to_disk(&mut bundle.state);
                StudioBridgeResponse::ProjectSaved {
                    success: bundle.state.last_save_error.is_none(),
                    code: bundle.state.source.clone(),
                    revision: bundle.state.revision,
                }
            }
            StudioBridgeRequest::GetWorkspaceLens => {
                crate::ffi_workspace_ext::snapshot_workspace_response(&bundle.state)
            }
            StudioBridgeRequest::LoadWorkspaceFiles {
                master_source,
                track_sources,
            } => crate::ffi_workspace_ext::handle_load_workspace_files(
                &mut bundle.state,
                master_source,
                track_sources,
            ),
            StudioBridgeRequest::ApplyWorkspaceSurgicalEdit {
                relative_path,
                start_byte,
                end_byte,
                replacement_text,
            } => crate::ffi_workspace_ext::handle_apply_workspace_surgical_edit(
                &mut bundle.state,
                relative_path,
                start_byte,
                end_byte,
                replacement_text,
            ),
            StudioBridgeRequest::GetLens | StudioBridgeRequest::GetStudioState => {
                snapshot_document_response(&bundle.state)
            }
            StudioBridgeRequest::DispatchStudioEvent { event } => {
                crate::ffi_studio_state::handle_dispatch_studio_event(&mut bundle.state, event)
            }
            StudioBridgeRequest::ConfigureAudioDevice {
                output_device_id,
                input_device_id,
                sample_rate,
                buffer_size,
                monitor_trim_db,
                input_channel_count,
                input_route,
                track_input_routes,
                loaded_wasm_plugins,
            } => crate::ffi_studio_state::handle_configure_audio_device(
                &mut bundle.state,
                ffi_collab_dispatch::runtime_and_style::AudioDeviceConfigPatch {
                    output_device_id,
                    input_device_id,
                    sample_rate,
                    buffer_size,
                    monitor_trim_db,
                    input_channel_count,
                    input_route,
                    track_input_routes,
                    loaded_wasm_plugins,
                },
            ),
            StudioBridgeRequest::GetTonaRackPatch { track_name } => {
                let raw_ref =
                    crate::lens::extract_tonarack_patch_ref(&bundle.state.source, &track_name);
                let patch_path = raw_ref.as_deref().filter(|r| {
                    !tona_studio_protocol::tonarack_patch::is_inline_json_patch(r)
                        && tona_studio_protocol::tonarack_patch::is_safe_workspace_patch_path(r)
                });
                let patch_json = raw_ref.as_deref().and_then(|r| {
                    crate::lens::resolve_tonarack_patch_json(
                        r,
                        &bundle.state.workspace_files,
                        bundle.state.runtime.patch_base_dir.as_deref(),
                    )
                });
                StudioBridgeResponse::TonaRackPatchLoaded {
                    track_name,
                    patch_path: patch_path.map(String::from),
                    patch_json,
                }
            }
            StudioBridgeRequest::SetMissingPolicy { policy } => {
                host_capabilities::handle_set_missing_policy(&mut bundle.state, &policy)
            }
            StudioBridgeRequest::GetMissingCapabilities { code } => {
                host_capabilities::handle_get_missing_capabilities(&bundle.state, code.as_deref())
            }
            StudioBridgeRequest::PullVocalModel { kind } => {
                host_capabilities::handle_pull_vocal_model(&mut bundle.state, &kind)
            }
            StudioBridgeRequest::SaveTonaRackPatch {
                track_name,
                patch_json,
            } => match crate::lens::save_tonarack_patch_sidecar(
                &bundle.state.source,
                &track_name,
                &patch_json,
            ) {
                Ok(saved) => {
                    bundle
                        .state
                        .workspace_files
                        .insert(saved.patch_path.clone(), saved.pretty_json.clone());
                    bundle
                        .state
                        .runtime
                        .set_workspace_patch_file(saved.patch_path, saved.pretty_json);
                    apply_new_source(
                        &mut bundle.state,
                        saved.updated_source,
                        true,
                        "Save TonaRack patch",
                    )
                }
                Err(message) => StudioBridgeResponse::Error { message },
            },
            other => {
                ffi_collab_dispatch::execute_collab_or_extended_command(&mut bundle.state, other)
            }
        };
        if is_project_reset
            || bundle.state.active_project_id != prev_project_id
            || bundle.state.active_session_hash != prev_session_hash
        {
            bundle.selective_undo.clear();
        } else if bundle.state.source != prev_source {
            bundle
                .selective_undo
                .record_local_edit(&prev_source, &bundle.state.source);
        }
        resp
    })
}

impl TonaNativeStudioInstance {
    /// Creates a new `TonaNativeStudioInstance` at `sample_rate` persisting sessions to `storage_dir`.
    /// # Errors
    /// Returns an error string if the studio instance cannot be initialized.
    pub fn new(sample_rate: f32, storage_dir: PathBuf) -> Result<Self, String> {
        let search_dirs = session_sample_search_dirs_for_storage(&storage_dir);
        let state =
            crate::runtime::sampler_loader::with_session_sample_search_dirs(&search_dirs, || {
                crate::ffi_studio_state::build_studio_inner_state(sample_rate, storage_dir)
            });
        Ok(Self {
            inner: Mutex::new(StudioInstanceBundle {
                state,
                selective_undo:
                    crate::ffi_studio_events::jj_dispatch::NativeSelectiveUndoHistory::default(),
            }),
        })
    }

    /// Resolves `namespaced_node_id` + `param_name` via [`crate::lens::TonaWorkspaceLens`] and applies
    /// a cross-file surgical replacement onto `workspace` (`Track S.2`).
    /// # Errors
    /// Returns an error string if the target parameter span is not found or replacement fails.
    pub fn apply_workspace_surgical_edit(
        workspace: &mut crate::workspace::TonaWorkspace,
        namespaced_node_id: &str,
        param_name: &str,
        replacement_text: String,
    ) -> Result<crate::lens::SurgicalEditResult, String> {
        crate::ffi_workspace_ext::apply_workspace_surgical_edit_inner(
            workspace,
            namespaced_node_id,
            param_name,
            replacement_text,
        )
    }

    /// Executes a `StudioBridgeRequest` and returns a `StudioBridgeResponse`.
    #[must_use]
    pub fn execute_command(&self, request: StudioBridgeRequest) -> StudioBridgeResponse {
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(e) => {
                return StudioBridgeResponse::Error {
                    message: format!("Studio instance mutex poisoned: {e}"),
                };
            }
        };
        let resp = execute_studio_command_locked(&mut guard, request);
        drop(guard);
        resp
    }

    /// Renders `code_override` (or the instance's active `.tona` source) offline at `44100 Hz`
    /// seeded with this session's `sample_bank` (`M25.2`).
    /// # Errors
    /// Returns compile diagnostics if compilation fails.
    pub fn render_source_with_session_samples(
        &self,
        code_override: Option<&str>,
        duration_secs: f32,
    ) -> Result<(crate::types::CompiledGraph, Vec<f32>, Vec<f32>), Vec<crate::types::Diagnostic>>
    {
        let guard = match self.inner.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let res = ffi_collab_dispatch::render_with_studio_samples(
            &guard.state,
            code_override,
            duration_secs,
        );
        drop(guard);
        res
    }
}

pub(crate) fn apply_new_source(
    state: &mut StudioInnerState,
    new_source: String,
    quantized: bool,
    description: &str,
) -> StudioBridgeResponse {
    state.redo_stack.clear();
    let compile_res = host_capabilities::compile_studio_source(state, &new_source);
    crate::ffi_studio_state::apply_new_source_with_compile_result_and_persist(
        state,
        new_source,
        compile_res,
        quantized,
        description,
    )
}

#[must_use]
pub(crate) fn snapshot_document_response(state: &StudioInnerState) -> StudioBridgeResponse {
    crate::ffi_studio_state::snapshot_document_and_studio_response(state)
}

fn describe_panic_payload(payload: &(dyn core::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("non-string panic payload")
}

/// Allocates and initializes a new [`TonaNativeStudioInstance`] over the C-ABI boundary.
/// # Safety
/// `storage_dir_ptr` must be null or a valid null-terminated UTF-8 C string pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_studio_create(
    sample_rate: f64,
    storage_dir_ptr: *const c_char,
) -> *mut TonaNativeStudioInstance {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let storage_dir = if storage_dir_ptr.is_null() {
            match crate::collab::resolve_user_tona_data_dir("studio_sessions") {
                Ok(dir) => dir,
                Err(err) => {
                    eprintln!("[tona_studio_create] Storage directory error: {err}");
                    return core::ptr::null_mut();
                }
            }
        } else {
            // SAFETY: Caller guarantees `storage_dir_ptr` is non-null and points to a valid NUL-terminated string.
            let c_str = unsafe { CStr::from_ptr(storage_dir_ptr) };
            PathBuf::from(c_str.to_string_lossy().as_ref())
        };
        match TonaNativeStudioInstance::new(sample_rate as f32, storage_dir) {
            Ok(instance) => Box::into_raw(Box::new(instance)),
            Err(err) => {
                eprintln!("[tona_studio_create] Initialization error: {err}");
                core::ptr::null_mut()
            }
        }
    }));
    match result {
        Ok(ptr) => ptr,
        Err(panic_payload) => {
            let detail = describe_panic_payload(panic_payload.as_ref());
            eprintln!("[tona_studio_create] Panic caught across FFI boundary: {detail}");
            core::ptr::null_mut()
        }
    }
}

/// Destroys a [`TonaNativeStudioInstance`] previously created by [`tona_studio_create`].
/// # Safety
/// `handle` must be null or a valid pointer returned by [`tona_studio_create`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_studio_destroy(handle: *mut TonaNativeStudioInstance) {
    if handle.is_null() {
        return;
    }
    if let Err(panic_payload) = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `handle` was allocated via `Box::into_raw` in `tona_studio_create`.
        unsafe {
            drop(Box::from_raw(handle));
        }
    })) {
        let detail = describe_panic_payload(panic_payload.as_ref());
        eprintln!("[tona_studio_destroy] Panic caught across FFI boundary: {detail}");
    }
}

/// Executes a JSON-encoded [`StudioBridgeRequest`] against `handle` and returns a C string freed via [`tona_studio_free_string`].
/// # Safety
/// `handle` and `request_json` must be valid pointers (or null, which returns an error JSON).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_studio_execute_command_json(
    handle: *mut TonaNativeStudioInstance,
    request_json: *const c_char,
) -> *mut c_char {
    let response = match catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return StudioBridgeResponse::Error {
                message: "Null TonaNativeStudioInstance handle".to_string(),
            };
        }
        if request_json.is_null() {
            return StudioBridgeResponse::Error {
                message: "Null request_json pointer".to_string(),
            };
        }
        // SAFETY: Checked non-null above; caller guarantees valid NUL-terminated string and live handle.
        let (instance, req_str) = unsafe {
            let inst = &*handle;
            let c_str = CStr::from_ptr(request_json);
            (inst, c_str.to_string_lossy())
        };
        match serde_json::from_str::<StudioBridgeRequest>(&req_str) {
            Ok(req) => instance.execute_command(req),
            Err(e) => StudioBridgeResponse::Error {
                message: format!("Failed to parse StudioBridgeRequest JSON: {e}"),
            },
        }
    })) {
        Ok(r) => r,
        Err(panic_payload) => {
            let detail = describe_panic_payload(panic_payload.as_ref());
            eprintln!(
                "[tona_studio_execute_command_json] Panic caught across FFI boundary: {detail}"
            );
            StudioBridgeResponse::Error {
                message: format!("Panic caught across FFI boundary: {detail}"),
            }
        }
    };
    let json_string = serde_json::to_string(&response).unwrap_or_else(|e| {
        format!("{{\"status\":\"error\",\"message\":\"Serialization failure: {e}\"}}")
    });
    let sanitized = json_string.replace('\0', " ");
    match CString::new(sanitized) {
        Ok(cstr) => cstr.into_raw(),
        Err(err) => {
            eprintln!("[tona_studio_execute_command_json] CString error: {err}");
            core::ptr::null_mut()
        }
    }
}

/// Frees a C string previously returned by [`tona_studio_execute_command_json`].
/// # Safety
/// `ptr` must be null or a pointer returned by [`tona_studio_execute_command_json`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_studio_free_string(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    if let Err(panic_payload) = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `ptr` was allocated by `CString::into_raw` in `tona_studio_execute_command_json`.
        unsafe {
            drop(CString::from_raw(ptr));
        }
    })) {
        let detail = describe_panic_payload(panic_payload.as_ref());
        eprintln!("[tona_studio_free_string] Panic caught across FFI boundary: {detail}");
    }
}
