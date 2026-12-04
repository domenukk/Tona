//! Strongly-typed `#[derive(Serialize)]` outbound DTOs for `tona_studio_wasm` (`M27.2`).
//!
//! Replaces untyped `serde_json::json!` object literals across Web Worker responses and
//! `AudioWorklet` `MessagePort` commands while preserving 100% wire-compatible JSON field names.

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use serde::Serialize;
use tona_studio_protocol::ids::ClientSeq;

/// Serializes any strongly-typed DTO into a [`serde_json::Value`], logging on unexpected failure.
#[must_use]
pub fn to_json_val<T: Serialize>(dto: &T) -> serde_json::Value {
    match serde_json::to_value(dto) {
        Ok(val) => val,
        Err(err) => {
            tracing::error!("Failed to serialize WASM DTO to serde_json::Value: {err}");
            serde_json::Value::Object(serde_json::Map::new())
        }
    }
}

/// Builds a wire-compatible `{"status": "error", "message": ...}` JSON value.
#[must_use]
pub fn error_response_val(message: impl Into<String>) -> serde_json::Value {
    to_json_val(&ErrorStatusDto {
        status: "error",
        message: message.into(),
    })
}

/// Builds a wire-compatible `{"status": "ok"}` JSON value.
#[must_use]
pub fn ok_response_val() -> serde_json::Value {
    to_json_val(&OkStatusDto { status: "ok" })
}

// ============================================================================
// AudioWorklet MessagePort Command DTOs
// ============================================================================

#[derive(Debug, Serialize)]
pub struct WorkletLoadScriptCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub source: &'a str,
    pub rev: u64,
}

#[derive(Debug, Serialize)]
pub struct WorkletTransportCmd {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub is_playing: bool,
    pub is_recording: bool,
    pub bpm: f64,
    #[serde(rename = "beatsPerBar")]
    pub beats_per_bar: f64,
    pub playhead_beat: f64,
    pub loop_start: f64,
    pub loop_end: f64,
    pub loop_enabled: bool,
}

#[derive(Debug, Serialize)]
pub struct WorkletSetTrackSoloCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "trackName")]
    pub track_name: &'a str,
    pub solo: bool,
}

#[derive(Debug, Serialize)]
pub struct WorkletSetNodeParamCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "nodeName")]
    pub node_name: &'a str,
    #[serde(rename = "paramName")]
    pub param_name: &'a str,
    pub value: f64,
}

#[derive(Debug, Serialize)]
pub struct WorkletLoadSamplePcmCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "sampleName")]
    pub sample_name: &'a str,
    pub pcm: &'a [f32],
    #[serde(rename = "sampleRate")]
    pub sample_rate: f32,
    pub channels: usize,
}

#[derive(Debug, Serialize)]
pub struct WorkletPlaySampleSliceCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "sampleName")]
    pub sample_name: &'a str,
    #[serde(rename = "sliceIndex")]
    pub slice_index: u64,
    #[serde(rename = "sliceCount")]
    pub slice_count: u64,
    #[serde(rename = "startRatio")]
    pub start_ratio: f64,
    #[serde(rename = "endRatio")]
    pub end_ratio: f64,
    #[serde(rename = "durationSec")]
    pub duration_sec: f64,
    #[serde(rename = "pitchSemitones")]
    pub pitch_semitones: f64,
    #[serde(rename = "cutoffHz")]
    pub cutoff_hz: f64,
    #[serde(rename = "resonanceQ")]
    pub resonance_q: f64,
    pub velocity: f64,
    #[serde(rename = "repeatCount")]
    pub repeat_count: u64,
    #[serde(rename = "isReversed")]
    pub is_reversed: bool,
    #[serde(rename = "filterType")]
    pub filter_type: &'a str,
}

#[derive(Debug, Serialize)]
pub struct WorkletArmInputCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "trackId")]
    pub track_id: &'a str,
    pub armed: bool,
}

#[derive(Debug, Serialize)]
pub struct WorkletSetMetronomeCmd {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub enabled: bool,
    #[serde(rename = "volumeDb")]
    pub volume_db: f32,
}

#[derive(Debug, Serialize)]
pub struct WorkletSeekWarmCmd {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "targetBeat")]
    pub target_beat: f64,
    #[serde(rename = "preRollBeats")]
    pub pre_roll_beats: f64,
}

#[derive(Debug, Serialize)]
pub struct WorkletPunchInFxCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "fxSlug")]
    pub fx_slug: &'a str,
    pub active: bool,
    pub intensity: f64,
}

