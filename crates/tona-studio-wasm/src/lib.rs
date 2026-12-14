//! `tona_studio_wasm`: Web Worker WASM bindings and offline storage for `Tona` Studio.
//!
//! Exposes WASM functions for:
//! - Initializing `StudioCore` in a dedicated Web Worker (`tona_studio_wasm_init`).
//! - Dispatching encoded `ClientEnvelope` payloads and returning `ServerEnvelope` responses (`tona_studio_wasm_handle_envelope`).
//! - Executing `StudioBridgeWeb` commands and routing `MessageEvent` payloads directly in Rust (`tona_studio_wasm_execute_bridge_command_json`, `tona_studio_wasm_dispatch_worker_message_json`, `tona_studio_wasm_dispatch_js_event`).
//! - Connecting a `MessagePort` to `tonband_wasm` (`tona_studio_wasm_set_audio_port`) and ingesting real audio telemetry (`tona_studio_wasm_ingest_audio_telemetry`).
//! - Generating 60 Hz real-time telemetry frames (`tona_studio_wasm_tick_telemetry`, `tona_studio_wasm_tick_telemetry_json`).
//! - Managing OPFS (`OpfsStore`, `tona_studio_wasm_attach_opfs_sync_handle`) and `IndexedDB` (`IdbStore`) persistence.

extern crate alloc;

pub mod bridge_commands;
pub mod bridge_events;
pub mod export_slots;
pub mod host_capabilities;
pub mod idb_store;
pub mod jj_vcs_bridge;
pub mod opfs_store;
pub mod precompiled_worklet;
pub mod samples_sync;
pub mod video_stage;
pub mod vocal_models;
mod wasm_dtos;
pub mod worker;

use alloc::{string::String, vec::Vec};
use std::sync::Mutex;

pub use bridge_commands::{BridgeCommandRequest, WorkerDispatchOutcome};
pub use idb_store::{IdbRecord, IdbStore};
pub use opfs_store::{
    OpfsStore, normalize_project_id, tona_studio_wasm_take_pending_cas_deletes_json,
};
pub use precompiled_worklet::WorkletCompileResponse;
pub use samples_sync::{PersistedSampleBlobEntry, SamplesManifestDto};
use tona_studio_protocol::{ids::Rev, intent::StudioIntent};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
pub use worker::{AudioWorkletTelemetrySnapshot, WasmStudioWorker};

static GLOBAL_WORKER: Mutex<Option<WasmStudioWorker>> = Mutex::new(None);

#[cfg(test)]
pub(crate) static TEST_GLOBAL_WORKER_LOCK: Mutex<()> = Mutex::new(());

fn with_worker<R>(f: impl FnOnce(&mut WasmStudioWorker) -> R) -> R {
    let mut guard = GLOBAL_WORKER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(guard.get_or_insert_with(WasmStudioWorker::new))
}

/// Initializes the global `StudioCore` worker instance.
#[wasm_bindgen]
pub fn tona_studio_wasm_init() {
    export_slots::clear_stale();
    let mut guard = GLOBAL_WORKER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = Some(WasmStudioWorker::new());
}

/// Initializes the global `StudioCore` worker instance scoped to `project_id` (`#s=<hash>`).
#[wasm_bindgen]
pub fn tona_studio_wasm_init_for_project(project_id: &str) {
    export_slots::clear_stale();
    let mut guard = GLOBAL_WORKER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = Some(WasmStudioWorker::for_project(project_id));
}

/// Enables or disables zero-JSON binary export slot stashing for the current worker thread.
#[wasm_bindgen]
pub fn tona_studio_wasm_set_binary_export_slots_enabled(enabled: bool) {
    export_slots::set_enabled(enabled);
}

/// Removes and returns a stashed raw byte buffer produced by the last export command.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_take_export_bytes(slot_id: &str) -> Vec<u8> {
    export_slots::take_bytes(slot_id)
}

/// Removes and returns a stashed raw float32 PCM buffer produced by the last export command.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_take_export_f32(slot_id: &str) -> Vec<f32> {
    export_slots::take_f32(slot_id)
}

/// Attaches a browser `MessagePort` connected to the `tonband_wasm` `AudioWorklet`.
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[wasm_bindgen]
pub fn tona_studio_wasm_set_audio_port(port: JsValue) {
    with_worker(|w| w.set_audio_worklet_port(port));
}

fn is_stale_legacy_starter_script(src: &str) -> bool {
    src.contains("#intro 4.bars")
        && (src.contains("[x . . .") || src.contains("[C2 . C2 .") || src.contains(".clip(id: #"))
}

fn sanitize_restored_studio_state(state: &mut tona_studio_core::StudioState) {
    if is_stale_legacy_starter_script(&state.code_text) {
        state.code_text = String::from(tonalang::DEFAULT_INITIAL_SCRIPT);
    }
}

