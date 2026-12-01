//! Zero-copy `#[wasm_bindgen]` binary sample, CAS hydration, and recorded-take commit entrypoints (`M40.1`).

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use serde::Serialize;
use tona_studio_core::{extract_arrangement_slice, extract_workspace_slice};
use tona_studio_protocol::server::{ServerEnvelope, StateDelta, StudioSlice};
use tonalang::{runtime::SampleBuffer, workspace::compute_sha256_bytes_hex};
use wasm_bindgen::prelude::*;

use super::FinalizeRecordedTakeRequest;
use crate::{opfs_store::SampleCasIndexEntry, worker::WasmStudioWorker};

#[derive(Debug, Serialize)]
struct RecordedTakeCommittedWireDto<'a> {
    ok: bool,
    status: &'static str,
    take_path: &'a str,
    track_id: &'a str,
    sha256: &'a str,
    revision: u64,
    code: &'a str,
    state_json: String,
    samples_manifest_json: String,
    envelope: ServerEnvelope,
    document_updated: serde_json::Value,
}

#[derive(Debug, Serialize)]
struct RecordedTakeFailedWireDto<'a> {
    ok: bool,
    status: &'static str,
    message: &'a str,
}

#[derive(Debug, Serialize)]
struct CasSampleRegisteredWireDto<'a> {
    status: &'static str,
    logical_path: &'a str,
    sha256_hex: &'a str,
    byte_len: usize,
    sample_rate: u32,
    channels: u16,
}

impl WasmStudioWorker {
    /// Drains all newly generated `(sha256, wav_bytes)` binary CAS blobs queued during
    /// `bounce_in_place`, `render_comp_takes`, `freeze_track`, audio `consolidate`,
    /// `create_empty_lane_clip` (`silence.wav`), or take recording (`M40.1`).
    pub fn take_pending_cas_blobs(&mut self) -> Vec<(String, Vec<u8>)> {
        self.opfs.take_pending_cas_blobs()
    }

