//! Strongly-typed payload structs for `StudioDomainEvent` variants.

use serde::{Deserialize, Serialize};

use super::TouchAutomationPointInput;
use crate::{
    ffi_studio_events::ffi_studio_events_ext::{
        default_1_f64, default_1_u32, default_4_u8, default_05_f64, default_16_usize,
        default_035_f64, default_100_u32, default_5200_f64,
    },
    ffi_studio_state::UserMacroMappingInput,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateClipPropertiesEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub clip_id: String,
    #[serde(default, alias = "label")]
    pub clip_label: Option<String>,
    #[serde(default)]
    pub start_beat: Option<f64>,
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
    #[serde(default, alias = "color", alias = "color_hex")]
    pub color_tag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTrackRoleLockEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub role: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetProjectSwingEventPayload {
    #[serde(default, alias = "swing", alias = "value")]
    pub swing_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetMasterLimiterEventPayload {
    #[serde(default, alias = "ceiling", alias = "value")]
    pub ceiling_db: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetSamplerBoundsEventPayload {
    #[serde(default)]
    pub instrument_id: String,
    #[serde(default)]
    pub loop_start: f64,
    #[serde(default)]
    pub loop_end: f64,
    #[serde(default)]
    pub fade_in: f64,
    #[serde(default)]
    pub fade_out: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetVideoShaderParamEventPayload {
    #[serde(default)]
    pub var_name: Option<String>,
    #[serde(default)]
    pub scene: Option<String>,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub param_name: Option<String>,
    #[serde(default, alias = "index")]
    pub param_index: usize,
    #[serde(default)]
    pub value: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTrackAdsrEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub attack_ms: u32,
    #[serde(default)]
    pub decay_ms: u32,
    #[serde(default)]
    pub sustain: f64,
    #[serde(default)]
    pub release_ms: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTrackEqLowShelfEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub freq_hz: f64,
    #[serde(default)]
    pub gain_db: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTrackFilterCutoffResonanceEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub cutoff_hz: f64,
    #[serde(default)]
    pub resonance: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTrackWavetable2DEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub morph: f64,
    #[serde(default)]
    pub drive: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTrackDriveEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub drive: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTrackReverb2DEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub mix: f64,
    #[serde(default)]
    pub decay_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTrackSampleReverseEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub reversed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTrackMacroRackModeEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitTouchAutomationEnvelopeEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub param_name: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub points: Vec<TouchAutomationPointInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetPianoRollStepLockEventPayload {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default)]
    pub step_index: usize,
    #[serde(default)]
    pub param_name: String,
    #[serde(default)]
    pub value: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliceSampleToDrumPatternEventPayload {
    #[serde(default)]
    pub sample_var: String,
    #[serde(default)]
    pub slice_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitXyMorphPadEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default = "default_100_u32")]
    pub return_ms: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateVideoOutStageEventPayload {
    #[serde(default)]
    pub var_name: String,
    #[serde(default)]
    pub scene: String,
    #[serde(default)]
    pub spectrum_mode: String,
    #[serde(default)]
    pub scope_mode: String,
    #[serde(default)]
    pub color_theme: String,
    #[serde(default)]
    pub mirror_mode: String,
    #[serde(default)]
    pub bloom: Option<f64>,
    #[serde(default)]
    pub strobe: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureRetroactiveMidiEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub notes: Vec<(String, f64)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpawnSampleChopEventPayload {
    #[serde(default, alias = "var_name")]
    pub instrument_id: String,
    #[serde(default, alias = "sample_path")]
    pub file_name: String,
    #[serde(default = "default_16_usize")]
    pub slice_count: usize,
    #[serde(default)]
    pub start_ratio: f64,
    #[serde(default = "default_1_f64")]
    pub end_ratio: f64,
    #[serde(default)]
    pub pitch_semitones: f64,
    #[serde(default = "default_5200_f64")]
    pub cutoff_hz: f64,
    #[serde(default = "default_035_f64", alias = "resonance")]
    pub resonance_q: f64,
    #[serde(default)]
    pub filter_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplaceSampleChopStepsEventPayload {
    #[serde(default)]
    pub instrument_id: String,
    #[serde(default)]
    pub step_tokens: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateSampleChopParamsEventPayload {
    #[serde(default)]
    pub instrument_id: String,
    #[serde(default)]
    pub sample_path: String,
    #[serde(default = "default_16_usize")]
    pub slice_count: usize,
    #[serde(default)]
    pub start_ratio: f64,
    #[serde(default = "default_1_f64")]
    pub end_ratio: f64,
    #[serde(default)]
    pub pitch_semitones: f64,
    #[serde(default = "default_5200_f64")]
    pub cutoff_hz: f64,
    #[serde(default = "default_035_f64", alias = "resonance")]
    pub resonance_q: f64,
    #[serde(default)]
    pub filter_mode: String,
    #[serde(default)]
    pub fade_in_ratio: f64,
    #[serde(default)]
    pub fade_out_ratio: f64,
    #[serde(default)]
    pub has_fade_bounds: bool,
    #[serde(default)]
    pub step_tokens: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyCompletionItemEventPayload {
    #[serde(default)]
    pub cursor_byte: usize,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub relative_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteTrackToBusEventPayload {
    #[serde(default, alias = "instrument_id", alias = "target_id")]
    pub track_id: String,
    #[serde(default, alias = "bus", alias = "output_bus")]
    pub new_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTrackStereoWidthEventPayload {
    #[serde(default, alias = "instrument_id", alias = "target_id")]
    pub track_id: String,
    #[serde(default = "default_1_f64", alias = "new_value")]
    pub width: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTrackPhaseInvertEventPayload {
    #[serde(default, alias = "instrument_id", alias = "target_id")]
    pub track_id: String,
    #[serde(default)]
    pub inverted: Option<bool>,
    #[serde(default)]
    pub new_value: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTrackSendPreFaderEventPayload {
    #[serde(default, alias = "instrument_id")]
    pub track_id: String,
    #[serde(default, alias = "target_id")]
    pub send_bus: String,
    #[serde(default)]
    pub pre_fader: Option<bool>,
    #[serde(default)]
    pub new_value: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveUserDevicePresetEventPayload {
    #[serde(default, alias = "preset", alias = "new_name")]
    pub name: String,
    #[serde(default, alias = "module_type", alias = "effect_module")]
    pub device_type: String,
    #[serde(default, alias = "args_code")]
    pub args: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteUserDevicePresetEventPayload {
    #[serde(default, alias = "preset", alias = "new_name")]
    pub name: String,
    #[serde(default, alias = "module_type", alias = "effect_module")]
    pub device_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveUserSongPresetEventPayload {
    #[serde(default)]
    pub id: String,
    #[serde(default, alias = "preset", alias = "title", alias = "new_name")]
    pub name: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub description: String,
    #[serde(default, alias = "source")]
    pub code: String,
    #[serde(default)]
    pub workspace_files: alloc::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteUserSongPresetEventPayload {
    #[serde(default)]
    pub id: String,
    #[serde(default, alias = "preset", alias = "title")]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertUserMacroEventPayload {
    #[serde(default, alias = "var_name")]
    pub name: String,
    #[serde(default = "default_05_f64", alias = "new_value")]
    pub value: f64,
    #[serde(default)]
    pub mappings: Vec<UserMacroMappingInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenameUserMacroEventPayload {
    #[serde(default, alias = "var_name", alias = "name")]
    pub old_name: String,
    #[serde(default)]
    pub new_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoveUserMacroEventPayload {
    #[serde(default, alias = "var_name")]
    pub name: String,
}

const fn default_pin_fx_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwapTrackInstrumentEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default, alias = "module_type", alias = "instrument")]
    pub instrument_expr: String,
    #[serde(default = "default_pin_fx_true")]
    pub pin_fx: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupTracksIntoFolderBusEventPayload {
    #[serde(default)]
    pub bus_name: String,
    #[serde(default)]
    pub child_tracks: Vec<String>,
    #[serde(default)]
    pub track_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UngroupFolderBusEventPayload {
    #[serde(default)]
    pub bus_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RemoveTrackFromFolderBusEventPayload {
    #[serde(default)]
    pub track_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SetTracksColorEventPayload {
    #[serde(default)]
    pub track_ids: Vec<String>,
    #[serde(default, alias = "color")]
    pub color_hex: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeleteTracksEventPayload {
    #[serde(default)]
    pub track_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateSectionVariationEventPayload {
    #[serde(default)]
    pub section_idx: Option<usize>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub new_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FreezeTrackEventPayload {
    #[serde(default)]
    pub track_id: String,
    #[serde(default, alias = "wav_path")]
    pub freeze_wav_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnfreezeTrackEventPayload {
    #[serde(default)]
    pub track_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertMeterChangeEventPayload {
    #[serde(default = "default_1_u32")]
    pub bar: u32,
    #[serde(default = "default_4_u8")]
    pub numerator: u8,
    #[serde(default = "default_4_u8")]
    pub denominator: u8,
    #[serde(default, alias = "meter")]
    pub time_signature: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteMeterChangeEventPayload {
    #[serde(default = "default_1_u32")]
    pub bar: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum StringOrUnsigned {
    Str(String),
    Unsigned(u64),
    Signed(i64),
}

fn deserialize_opt_string_or_int<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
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

fn deserialize_opt_u32_or_str<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: Option<StringOrUnsigned> = Option::deserialize(deserializer)?;
    Ok(raw.and_then(|v| match v {
        StringOrUnsigned::Unsigned(n) => u32::try_from(n).map_or_else(
            |err| {
                tracing::debug!("deserialize_opt_u32_or_str u64 overflow: {err}");
                None
            },
            Some,
        ),
        StringOrUnsigned::Signed(n) => u32::try_from(n).map_or_else(
            |err| {
                tracing::debug!("deserialize_opt_u32_or_str i64 overflow: {err}");
                None
            },
            Some,
        ),
        StringOrUnsigned::Str(s) => s.trim().parse::<u32>().map_or_else(
            |err| {
                tracing::debug!("deserialize_opt_u32_or_str non-u32 string '{s}': {err}");
                None
            },
            Some,
        ),
    }))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyDevicePresetEventPayload {
    #[serde(default)]
    pub track_name: Option<String>,
    #[serde(default)]
    pub instrument_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_or_int")]
    pub track_id: Option<String>,
    #[serde(default)]
    pub slot_index: usize,
    #[serde(default)]
    pub device_type: Option<String>,
    #[serde(default)]
    pub module_type: Option<String>,
    #[serde(default)]
    pub effect_module: Option<String>,
    #[serde(default)]
    pub preset_args: Option<String>,
    #[serde(default)]
    pub args: Option<String>,
    #[serde(default)]
    pub args_code: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToggleDeviceBypassEventPayload {
    #[serde(default, deserialize_with = "deserialize_opt_string_or_int")]
    pub track_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_u32_or_str")]
    pub device_id: Option<u32>,
    #[serde(default)]
    pub track_name: Option<String>,
    #[serde(default)]
    pub instrument_id: Option<String>,
    #[serde(default)]
    pub slot_index: Option<usize>,
    #[serde(default)]
    pub effect_id: Option<String>,
    #[serde(default)]
    pub bypassed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpsertAutomationPointEventPayload {
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub clip_id: Option<String>,
    #[serde(default)]
    pub point_index: Option<usize>,
    #[serde(default)]
    pub segment_index: Option<usize>,
    #[serde(default)]
    pub bar: Option<f64>,
    #[serde(default)]
    pub beat: Option<f64>,
    #[serde(default)]
    pub position: Option<f64>,
    #[serde(default)]
    pub beat_offset: Option<f64>,
    #[serde(default)]
    pub clip_start_beat: Option<f64>,
    #[serde(default)]
    pub clip_duration_beats: Option<f64>,
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub normalized_value: Option<f64>,
    #[serde(default)]
    pub curve_to_next: Option<String>,
    #[serde(default)]
    pub curve_type: Option<String>,
    #[serde(default)]
    pub curve: Option<String>,
    #[serde(default)]
    pub curve_only: bool,
}
