//! Strongly-typed DTOs for `M39.5` / `M40.3` user device presets, user macro mappings,
//! per-clip warp markers, and adjacent-clip crossfade events.

use serde::{Deserialize, Serialize};

/// Persisted user device preset stored in `<storage_dir>/user_device_presets.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedUserDevicePreset {
    pub name: String,
    pub device_type: String,
    pub args: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub description: String,
}

/// Persisted user song/template preset stored in `<storage_dir>/user_song_presets.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistedUserSongPreset {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default = "default_song_preset_bpm")]
    pub bpm: f64,
    #[serde(default)]
    pub description: String,
    pub code: String,
    #[serde(
        default,
        skip_serializing_if = "alloc::collections::BTreeMap::is_empty"
    )]
    pub workspace_files: alloc::collections::BTreeMap<String, String>,
}

const fn default_song_preset_bpm() -> f64 {
    120.0
}

/// Single target range binding inside a user `macro <name> = <val> { ... }` event payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserMacroMappingInput {
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub min: String,
    #[serde(default)]
    pub max: String,
}

/// Single warp anchor wire item in `add_warp_marker` / `move_warp_marker` / `remove_warp_marker` (`M40.3`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WarpMarkerWireItemInput {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub sample_frame: Option<i64>,
    #[serde(default)]
    pub source_beat: Option<f64>,
    #[serde(default, alias = "target_beat")]
    pub beat: f64,
}

/// Payload for `add_warp_marker`, `move_warp_marker`, and `remove_warp_marker` (`M40.3`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ClipWarpMarkerMutationInput {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub clip_id: String,
    #[serde(default)]
    pub clip_start_beat: Option<f64>,
    #[serde(default)]
    pub clip_duration_beats: Option<f64>,
    #[serde(default)]
    pub marker_id: String,
    #[serde(default)]
    pub beat: f64,
    #[serde(default)]
    pub warp_mode: Option<String>,
    #[serde(default)]
    pub warp_markers: Vec<WarpMarkerWireItemInput>,
}

/// Payload for `set_clip_crossfade` (`M40.3`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SetClipCrossfadeInput {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub outgoing_clip_id: String,
    #[serde(default)]
    pub outgoing_start_beat: Option<f64>,
    #[serde(default)]
    pub outgoing_fade_in_beats: f64,
    #[serde(default)]
    pub incoming_clip_id: String,
    #[serde(default)]
    pub incoming_start_beat: Option<f64>,
    #[serde(default)]
    pub incoming_fade_out_beats: f64,
    #[serde(default)]
    pub crossfade_beats: f64,
    #[serde(default)]
    pub curve: Option<String>,
}