    /// Collects all registered project WAV blobs from the canonical CAS index for `.tona` v3 export (`M40.1`).
    #[must_use]
    pub fn collect_project_sample_wav_blobs(&self) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        if let Some(index) = self.opfs.active_sample_cas_index() {
            for (path, entry) in index {
                if let Some(arc) = self.opfs.read_cas_blob_arc(&entry.sha256) {
                    out.insert(path.clone(), arc.to_vec());
                }
            }
        }
        for (path, bytes) in &self.sample_wav_blobs {
            if !bytes.is_empty() {
                out.entry(path.clone()).or_insert_with(|| bytes.clone());
            }
        }
        out
    }

    /// Returns the number of distinct canonical binary CAS blobs stored for this worker (`M40.1`).
    #[must_use]
    pub fn canonical_cas_blob_count(&self) -> usize {
        self.opfs.list_cas_hashes().len()
    }

    /// Returns the active project's `logical_path -> sha256` CAS index entry if present (`M40.1`).
    #[must_use]
    pub fn lookup_sample_cas_index(&self, logical_path: &str) -> Option<SampleCasIndexEntry> {
        self.opfs
            .active_sample_cas_index()
            .and_then(|m| m.get(logical_path.trim()))
            .cloned()
    }

    /// Registers binary WAV bytes straight from a JS `Uint8Array` and returns a `WaveformPyramidReadyDto` JSON string.
    pub fn execute_load_custom_sample_wav_bytes(
        &mut self,
        sample_name: &str,
        wav_bytes: &[u8],
        project_id: &str,
        mark_cas_pending: bool,
    ) -> String {
        self.bind_or_switch_project(project_id);
        let clean_name = sample_name.trim();
        if clean_name.is_empty() {
            return serde_json::to_string(&crate::wasm_dtos::error_response_val(
                "Sample name cannot be empty",
            ))
            .unwrap_or_else(|err| {
                tracing::warn!("empty sample error serialize failed: {err}");
                String::from("{\"status\":\"error\"}")
            });
        }
        if wav_bytes.is_empty() {
            let lower = clean_name.to_ascii_lowercase();
            if let Some(existing) = self
                .sample_bank
                .get(clean_name)
                .or_else(|| self.sample_bank.get(&lower))
                .cloned()
            {
                let sha256_hex = match self.lookup_sample_cas_index(clean_name).map(|e| e.sha256) {
                    Some(sha) => sha,
                    None => self
                        .sample_wav_blobs
                        .get(clean_name)
                        .map_or_else(String::new, |b| compute_sha256_bytes_hex(b)),
                };
                return serialize_pyramid_ready(clean_name, sha256_hex, &existing);
            }
        }
        match self.register_sample_wav_bytes_with_pending(
            clean_name,
            wav_bytes,
            true,
            mark_cas_pending,
        ) {
            Ok((decoded, canonical_wav)) => {
                let sha256_hex = compute_sha256_bytes_hex(&canonical_wav);
                serialize_pyramid_ready(clean_name, sha256_hex, &decoded)
            }
            Err(message) => serde_json::to_string(&crate::wasm_dtos::error_response_val(message))
                .unwrap_or_else(|err| {
                    tracing::warn!("sample error serialize failed: {err}");
                    String::from("{\"status\":\"error\"}")
                }),
        }
    }

    /// Commits a recorded take (including auto-punch loop rollover `explicit_start_beat`) into
    /// binary CAS + `song {}`, persists snapshot state, and builds the immediate UI `StateDelta`
    /// + `DocumentUpdated` wire payload (`M40.1`).
    pub fn register_recorded_take_pcm_with_envelope_json(
        &mut self,
        track_id: &str,
        take_name: &str,
        pcm_left: &[f32],
        pcm_right: &[f32],
        sample_rate: f32,
        explicit_start_beat: Option<f64>,
    ) -> String {
        let start_beat = explicit_start_beat
            .filter(|b| b.is_finite() && *b >= 0.0)
            .or_else(|| self.take_recorded_punch_in(track_id))
            .unwrap_or_else(|| self.core.state().transport.playhead.0.max(0.0));
        let req = FinalizeRecordedTakeRequest {
            track_id,
            requested_take_name: take_name,
            pcm_left,
            pcm_right,
            sample_rate,
            start_beat,
            latency_comp_frames: 0,
        };
        let committed = match self.finalize_recorded_take_into_song(&req) {
            Ok(res) => res,
            Err(err) => {
                tracing::warn!("register_recorded_take_pcm_with_envelope_json failed: {err}");
                return serde_json::to_string(&RecordedTakeFailedWireDto {
                    ok: false,
                    status: "error",
                    message: &err,
                })
                .unwrap_or_else(|ser_err| {
                    tracing::warn!("take failure serialize error: {ser_err}");
                    String::from("{\"ok\":false,\"status\":\"error\"}")
                });
            }
        };

        self.sync_working_copy_to_jj_repo("Record audio take");
        self.core.state_mut().slice_versions.bump_workspace();
        self.core.state_mut().slice_versions.bump_arrangement();
        self.persist_current_project_logged("take_recording_stopped");

        let rev = self.core.state().revision;
        let slices = alloc::vec![
            StudioSlice::Workspace(extract_workspace_slice(self.core.state())),
            StudioSlice::Arrangement(extract_arrangement_slice(self.core.state())),
        ];
        let envelope = ServerEnvelope::StateDelta(StateDelta::new_slices(rev, None, slices));
        let (document_updated, _) = self.build_document_updated_response(true);
        let state_json = serde_json::to_string(&self.core.state).unwrap_or_else(|err| {
            tracing::warn!("take_recording_stopped state_json serialize error: {err}");
            String::from("{}")
        });
        let samples_manifest_json = self.save_samples_manifest_json();
        self.samples_manifest_dirty = false;

        let dto = RecordedTakeCommittedWireDto {
            ok: true,
            status: "document_updated",
            take_path: &committed.take_path,
            track_id: &committed.track_ident,
            sha256: &committed.sha256,
            revision: rev.0,
            code: &committed.updated_source,
            state_json,
            samples_manifest_json,
            envelope,
            document_updated,
        };
        serde_json::to_string(&dto).unwrap_or_else(|err| {
            tracing::warn!("RecordedTakeCommittedWireDto serialize error: {err}");
            String::from("{\"ok\":false,\"status\":\"error\"}")
        })
    }
}

