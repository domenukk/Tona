//! Audio clip timeline placement, multi-stem placement, clip audio property mutations,
//! multi-take equal-power comping (`render_comp_takes`), and binary CAS registration/sync
//! bridge handlers for [`WasmStudioWorker`] (`M39.3`, `M39.4`).

use alloc::{format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use tonalang::lens::workspace::{
    AudioStemPlacement, SongClipMutation, apply_song_clip_mutation_to_source,
    place_audio_clip_on_timeline_in_source, place_multi_stem_audio_clips_in_source,
};

use crate::{
    bridge_commands::BridgeCommandRequest,
    samples_sync::{CompTakeSegmentSpec, PersistedSampleBlobEntry},
    worker::WasmStudioWorker,
};

const DEFAULT_COMP_CROSSFADE_MS: f32 = 4.0;

#[derive(Debug, Default, Deserialize)]
struct PlaceAudioClipPayload {
    #[serde(default, alias = "target_track")]
    track_id: Option<String>,
    #[serde(default, alias = "beat")]
    start_beat: Option<f64>,
    #[serde(default, alias = "sample_name")]
    sample_path: Option<String>,
    #[serde(default, alias = "dur_beats")]
    duration_beats: Option<f64>,
    #[serde(default, alias = "bpm")]
    clip_bpm: Option<f64>,
    #[serde(default)]
    wav_bytes: Option<Vec<u8>>,
}

#[derive(Debug, Default, Deserialize)]
struct AudioStemItemPayload {
    #[serde(default, alias = "sample_name")]
    sample_path: String,
    #[serde(default, alias = "dur_beats")]
    duration_beats: Option<f64>,
    #[serde(default, alias = "bpm")]
    clip_bpm: Option<f64>,
    #[serde(default, alias = "track_id")]
    target_track: Option<String>,
    #[serde(default)]
    wav_bytes: Option<Vec<u8>>,
}

#[derive(Debug, Default, Deserialize)]
struct PlaceMultiStemPayload {
    #[serde(default, alias = "beat")]
    start_beat: Option<f64>,
    #[serde(default)]
    stems: Vec<AudioStemItemPayload>,
}

#[derive(Debug, Default, Deserialize)]
struct AudioClipPropertiesPayload {
    #[serde(default)]
    track_id: Option<String>,
    #[serde(default)]
    clip_id: Option<String>,
    #[serde(default, alias = "label")]
    clip_label: Option<String>,
    #[serde(default)]
    start_beat: Option<f64>,
    #[serde(default)]
    gain_db: Option<f64>,
    #[serde(default)]
    fade_in_beats: Option<f64>,
    #[serde(default)]
    fade_out_beats: Option<f64>,
    #[serde(default)]
    fade_curve: Option<String>,
    #[serde(default)]
    loop_enabled: Option<bool>,
    #[serde(default)]
    loop_length_beats: Option<f64>,
    #[serde(default, alias = "warp")]
    warp_mode: Option<String>,
    #[serde(default, alias = "bpm")]
    source_bpm: Option<f64>,
    #[serde(default, alias = "pitch")]
    pitch_semitones: Option<f64>,
    #[serde(default, alias = "is_reversed")]
    reverse: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct CompTakeSegmentPayload {
    #[serde(default)]
    take_path: String,
    #[serde(default)]
    take_id: Option<String>,
    #[serde(default)]
    start_beat: f64,
    #[serde(default)]
    end_beat: f64,
    #[serde(default, alias = "sample_offset_beats")]
    source_offset_beats: f64,
}

#[derive(Debug, Default, Deserialize)]
struct RenderCompTakesPayload {
    #[serde(default)]
    track_id: String,
    #[serde(default)]
    crossfade_ms: Option<f32>,
    #[serde(default)]
    segments: Vec<CompTakeSegmentPayload>,
}

#[derive(Debug, Default, Deserialize)]
struct RegisterSampleCasAssetPayload {
    #[serde(default, alias = "sample_name", alias = "sample_path")]
    logical_path: String,
    #[serde(default, alias = "sha256")]
    sha256_hex: String,
    #[serde(default, alias = "wav_bytes")]
    byte_data: Option<Vec<u8>>,
}

#[derive(Debug, Default, Deserialize)]
struct FindMissingCasPayload {
    #[serde(default)]
    manifest_json: Option<String>,
}

#[derive(Debug, Serialize)]
struct SampleCasRegisteredDto {
    status: &'static str,
    entry: PersistedSampleBlobEntry,
}

#[derive(Debug, Serialize)]
struct SampleCasMissingDto {
    status: &'static str,
    logical_path: String,
    sha256_hex: String,
    missing: bool,
}

#[derive(Debug, Serialize)]
struct MissingCasEntriesDto {
    status: &'static str,
    missing: Vec<PersistedSampleBlobEntry>,
}

fn sanitize_comp_track_ident(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else if ch == '-' || ch == ' ' {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        String::from("rec")
    } else if trimmed.as_bytes()[0].is_ascii_digit() {
        format!("rec_{trimmed}")
    } else {
        String::from(trimmed)
    }
}

fn parse_optional_payload<T: Default + for<'de> Deserialize<'de>>(
    ev: Option<&serde_json::Value>,
    context: &str,
) -> Result<T, String> {
    match ev {
        Some(val) => serde_json::from_value::<T>(val.clone())
            .map_err(|err| format!("Invalid {context} payload: {err}")),
        None => Ok(T::default()),
    }
}

impl WasmStudioWorker {
    /// Handles M39.3 audio timeline commands and M39.4 multi-take comping / binary CAS commands,
    /// reachable via both top-level `cmd` and `dispatch_studio_event` `event_kind`.
    pub(crate) fn execute_audio_timeline_or_cas_command(
        &mut self,
        action: &str,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> Option<(serde_json::Value, bool)> {
        match action {
            "place_audio_clip_on_timeline" => {
                Some(self.handle_place_audio_clip_on_timeline(ev, req))
            }
            "place_multi_stem_audio_clips" => {
                Some(self.handle_place_multi_stem_audio_clips(ev, req))
            }
            "update_audio_clip_properties" => {
                Some(self.handle_update_audio_clip_properties(ev, req))
            }
            "render_comp_takes" => Some(self.handle_render_comp_takes(ev, req)),
            "register_sample_cas_asset" => Some(self.handle_register_sample_cas_asset(ev, req)),
            "find_missing_cas_manifest_entries" => {
                Some(self.handle_find_missing_cas_manifest_entries(ev, req))
            }
            _ => None,
        }
    }

    fn handle_place_audio_clip_on_timeline(
        &mut self,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let payload: PlaceAudioClipPayload =
            match parse_optional_payload(ev, "place_audio_clip_on_timeline") {
                Ok(p) => p,
                Err(message) => return (crate::wasm_dtos::error_response_val(message), false),
            };
        let sample_path = payload
            .sample_path
            .as_deref()
            .or(req.sample_path.as_deref())
            .or(req.sample_name.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(path) = sample_path else {
            return (
                crate::wasm_dtos::error_response_val(
                    "place_audio_clip_on_timeline requires sample_path",
                ),
                false,
            );
        };
        let wav_bytes = payload
            .wav_bytes
            .as_deref()
            .or(req.wav_bytes.as_deref())
            .filter(|b| !b.is_empty());
        if let Some(bytes) = wav_bytes
            && let Err(err) = self.register_sample_wav_bytes(path, bytes, true)
        {
            tracing::warn!(
                sample_path = %path,
                error = %err,
                "place_audio_clip_on_timeline sample decode warning"
            );
        }
        let source = self.core.state().code_text.clone();
        let target_track = payload
            .track_id
            .as_deref()
            .or(req.track_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let start_beat = payload
            .start_beat
            .or(req.start_beat)
            .or(req.beat)
            .unwrap_or(0.0)
            .max(0.0);
        let dur_beats = payload
            .duration_beats
            .or_else(|| req.duration_beats.map(f64::from));
        let clip_bpm = payload.clip_bpm.or(req.bpm);
        match place_audio_clip_on_timeline_in_source(
            &source,
            target_track,
            start_beat,
            path,
            dur_beats,
            clip_bpm,
        ) {
            Ok((mutated, _track_id)) => self.apply_mutated_code(mutated),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_place_multi_stem_audio_clips(
        &mut self,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let payload: PlaceMultiStemPayload =
            match parse_optional_payload(ev, "place_multi_stem_audio_clips") {
                Ok(p) => p,
                Err(message) => return (crate::wasm_dtos::error_response_val(message), false),
            };
        if payload.stems.is_empty() {
            return (
                crate::wasm_dtos::error_response_val(
                    "place_multi_stem_audio_clips requires at least one stem",
                ),
                false,
            );
        }
        let mut placements = Vec::with_capacity(payload.stems.len());
        for stem in &payload.stems {
            let clean_path = stem.sample_path.trim();
            if let Some(bytes) = stem.wav_bytes.as_deref().filter(|b| !b.is_empty())
                && !clean_path.is_empty()
                && let Err(err) = self.register_sample_wav_bytes(clean_path, bytes, true)
            {
                tracing::warn!(
                    sample_path = %clean_path,
                    error = %err,
                    "place_multi_stem_audio_clips sample decode warning"
                );
            }
            placements.push(AudioStemPlacement {
                sample_path: String::from(clean_path),
                dur_beats: stem.duration_beats,
                clip_bpm: stem.clip_bpm,
                target_track: stem.target_track.clone(),
            });
        }
        let source = self.core.state().code_text.clone();
        let start_beat = payload
            .start_beat
            .or(req.start_beat)
            .or(req.beat)
            .unwrap_or(0.0)
            .max(0.0);
        match place_multi_stem_audio_clips_in_source(&source, &placements, start_beat) {
            Ok((mutated, _track_ids)) => self.apply_mutated_code(mutated),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_update_audio_clip_properties(
        &mut self,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let payload: AudioClipPropertiesPayload =
            match parse_optional_payload(ev, "update_audio_clip_properties") {
                Ok(p) => p,
                Err(message) => return (crate::wasm_dtos::error_response_val(message), false),
            };
        let source = self.core.state().code_text.clone();
        let lens = tonalang::lens::extract_document_lens(&source);
        let track_id = payload
            .track_id
            .as_deref()
            .or(req.track_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| lens.instruments.first().map(|i| i.instrument_id.as_str()));
        let Some(tid) = track_id else {
            return (
                crate::wasm_dtos::error_response_val(
                    "No target track available for update_audio_clip_properties",
                ),
                false,
            );
        };
        let clip_id = payload
            .clip_id
            .as_deref()
            .or(req.label.as_deref())
            .unwrap_or("clip");
        let mutation = SongClipMutation::UpdateAudioProperties {
            gain_db: payload.gain_db,
            fade_in_beats: payload.fade_in_beats,
            fade_out_beats: payload.fade_out_beats,
            fade_curve: payload.fade_curve,
            loop_enabled: payload.loop_enabled,
            loop_length_beats: payload.loop_length_beats,
            warp_mode: payload.warp_mode.or_else(|| req.mode.clone()),
            source_bpm: payload.source_bpm.or(req.bpm),
            pitch_semitones: payload
                .pitch_semitones
                .or_else(|| req.semitones.map(f64::from)),
            reverse: payload.reverse,
            start_beat: payload.start_beat.or(req.start_beat),
            clip_label: payload.clip_label.or_else(|| req.label.clone()),
        };
        match apply_song_clip_mutation_to_source(&source, tid, clip_id, &mutation, &lens) {
            Ok((mutated, _desc)) => self.apply_mutated_code(mutated),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_render_comp_takes(
        &mut self,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let payload: RenderCompTakesPayload = match parse_optional_payload(ev, "render_comp_takes")
        {
            Ok(p) => p,
            Err(message) => return (crate::wasm_dtos::error_response_val(message), false),
        };
        let track_id = if payload.track_id.trim().is_empty() {
            req.track_id.as_deref().map_or("vox", str::trim)
        } else {
            payload.track_id.trim()
        };
        let ident = sanitize_comp_track_ident(track_id);
        let crossfade_ms = payload.crossfade_ms.unwrap_or(DEFAULT_COMP_CROSSFADE_MS);
        let specs: Vec<CompTakeSegmentSpec> = payload
            .segments
            .iter()
            .map(|seg| {
                let trimmed = seg.take_path.trim();
                let resolved_path = if !trimmed.is_empty() {
                    String::from(trimmed)
                } else if let Some(tid) = seg
                    .take_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if tid.to_ascii_lowercase().ends_with(".wav") {
                        String::from(tid)
                    } else {
                        format!("audio/rec/{ident}_{tid}.wav")
                    }
                } else {
                    String::new()
                };
                CompTakeSegmentSpec {
                    take_path: resolved_path,
                    start_beat: seg.start_beat,
                    end_beat: seg.end_beat,
                    source_offset_beats: seg.source_offset_beats,
                }
            })
            .collect();
        match self.comp_takes_into_song(track_id, &specs, crossfade_ms) {
            Ok(outcome) => self.apply_mutated_code(outcome.updated_source),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_register_sample_cas_asset(
        &mut self,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let payload: RegisterSampleCasAssetPayload =
            match parse_optional_payload(ev, "register_sample_cas_asset") {
                Ok(p) => p,
                Err(message) => return (crate::wasm_dtos::error_response_val(message), false),
            };
        let logical_path = if payload.logical_path.trim().is_empty() {
            req.sample_path
                .as_deref()
                .or(req.sample_name.as_deref())
                .map_or_else(String::new, |s| String::from(s.trim()))
        } else {
            payload.logical_path.trim().to_owned()
        };
        let sha256_hex = payload.sha256_hex.trim();
        let maybe_bytes = payload
            .byte_data
            .as_deref()
            .or(req.wav_bytes.as_deref())
            .filter(|b| !b.is_empty());

        if let Some(bytes) = maybe_bytes {
            return match self.register_binary_cas_blob(&logical_path, sha256_hex, bytes) {
                Ok(entry) => (
                    crate::wasm_dtos::to_json_val(&SampleCasRegisteredDto {
                        status: "sample_cas_registered",
                        entry,
                    }),
                    true,
                ),
                Err(message) => (crate::wasm_dtos::error_response_val(message), false),
            };
        }

        let cached = match self.opfs.read_cas_blob(sha256_hex) {
            Ok(Some(bytes)) => Some(bytes),
            Ok(None) => self
                .idb
                .get_binary_blob(sha256_hex)
                .map(|rec| rec.bytes.clone()),
            Err(message) => return (crate::wasm_dtos::error_response_val(message), false),
        };
        if let Some(bytes) = cached {
            return match self.register_binary_cas_blob(&logical_path, sha256_hex, &bytes) {
                Ok(entry) => (
                    crate::wasm_dtos::to_json_val(&SampleCasRegisteredDto {
                        status: "sample_cas_registered",
                        entry,
                    }),
                    true,
                ),
                Err(message) => (crate::wasm_dtos::error_response_val(message), false),
            };
        }

        (
            crate::wasm_dtos::to_json_val(&SampleCasMissingDto {
                status: "sample_cas_missing",
                logical_path,
                sha256_hex: String::from(sha256_hex),
                missing: true,
            }),
            false,
        )
    }

    fn handle_find_missing_cas_manifest_entries(
        &self,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let payload: FindMissingCasPayload =
            match parse_optional_payload(ev, "find_missing_cas_manifest_entries") {
                Ok(p) => p,
                Err(message) => return (crate::wasm_dtos::error_response_val(message), false),
            };
        let manifest_json = payload
            .manifest_json
            .or_else(|| req.content.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.build_samples_manifest_json());
        match self.find_missing_cas_manifest_entries(&manifest_json) {
            Ok(missing) => (
                crate::wasm_dtos::to_json_val(&MissingCasEntriesDto {
                    status: "missing_cas_entries",
                    missing,
                }),
                false,
            ),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }
}
