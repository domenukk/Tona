//! Strongly-typed `#[derive(Deserialize)]` payload structs for `dispatch_studio_event` JSON objects.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, de::DeserializeOwned};

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(super) enum StringOrScalar {
    Str(String),
    Int(i64),
    Uint(u64),
    Float(f64),
    Bool(bool),
}

impl StringOrScalar {
    pub(super) fn into_string(self) -> String {
        match self {
            Self::Str(s) => s,
            Self::Int(v) => v.to_string(),
            Self::Uint(v) => v.to_string(),
            Self::Float(v) => v.to_string(),
            Self::Bool(v) => v.to_string(),
        }
    }
}

pub(super) fn parse_event_payload<T: DeserializeOwned + Default>(
    ev: &serde_json::Value,
    context: &str,
) -> T {
    match serde_json::from_value::<T>(ev.clone()) {
        Ok(parsed) => parsed,
        Err(err) => {
            tracing::debug!("parse_event_payload fallback for '{context}': {err}");
            T::default()
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct EventKindHeader {
    #[serde(default)]
    pub event_kind: Option<String>,
    #[serde(default, rename = "type")]
    pub event_type: Option<String>,
}

impl EventKindHeader {
    pub(super) fn kind(&self) -> &str {
        self.event_kind
            .as_deref()
            .or(self.event_type.as_deref())
            .unwrap_or("")
    }
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct AuditionSampleSliceEvent {
    #[serde(default)]
    pub sample_name: Option<String>,
    #[serde(default)]
    pub sample_path: Option<String>,
    #[serde(default)]
    pub instrument_id: Option<String>,
    #[serde(default)]
    pub slice_index: Option<u64>,
    #[serde(default)]
    pub slice_count: Option<u64>,
    #[serde(default)]
    pub start_ratio: Option<f64>,
    #[serde(default)]
    pub end_ratio: Option<f64>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    #[serde(default)]
    pub pitch_semitones: Option<f64>,
    #[serde(default)]
    pub cutoff_hz: Option<f64>,
    #[serde(default)]
    pub resonance_q: Option<f64>,
    #[serde(default)]
    pub velocity: Option<f64>,
    #[serde(default)]
    pub repeat_count: Option<u64>,
    #[serde(default)]
    pub is_reversed: Option<bool>,
    #[serde(default)]
    pub filter_type: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct SetBpmEvent {
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub value: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct TimeSignatureEvent {
    #[serde(default)]
    pub numerator: Option<u64>,
    #[serde(default)]
    pub denominator: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct QuantizedLaunchEvent {
    #[serde(default)]
    pub quantization: Option<String>,
    #[serde(default)]
    pub quantize: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub grid: Option<String>,
}

impl QuantizedLaunchEvent {
    pub(super) fn resolved_quantization(&self) -> Option<&str> {
        self.quantization
            .as_deref()
            .or(self.quantize.as_deref())
            .or(self.value.as_deref())
            .or(self.grid.as_deref())
    }
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct LoopRegionEvent {
    #[serde(default)]
    pub start_beats: Option<f64>,
    #[serde(default)]
    pub start: Option<f64>,
    #[serde(default)]
    pub start_bar: Option<f64>,
    #[serde(default)]
    pub end_beats: Option<f64>,
    #[serde(default)]
    pub end: Option<f64>,
    #[serde(default)]
    pub end_bar: Option<f64>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub loop_enabled: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct ScaleEvent {
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub scale: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct SidechainEvent {
    #[serde(default)]
    pub target_track: Option<String>,
    #[serde(default)]
    pub target_device: Option<String>,
    #[serde(default)]
    pub source_track: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct TrackArmEvent {
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub armed: Option<bool>,
    #[serde(default)]
    pub arm: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct MetronomeEvent {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub active: Option<bool>,
    #[serde(default)]
    pub volume_db: Option<f64>,
    #[serde(default)]
    pub gain_db: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct ProjectSwingEvent {
    #[serde(default)]
    pub swing_pct: Option<f64>,
    #[serde(default)]
    pub swing: Option<f64>,
    #[serde(default)]
    pub value: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct TrackMixEvent {
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub send_index: Option<u64>,
    #[serde(default)]
    pub send_target: Option<String>,
    #[serde(default)]
    pub volume_db: Option<f64>,
    #[serde(default)]
    pub level_db: Option<f64>,
    #[serde(default)]
    pub gain_db: Option<f64>,
    #[serde(default)]
    pub volume: Option<f64>,
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub pan: Option<f64>,
    #[serde(default)]
    pub muted: Option<bool>,
    #[serde(default)]
    pub color_hex: Option<String>,
    #[serde(default)]
    pub color_tag: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub send_a_db: Option<f64>,
    #[serde(default)]
    pub send_reverb: Option<f64>,
    #[serde(default)]
    pub send_b_db: Option<f64>,
    #[serde(default)]
    pub send_delay: Option<f64>,
    #[serde(default)]
    pub send_db: Option<f64>,
    #[serde(default)]
    pub soloed: Option<bool>,
    #[serde(default)]
    pub solo: Option<bool>,
    #[serde(default)]
    pub armed: Option<bool>,
    #[serde(default)]
    pub arm: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct AutomationPointEvent {
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub bar: Option<f64>,
    #[serde(default)]
    pub position: Option<f64>,
    #[serde(default)]
    pub beat: Option<f64>,
    #[serde(default)]
    pub beat_offset: Option<f64>,
    #[serde(default)]
    pub normalized_value: Option<f64>,
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub curve_to_next: Option<String>,
    #[serde(default)]
    pub curve_type: Option<String>,
    #[serde(default)]
    pub curve: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct TempoNodeEvent {
    #[serde(default)]
    pub bar: Option<f64>,
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub curve_to_next: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct ClipSelectionItemPayload {
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub clip_id: String,
    #[serde(default)]
    pub target_track_id: Option<String>,
    #[serde(default)]
    pub target_beat: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct ClipSelectionEvent {
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub target_track_id: Option<String>,
    #[serde(default)]
    pub clip_id: Option<String>,
    #[serde(default)]
    pub clip_ids: Option<Vec<StringOrScalar>>,
    #[serde(default)]
    pub items: Option<Vec<ClipSelectionItemPayload>>,
    #[serde(default)]
    pub start_beat: Option<f64>,
    #[serde(default)]
    pub end_beat: Option<f64>,
    #[serde(default)]
    pub duration_beats: Option<f64>,
    #[serde(default)]
    pub target_beat: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct ClipMutationEvent {
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub target_track_id: Option<String>,
    #[serde(default)]
    pub clip_id: Option<String>,
    #[serde(default)]
    pub split_bar: Option<f64>,
    #[serde(default)]
    pub playhead: Option<f64>,
    #[serde(default)]
    pub playhead_beat: Option<f64>,
    #[serde(default, alias = "paste_bar")]
    pub new_start_bar: Option<f64>,
    #[serde(default)]
    pub new_length_bars: Option<f64>,
    #[serde(default)]
    pub new_slip_offset_beats: Option<f64>,
    #[serde(default)]
    pub fade_in_beats: Option<f64>,
    #[serde(default)]
    pub fade_out_beats: Option<f64>,
    #[serde(default)]
    pub gain_db: Option<f64>,
    #[serde(default)]
    pub muted: Option<bool>,
    #[serde(default)]
    pub new_name: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub color_hex: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub color_tag: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct ClipPropertiesEvent {
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub clip_id: Option<String>,
    #[serde(default)]
    pub gain_db: Option<f64>,
    #[serde(default)]
    pub fade_in_beats: Option<f64>,
    #[serde(default)]
    pub fade_out_beats: Option<f64>,
    #[serde(default)]
    pub fade_curve: Option<String>,
    #[serde(default)]
    pub fade_in_curve: Option<String>,
    #[serde(default)]
    pub fade_out_curve: Option<String>,
    #[serde(default)]
    pub loop_enabled: Option<bool>,
    #[serde(default)]
    pub loop_length_beats: Option<f64>,
    #[serde(default)]
    pub warp_enabled: Option<bool>,
    #[serde(default)]
    pub source_bpm: Option<f64>,
    #[serde(default)]
    pub start_beat: Option<f64>,
    #[serde(default)]
    pub clip_label: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub color_tag: Option<String>,
    #[serde(default)]
    pub color_hex: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct MarkerEvent {
    #[serde(default)]
    pub position_beats: Option<f64>,
    #[serde(default)]
    pub beat: Option<f64>,
    #[serde(default)]
    pub position: Option<f64>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub old_position_beats: Option<f64>,
    #[serde(default)]
    pub old_label: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct SectionManageEvent {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub section_name: Option<String>,
    #[serde(default)]
    pub old_name: Option<String>,
    #[serde(default)]
    pub new_name: Option<String>,
    #[serde(default, alias = "section_index")]
    pub section_idx: Option<usize>,
    #[serde(default, alias = "new_length_bars")]
    pub length_bars: Option<f64>,
    #[serde(default, alias = "new_duration_beats")]
    pub duration_beats: Option<f64>,
    #[serde(default, alias = "from_index")]
    pub from_idx: Option<usize>,
    #[serde(default, alias = "to_index")]
    pub to_idx: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct WorkspaceFileEditEvent {
    #[serde(default)]
    pub relative_path: Option<String>,
    #[serde(default)]
    pub track_file: Option<String>,
    #[serde(default)]
    pub start_byte: Option<u64>,
    #[serde(default)]
    pub end_byte: Option<u64>,
    #[serde(default)]
    pub replacement_text: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub stem_source: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct CommitAgentMutationEvent {
    #[serde(default)]
    pub mutated_source: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub new_source: Option<String>,
    #[serde(default)]
    pub proposed_code: Option<String>,
    #[serde(default)]
    pub humanize_pct: Option<f64>,
    #[serde(default)]
    pub humanize: Option<f64>,
    #[serde(default)]
    pub harmonic_tension_pct: Option<f64>,
    #[serde(default)]
    pub harmonic_tension: Option<f64>,
    #[serde(default)]
    pub strum_ms: Option<f64>,
    #[serde(default)]
    pub euclidean_density: Option<u64>,
    #[serde(default)]
    pub syncopation_pct: Option<f64>,
    #[serde(default)]
    pub syncopation: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct SpawnTrackFileEvent {
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub track_name: Option<String>,
    #[serde(default)]
    pub initial_source: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct BounceInPlaceEvent {
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub start_beat: Option<f64>,
    #[serde(default)]
    pub duration_beats: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct TrackManageEvent {
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub new_name: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct BatchClipMutationItem {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub clip_id: String,
    #[serde(default)]
    pub target_track_id: Option<String>,
    #[serde(default)]
    pub new_start_bar: Option<f64>,
    #[serde(default)]
    pub new_length_bars: Option<f64>,
    #[serde(default)]
    pub split_bar: Option<f64>,
    #[serde(default)]
    pub muted: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct BatchClipMutationsEvent {
    #[serde(default)]
    pub mutations: Vec<BatchClipMutationItem>,
}