#[derive(Debug, Serialize)]
pub struct WorkletSectionNavCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'a str,
    #[serde(rename = "sectionName")]
    pub section_name: &'a str,
    #[serde(rename = "targetBeat")]
    pub target_beat: f64,
    #[serde(rename = "preRollBeats")]
    pub pre_roll_beats: f64,
    #[serde(rename = "morphBars")]
    pub morph_bars: f64,
    pub curve: &'a str,
}

#[derive(Debug, Serialize)]
pub struct WorkletCalibrationToneCmd {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub enabled: bool,
    #[serde(rename = "frequencyHz")]
    pub frequency_hz: f64,
    #[serde(rename = "levelDb")]
    pub level_db: f64,
}

#[derive(Debug, Serialize)]
pub struct WorkletPlayNoteCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "noteName")]
    pub note_name: &'a str,
    #[serde(rename = "durationSec")]
    pub duration_sec: f64,
    pub waveform: &'a str,
    pub velocity: f64,
}

#[derive(Debug, Serialize)]
pub struct WorkletNoteOffCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "midiNote")]
    pub midi_note: u8,
    #[serde(rename = "noteName")]
    pub note_name: &'a str,
    #[serde(rename = "instrumentId", skip_serializing_if = "Option::is_none")]
    pub instrument_id: Option<&'a str>,
}

#[derive(Debug, Serialize)]
pub struct WorkletPreviewSampleCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "sampleName")]
    pub sample_name: &'a str,
    #[serde(rename = "maxDurationSec")]
    pub max_duration_sec: f64,
}

#[derive(Debug, Serialize)]
pub struct WorkletPreviewInstrumentCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub slug: &'a str,
    pub note: &'a str,
    pub velocity: f64,
    #[serde(rename = "durationSec")]
    pub duration_sec: f64,
}

#[derive(Debug, Serialize)]
pub struct WorkletSetSessionRecordingArmedCmd {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub armed: bool,
    #[serde(rename = "currentBeat")]
    pub current_beat: f64,
}

#[derive(Debug, Serialize)]
pub struct WorkletPlayDrumCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "drumType")]
    pub drum_type: &'a str,
    pub velocity: f64,
}

#[derive(Debug, Serialize)]
pub struct WorkletStartTakeRecCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "trackId")]
    pub track_id: &'a str,
    #[serde(rename = "startBeat")]
    pub start_beat: f64,
}

#[derive(Debug, Serialize)]
pub struct WorkletStopTakeRecCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "trackId")]
    pub track_id: &'a str,
    #[serde(rename = "endBeat")]
    pub end_beat: f64,
}

#[derive(Debug, Serialize)]
pub struct WorkletAuditionConflictCmd<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "filePath")]
    pub file_path: &'a str,
    #[serde(rename = "sideIndex")]
    pub side_index: usize,
    pub source: &'a str,
}

// ============================================================================
// Worker & StudioBridgeWeb Response DTOs
// ============================================================================

#[derive(Debug, Serialize)]
pub struct ErrorStatusDto {
    pub status: &'static str,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct OkStatusDto {
    pub status: &'static str,
}

#[derive(Debug, Serialize)]
pub struct OkEventDto<'a> {
    pub status: &'static str,
    pub event: &'a serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct OkActionDto<'a> {
    pub status: &'static str,
    pub action: &'a str,
}

#[derive(Debug, Serialize)]
pub struct AuditionNoteOkDto<'a> {
    pub status: &'static str,
    pub note_name: &'a str,
    pub velocity: f64,
}

#[derive(Debug, Serialize)]
pub struct AuditionDrumOkDto<'a> {
    pub status: &'static str,
    pub drum_type: &'a str,
    pub velocity: f64,
}

#[derive(Debug, Serialize)]
pub struct AuditionSliceOkDto<'a> {
    pub status: &'static str,
    pub instrument_id: &'a str,
    pub slice_index: usize,
}

#[derive(Debug, Serialize)]
pub struct TelemetryStatusDto {
    pub status: &'static str,
    pub playhead_beat: f64,
    pub current_beat: f64,
    pub bpm: f64,
    pub is_playing: bool,
    pub is_running: bool,
}

#[derive(Debug, Serialize)]
pub struct IngestTelemetryOkDto {
    pub status: &'static str,
    pub ingested: bool,
    pub playhead_beat: f64,
    pub bpm: f64,
    pub is_playing: bool,
}

#[derive(Debug, Serialize)]
pub struct CalibrationRouteStatusDto {
    pub status: &'static str,
    pub calibration_test_tone_enabled: bool,
    pub frequency_hz: f64,
    pub level_db: f64,
    pub active_output_device: &'static str,
    pub effective_input_device: &'static str,
    pub is_bluetooth_a2dp_output: bool,
    pub transport_state: &'static str,
    pub sample_rate: u32,
    pub buffer_frames: u32,
    pub hardware_channels: u32,
}