/// Attaches a dedicated worker `FileSystemSyncAccessHandle` to [`OpfsStore`] and
/// restores any non-empty persisted snapshot into `StudioCore`.
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_attach_opfs_sync_handle(handle: JsValue) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        let Ok(sync_handle) = handle.dyn_into::<web_sys::FileSystemSyncAccessHandle>() else {
            return false;
        };
        with_worker(|w| {
            w.opfs.attach_sync_handle(sync_handle);
            match w.opfs.read_snapshot() {
                Ok(bytes) if !bytes.is_empty() => match serde_json::from_slice(&bytes) {
                    Ok(mut state) => {
                        sanitize_restored_studio_state(&mut state);
                        w.core = tona_studio_core::StudioCore::with_state(state);
                        w.bump_workspace_cache_epoch();
                        w.restore_jj_repo_from_stores();
                        true
                    }
                    Err(err) => {
                        tracing::warn!(
                            "tona_studio_wasm_attach_opfs_sync_handle: snapshot decode failed: {err}"
                        );
                        false
                    }
                },
                Ok(_) => false,
                Err(err) => {
                    tracing::warn!(
                        "tona_studio_wasm_attach_opfs_sync_handle: OPFS read failed: {err}"
                    );
                    false
                }
            }
        })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        drop(handle);
        false
    }
}

/// Ingests a real-time telemetry JSON payload emitted by `tonband_wasm`.
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_ingest_audio_telemetry(json: &str) -> bool {
    with_worker(|w| w.ingest_audio_worklet_telemetry_json(json))
}

/// Ingests a zero-JSON 460-float binary telemetry buffer emitted by `tonband_wasm` (`ML.79`).
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_ingest_audio_telemetry_f32(
    telemetry_f32: &[f32],
    is_playing: bool,
) -> bool {
    with_worker(|w| w.ingest_audio_worklet_telemetry_f32(telemetry_f32, is_playing))
}

/// Registers recorded microphone take PCM buffers into `sample_bank` + `sample_wav_blobs`,
/// persists them in OPFS, and forwards them over `AUDIO_WORKLET_PORT` (`M25.3`).
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_register_recorded_take_pcm(
    track_id: &str,
    take_name: &str,
    pcm_left: &[f32],
    pcm_right: &[f32],
    sample_rate: f32,
) -> bool {
    with_worker(|w| {
        w.register_recorded_take_pcm(track_id, take_name, pcm_left, pcm_right, sample_rate)
    })
}

/// Serializes the active project's custom `.wav` samples manifest to a JSON string (`M25.3`).
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_save_samples_manifest_json() -> String {
    with_worker(WasmStudioWorker::save_samples_manifest_json)
}

/// Hydrates custom `.wav` samples from a `samples_manifest` JSON string into `sample_bank`,
/// OPFS, and `WasmAudioRuntime` over `AUDIO_WORKLET_PORT` (`M25.3`).
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_load_samples_manifest_json(json: &str) -> bool {
    with_worker(|w| w.load_samples_manifest_json(json))
}

/// Hydrates the persisted multi-project catalog JSON from browser `IndexedDB` into
/// the active worker on startup so `list_projects` survives page reloads (`M39.9`).
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_hydrate_project_catalog_json(json: &str) -> bool {
    with_worker(|w| w.hydrate_project_catalog_json(json))
}

/// Hydrates a persisted project snapshot JSON from browser `IndexedDB` into the worker's
/// `IdbStore` cache so `switch_project` restores saved projects across page reloads (`M39.9`).
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_hydrate_project_snapshot_json(project_id: &str, json: &str) -> bool {
    with_worker(|w| w.hydrate_project_snapshot_json(project_id, json))
}

/// Drains queued outbound `AudioWorklet` messages as a JSON array string.
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_drain_audio_messages_json() -> String {
    with_worker(|w| {
        let msgs = w.drain_audio_worklet_messages();
        serde_json::to_string(&msgs).unwrap_or_else(|err| {
            tracing::warn!("tona_studio_wasm_drain_audio_messages_json error: {err}");
            String::from("[]")
        })
    })
}

/// Dispatches an encoded `ClientEnvelope` (Postcard binary or JSON bytes)
/// against `StudioCore` and returns the encoded `ServerEnvelope` response.
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_handle_envelope(envelope_bytes: &[u8]) -> Vec<u8> {
    with_worker(|w| w.handle_envelope_bytes(envelope_bytes))
}

/// Executes a `StudioBridgeWeb` command JSON payload in Rust and returns the JSON response string.
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_execute_bridge_command_json(req_json: &str, project_id: &str) -> String {
    with_worker(|w| w.execute_bridge_command_json(req_json, project_id))
}