fn serialize_pyramid_ready(
    sample_name: &str,
    sha256_hex: String,
    decoded: &SampleBuffer,
) -> String {
    let channels = decoded.channels.max(1);
    let total_frames = decoded.data.len() / channels;
    let sample_rate = decoded.sample_rate;
    let pyramid =
        audio_engine::dsp::waveform_pyramid::MipmapWaveformPyramid::build_from_interleaved(
            &decoded.data,
            channels,
            sample_rate.max(1.0),
        );
    let val = crate::wasm_dtos::to_json_val(&crate::wasm_dtos::WaveformPyramidReadyDto {
        status: "waveform_pyramid_ready",
        track_id: String::from(sample_name),
        sha256_hex,
        sample_rate,
        total_frames,
        pyramid,
    });
    serde_json::to_string(&val).unwrap_or_else(|err| {
        tracing::warn!("serialize_pyramid_ready error: {err}");
        String::from("{\"status\":\"error\"}")
    })
}

/// Ingests raw `.wav` bytes directly from a JS `Uint8Array` without JSON integer-array serialization (`M40.1`).
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_load_custom_sample_wav_bytes(
    sample_name: &str,
    wav_bytes: &[u8],
    project_id: &str,
    mark_cas_pending: bool,
) -> String {
    crate::with_worker(|w| {
        w.execute_load_custom_sample_wav_bytes(sample_name, wav_bytes, project_id, mark_cas_pending)
    })
}

/// Verifies and registers a binary CAS sample directly from a JS `Uint8Array` (`M40.1`).
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_register_sample_cas_bytes(
    logical_path: &str,
    sha256_hex: &str,
    raw_bytes: &[u8],
    project_id: &str,
) -> String {
    crate::with_worker(|w| {
        w.bind_or_switch_project(project_id);
        match w.register_binary_cas_blob(logical_path, sha256_hex, raw_bytes) {
            Ok(entry) => {
                let dto = CasSampleRegisteredWireDto {
                    status: "ok",
                    logical_path: &entry.name,
                    sha256_hex: &entry.sha256,
                    byte_len: entry.byte_len,
                    sample_rate: entry.sample_rate,
                    channels: entry.channels,
                };
                serde_json::to_string(&dto).unwrap_or_else(|err| {
                    tracing::warn!("CasSampleRegisteredWireDto serialize error: {err}");
                    String::from("{\"status\":\"error\"}")
                })
            }
            Err(message) => serde_json::to_string(&crate::wasm_dtos::error_response_val(message))
                .unwrap_or_else(|ser_err| {
                    tracing::warn!("CAS error serialize failed: {ser_err}");
                    String::from("{\"status\":\"error\"}")
                }),
        }
    })
}

/// Commits recorded take PCM into CAS + `song {}`, persists state, and returns `{ ok, state_json, samples_manifest_json, envelope, document_updated }` (`M40.1`).
///
/// Pass a negative `start_beat` (e.g. `-1.0`) to use the stored punch-in or current playhead beat,
/// or a non-negative `start_beat` for explicit loop auto-punch rollover placement.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_register_recorded_take_pcm_json(
    track_id: &str,
    take_name: &str,
    pcm_left: &[f32],
    pcm_right: &[f32],
    sample_rate: f32,
    start_beat: f64,
) -> String {
    let explicit = (start_beat.is_finite() && start_beat >= 0.0).then_some(start_beat);
    crate::with_worker(|w| {
        w.register_recorded_take_pcm_with_envelope_json(
            track_id,
            take_name,
            pcm_left,
            pcm_right,
            sample_rate,
            explicit,
        )
    })
}