#[derive(Debug, Serialize)]
pub struct AudioRouteStatusDto {
    pub status: &'static str,
    pub active_output_device: &'static str,
    pub effective_input_device: &'static str,
    pub is_bluetooth_a2dp_output: bool,
    pub transport_state: &'static str,
    pub sample_rate: u32,
    pub buffer_frames: u32,
    pub hardware_channels: u32,
    pub status_banner: Option<&'static str>,
    pub video_subsystem_enabled: bool,
    pub video_dispatch_count: u64,
}

#[derive(Debug, Serialize)]
pub struct AgentErrorReplyDto<'a> {
    pub status: &'static str,
    pub is_error: bool,
    pub agent_status: &'static str,
    pub mode: &'a str,
    pub revision: u64,
    pub error: &'a str,
    pub message: &'a str,
    pub reply: &'a str,
}

#[derive(Debug, Serialize)]
pub struct VideoStageFrameDto<'a> {
    pub status: &'static str,
    pub width: u32,
    pub height: u32,
    pub rgba_bytes: Vec<u8>,
    pub bmp_bytes: Vec<u8>,
    pub frame_index: u64,
    pub preset: &'a str,
}

#[derive(Debug, Serialize)]
pub struct VideoExportedDto<'a> {
    pub status: &'static str,
    pub video_bytes: Vec<u8>,
    pub format: &'a str,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub frame_count: usize,
    pub duration_seconds: f64,
    #[serde(
        rename = "__binary_export_slots",
        skip_serializing_if = "Option::is_none"
    )]
    pub binary_export_slots: Option<crate::export_slots::BinaryExportSlotsDto>,
}

#[derive(Debug, Serialize)]
pub struct OfflineAudioRenderedDto {
    pub status: &'static str,
    pub wav_bytes: Vec<u8>,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub sample_rate: u32,
    pub bit_depth: u16,
    pub duration_seconds: f64,
    pub track_id: Option<String>,
    #[serde(
        rename = "__binary_export_slots",
        skip_serializing_if = "Option::is_none"
    )]
    pub binary_export_slots: Option<crate::export_slots::BinaryExportSlotsDto>,
}

#[derive(Debug, Serialize)]
pub struct WaveformPyramidReadyDto<P> {
    pub status: &'static str,
    pub track_id: String,
    pub sha256_hex: String,
    pub sample_rate: f32,
    pub total_frames: usize,
    pub pyramid: P,
}

#[derive(Debug, Serialize)]
pub struct TonaBundleExportedDto {
    pub status: &'static str,
    pub bundle_bytes: Vec<u8>,
    pub toc_entry_count: usize,
    #[serde(
        rename = "__binary_export_slots",
        skip_serializing_if = "Option::is_none"
    )]
    pub binary_export_slots: Option<crate::export_slots::BinaryExportSlotsDto>,
}

#[derive(Debug, Serialize)]
pub struct ProjectTreeZipExportedDto {
    pub status: &'static str,
    pub zip_bytes: Vec<u8>,
    pub entry_names: Vec<String>,
    pub root_dir_name: String,
    pub track_count: usize,
    pub sample_count: usize,
    #[serde(
        rename = "__binary_export_slots",
        skip_serializing_if = "Option::is_none"
    )]
    pub binary_export_slots: Option<crate::export_slots::BinaryExportSlotsDto>,
}

#[derive(Debug, Serialize)]
pub struct ProjectTreeSnapshotReadyDto {
    pub status: &'static str,
    pub root_dir_name: String,
    pub main_source: String,
    pub track_files: alloc::collections::BTreeMap<String, String>,
    pub manifest_json: String,
    pub sample_paths: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct AbletonAlsExportedDto {
    pub status: &'static str,
    pub als_xml: String,
    pub als_bytes: Vec<u8>,
    pub track_count: usize,
    pub bpm: f64,
}

#[derive(Debug, Serialize)]
pub struct MidiSmfExportedDto {
    pub status: &'static str,
    pub midi_bytes: Vec<u8>,
    pub track_count: usize,
    pub bpm: f64,
}

#[derive(Debug, Serialize)]
pub struct ModuleCatalogDto<'a, M, P, L> {
    pub status: &'static str,
    pub modules: M,
    pub scales: &'a [&'static str],
    pub presets: P,
    pub library: L,
}

#[derive(Debug, Serialize)]
pub struct TouchCompletionsDto<C> {
    pub status: &'static str,
    pub completions: C,
}