/// Executes a binary import or sample bridge command directly from a zero-copy `Uint8Array` (`M40.8g`).
///
/// Handles `import_midi_bytes`, `import_project_bundle`, `import_als_bytes`,
/// `get_mipmap_waveform_pyramid`, `load_custom_sample_wav`, and `register_sample_cas_asset`,
/// returning a serialized [`WorkerDispatchOutcome`].
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_import_binary_payload(
    cmd: &str,
    bytes: &[u8],
    meta_json: &str,
    project_id: &str,
) -> String {
    export_slots::clear_stale();
    with_worker(|w| {
        let outcome = w.execute_import_binary_payload(cmd, bytes, meta_json, project_id);
        serde_json::to_string(&outcome).unwrap_or_else(|err| {
            tracing::error!("tona_studio_wasm_import_binary_payload error: {err}");
            String::from("{\"shouldPersist\":false}")
        })
    })
}

/// Dispatches a Web Worker message JSON string in Rust and returns a serialized [`WorkerDispatchOutcome`].
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_dispatch_worker_message_json(msg_json: &str, project_id: &str) -> String {
    export_slots::clear_stale();
    with_worker(|w| {
        let outcome = w.dispatch_worker_message_json(msg_json, project_id);
        serde_json::to_string(&outcome).unwrap_or_else(|err| {
            tracing::error!("tona_studio_wasm_dispatch_worker_message_json error: {err}");
            String::from("{\"shouldPersist\":false}")
        })
    })
}

/// Dispatches a raw `MessageEvent.data` [`JsValue`] in Rust and returns a serialized [`WorkerDispatchOutcome`].
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_dispatch_js_event(event_data: JsValue, project_id: &str) -> String {
    export_slots::clear_stale();
    with_worker(|w| {
        let outcome = w.dispatch_js_event(&event_data, project_id);
        serde_json::to_string(&outcome).unwrap_or_else(|err| {
            tracing::error!("tona_studio_wasm_dispatch_js_event error: {err}");
            String::from("{\"shouldPersist\":false}")
        })
    })
}

/// Advances the transport playhead by 1/60s and produces an encoded
/// `ServerEnvelope::RealtimeTelemetry` frame.
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_tick_telemetry() -> Vec<u8> {
    with_worker(WasmStudioWorker::tick_telemetry_bytes)
}

/// Advances the transport playhead by 1/60s and produces a JSON-serialized
/// `ServerEnvelope::RealtimeTelemetry` string.
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_tick_telemetry_json() -> String {
    with_worker(|w| {
        let bytes = w.tick_telemetry_bytes();
        String::from_utf8(bytes).unwrap_or_else(|err| {
            tracing::warn!("tona_studio_wasm_tick_telemetry_json UTF-8 error: {err}");
            String::from("{}")
        })
    })
}

/// Saves a full project snapshot and returns the serialized JSON bytes.
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_save_snapshot() -> Vec<u8> {
    with_worker(|w| match serde_json::to_vec(&w.core.state) {
        Ok(bytes) => {
            if let Err(storage_err) = w.opfs.save_snapshot(&bytes) {
                tracing::warn!("tona_studio_wasm_save_snapshot: OPFS save error: {storage_err}");
            }
            bytes
        }
        Err(err) => {
            tracing::error!("tona_studio_wasm_save_snapshot: state serialization failed: {err}");
            Vec::new()
        }
    })
}

/// Loads a project state snapshot from JSON bytes into the active worker.
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_load_snapshot(bytes: &[u8]) -> bool {
    match serde_json::from_slice(bytes) {
        Ok(mut state) => with_worker(|w| {
            sanitize_restored_studio_state(&mut state);
            w.core.state = state;
            w.bump_workspace_cache_epoch();
            if let Err(storage_err) = w.opfs.save_snapshot(bytes) {
                tracing::warn!("tona_studio_wasm_load_snapshot: OPFS save error: {storage_err}");
            }
            true
        }),
        Err(err) => {
            tracing::error!("tona_studio_wasm_load_snapshot: JSON deserialization failed: {err}");
            false
        }
    }
}

/// Serializes current studio state to a JSON string.
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_get_state_json() -> String {
    with_worker(|w| match serde_json::to_string(&w.core.state) {
        Ok(json) => json,
        Err(err) => {
            tracing::warn!("tona_studio_wasm_get_state_json error: {err}");
            String::from("{}")
        }
    })
}

/// Deserializes studio state from a JSON string into the active worker.
///
/// Supports both full [`tona_studio_core::StudioState`] snapshots and lightweight
/// `{ "source": "...", "revision": N }` script payloads.
///
/// # Panics
/// Panics if the global worker mutex is poisoned.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_load_state_json(json: &str) -> bool {
    match serde_json::from_str::<tona_studio_core::StudioState>(json) {
        Ok(mut state) => {
            return with_worker(|w| {
                sanitize_restored_studio_state(&mut state);
                w.core = tona_studio_core::StudioCore::with_state(state);
                w.bump_workspace_cache_epoch();
                let code = w.core.state().code_text.clone();
                let bpm = w.core.state().transport.bpm;
                w.jj_repo = jj_vcs_bridge::build_initial_wasm_jj_repo(&code, bpm);
                true
            });
        }
        Err(state_err) => match serde_json::from_str::<serde_json::Value>(json) {
            Ok(val) => {
                if let Some(source) = val
                    .get("source")
                    .or_else(|| val.get("code_text"))
                    .or_else(|| val.get("code"))
                    .and_then(serde_json::Value::as_str)
                {
                    let rev = val.get("revision").and_then(serde_json::Value::as_u64);
                    return with_worker(|w| {
                        let code_str = if is_stale_legacy_starter_script(source) {
                            String::from(tonalang::DEFAULT_INITIAL_SCRIPT)
                        } else {
                            String::from(source)
                        };
                        if let Err(err) = w.core.apply_intent(StudioIntent::EditCodeText {
                            new_text: code_str.clone(),
                        }) {
                            tracing::debug!(
                                "tona_studio_wasm_load_state_json direct update: {err}"
                            );
                            w.core.state_mut().workspace_files =
                                tonalang::lens::workspace_files_from_source(&code_str);
                            w.core.state_mut().code_text = code_str;
                        }
                        if let Some(r) = rev {
                            w.core.state_mut().revision = Rev(r);
                        }
                        w.core.clear_history();
                        w.bump_workspace_cache_epoch();
                        let baseline_code = w.core.state().code_text.clone();
                        let baseline_bpm = w.core.state().transport.bpm;
                        w.jj_repo =
                            jj_vcs_bridge::build_initial_wasm_jj_repo(&baseline_code, baseline_bpm);
                        true
                    });
                }
                tracing::warn!(
                    "tona_studio_wasm_load_state_json: neither StudioState ({state_err}) nor script payload"
                );
            }
            Err(json_err) => {
                tracing::warn!("tona_studio_wasm_load_state_json: invalid JSON: {json_err}");
            }
        },
    }
    false
}

/// Extracts the [`tonalang::lens::TonaDocumentLens`] for `code` as a JSON string.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_extract_lens_json(code: &str) -> String {
    tona_studio_core::extract_document_lens_json(code)
}

/// Extracts the full 157-module DSP catalog and supported scales as a JSON string.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_get_catalog_json() -> String {
    tona_studio_core::extract_module_catalog_json()
}

/// Compiles `.tona` `source` off-RT in the Web Worker into a [`WorkletCompileResponse`] JSON (`ML.106c`).
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_compile_worklet_graph_json(source: &str, project_id: &str) -> String {
    let response = match GLOBAL_WORKER.lock() {
        Ok(guard) => precompiled_worklet::compile_worklet_graph_with_worker(
            source,
            project_id,
            guard.as_ref(),
        ),
        Err(poisoned) => {
            tracing::warn!("tona_studio_wasm_compile_worklet_graph_json: worker mutex poisoned");
            let guard = poisoned.into_inner();
            precompiled_worklet::compile_worklet_graph_with_worker(
                source,
                project_id,
                guard.as_ref(),
            )
        }
    };
    precompiled_worklet::serialize_worklet_compile_response(&response)
}

/// Returns `true` when `tona-studio-wasm` was compiled with opt-in `flm-gpu-wgpu` WebGPU compute.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_webgpu_compute_compiled() -> bool {
    let compiled = audio_engine::dsp::vocal_synth::is_pocket_tts_wgpu_feature_enabled();
    tracing::trace!(compiled, "tona_studio_wasm_webgpu_compute_compiled queried");
    compiled
}

/// Asynchronously initializes browser WebGPU (`wgpu`) compute for in-process `PocketTTS` synthesis.
///
/// # Errors
/// Rejects with a JS error string if no compatible WebGPU adapter is available or weight upload
/// fails.
#[cfg(feature = "flm-gpu-wgpu")]
#[wasm_bindgen]
pub async fn tona_studio_wasm_enable_webgpu_compute() -> Result<JsValue, JsValue> {
    audio_engine::dsp::vocal_synth::enable_pocket_tts_wgpu_async()
        .await
        .map(|()| JsValue::from_bool(true))
        .map_err(|err| JsValue::from_str(&err))
}

#[cfg(test)]
mod webgpu_compute_tests {
    use super::*;

    #[test]
    fn webgpu_compute_compiled_flag_matches_feature_gate() {
        assert_eq!(
            tona_studio_wasm_webgpu_compute_compiled(),
            cfg!(feature = "flm-gpu-wgpu")
        );
    }
}