#[derive(Debug, Serialize)]
pub struct WorkspaceLensUpdatedDto<L> {
    pub status: &'static str,
    pub lens: L,
    pub code: String,
    pub source: String,
    pub master_source: String,
    pub track_sources: serde_json::Map<String, serde_json::Value>,
    pub workspace_files: BTreeMap<String, String>,
    pub workspace_rev: u64,
    pub changed_files: Vec<String>,
    pub changed_slices: Vec<String>,
    pub revision: u64,
}

#[derive(Debug, Serialize)]
pub struct WorkspaceFileFocusedDto<'a> {
    pub status: &'static str,
    pub relative_path: &'a str,
    pub track_file: &'a str,
    pub content: String,
    pub stem_source: String,
    pub master_source: String,
    pub track_sources: serde_json::Map<String, serde_json::Value>,
    pub workspace_files: BTreeMap<String, String>,
    pub workspace_rev: u64,
    pub changed_files: [&'a str; 1],
    pub changed_slices: [&'static str; 1],
    pub revision: u64,
}

#[derive(Debug, Serialize)]
pub struct CollabJoinedDto<'a> {
    pub status: &'static str,
    pub session_hash: &'a str,
}

#[derive(Debug, Serialize)]
pub struct ProjectSavedDto {
    pub status: &'static str,
    pub success: bool,
    pub code: String,
    pub revision: u64,
}

#[derive(Debug, Serialize)]
pub struct PreviewStyleMutationDto {
    pub status: &'static str,
    pub code: String,
    pub source: String,
    pub revision: u64,
}

#[derive(Debug, Serialize)]
pub struct BounceInPlaceEventDto<'a> {
    pub event_kind: &'static str,
    pub track_id: Option<&'a str>,
    pub start_beat: Option<f64>,
    pub duration_beats: Option<f32>,
}

#[derive(Debug, Serialize)]
pub struct ServerEnvelopeFallbackInnerDto {
    pub client_seq: ClientSeq,
    pub code: u32,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct ServerEnvelopeFallbackRejectDto {
    pub reject: ServerEnvelopeFallbackInnerDto,
}

#[derive(Debug, Serialize)]
pub struct WorkerServerEnvelopeResponseDto {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub envelope: serde_json::Value,
    #[serde(rename = "requestId", skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WorkerBridgeResponseDto {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub response: serde_json::Value,
    #[serde(rename = "requestId", skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WorkerStateSnapshotResponseDto {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    #[serde(rename = "stateJson")]
    pub state_json: String,
    #[serde(rename = "requestId", skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WorkerSaveCompleteResponseDto {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub success: bool,
    #[serde(rename = "requestId", skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DocumentStudioMetadataDto<C> {
    pub arrangement_clips: C,
    pub workspace_track_files: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct DocumentStudioStateDto<'a, D, C> {
    pub source: &'a str,
    pub revision: u64,
    pub diagnostics: &'a [D],
    pub workspace_files: &'a BTreeMap<String, String>,
    pub workspace_rev: u64,
    pub changed_files: &'a [String],
    pub changed_slices: &'a [String],
    pub metadata: DocumentStudioMetadataDto<C>,
    #[serde(flatten)]
    pub jj_fields: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub struct DocumentUpdatedResponseDto<'a, L, D, T> {
    pub status: &'static str,
    pub code: &'a str,
    pub source: &'a str,
    pub revision: u64,
    pub lens: L,
    pub diagnostics: Vec<D>,
    pub track_sources: serde_json::Map<String, serde_json::Value>,
    pub workspace_files: BTreeMap<String, String>,
    pub workspace_rev: u64,
    pub changed_files: Vec<String>,
    pub changed_slices: Vec<String>,
    pub studio_state: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<&'a T>,
}

#[derive(Debug, Serialize)]
pub struct JjSnapshotEntryDto<'a> {
    pub bookmark_name: &'a str,
    pub change_id: &'a str,
    pub commit_id: &'a str,
    pub description: &'a str,
    pub timestamp_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct JjHistoryEntryDto<'a> {
    pub change_id: &'a str,
    pub commit_id: &'a str,
    pub description: &'a str,
    pub timestamp_ms: u64,
    pub bookmarks: &'a [String],
    pub is_working_copy: bool,
}

#[derive(Debug, Serialize)]
pub struct JjActiveConflictDto<'a> {
    pub conflict_id: &'a str,
    pub file_path: &'a str,
    pub base: &'a str,
    pub sides: &'a [String],
}

#[derive(Debug, Serialize)]
pub struct JjMusicalConflictDto<'a> {
    pub conflict_id: &'a str,
    pub file_path: &'a str,
    pub base_source: &'a str,
    pub side_a_source: &'a str,
    pub side_b_source: &'a str,
    pub sides: &'a [String],
}
