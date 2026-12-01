//! Strongly-typed serde payload structs for `M39.7` Live Session / Master Punch-In FX
//! and `M39.8` Polyphonic Piano Roll / Multi-Bar Drum Matrix / `DrumRack` domain events.

use serde::{Deserialize, Serialize};

use crate::lens::piano_roll::{
    ExpressionCurvePoint, PianoRollNoteEdit, PolyphonicNoteDelete, PolyphonicNoteInsert,
    PolyphonicNoteMove, PolyphonicNoteResize, RecordedMidiNote, StrumDirection,
};

/// Single captured live session clip/scene span submitted on `commit_session_recording` (`M39.7`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionRecordingSpanInput {
    #[serde(default, alias = "track_id")]
    pub track_name: String,
    #[serde(default)]
    pub section_name: String,
    #[serde(default)]
    pub start_beat: f64,
    #[serde(default = "default_4_f64")]
    pub duration_beats: f64,
}

/// Payload for `commit_session_recording` (`M39.7`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CommitSessionRecordingInput {
    #[serde(default)]
    pub spans: Vec<SessionRecordingSpanInput>,
}

/// Payload for `bake_punch_in_fx_at_beat` (`M39.7`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BakePunchInFxAtBeatInput {
    #[serde(default, alias = "fx")]
    pub fx_slug: String,
    #[serde(default, alias = "beat")]
    pub live_beat: Option<f64>,
    #[serde(default = "default_2_f64", alias = "dur_beats")]
    pub duration_beats: f64,
    #[serde(default = "default_085_f32")]
    pub intensity: f32,
}

/// Payload for `launch_clip_slot` (`M39.7`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchClipSlotInput {
    #[serde(default)]
    pub track_id: String,
    #[serde(default, alias = "scene_index")]
    pub slot_index: usize,
    #[serde(default)]
    pub section_name: Option<String>,
    #[serde(default)]
    pub now: bool,
}

/// Payload for `launch_scene` (`M39.7`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchSceneInput {
    #[serde(default)]
    pub scene_index: usize,
    #[serde(default)]
    pub section_name: Option<String>,
    #[serde(default)]
    pub now: bool,
}

/// Payload for `stop_clip_track` (`M39.7`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopClipTrackInput {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub now: bool,
}

/// Payload for `morph_to_section` (`M39.7`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MorphToSectionInput {
    #[serde(default, alias = "section")]
    pub section_name: String,
    #[serde(default = "default_4_f64", alias = "bars")]
    pub morph_bars: f64,
    #[serde(default)]
    pub quantized_beats: Option<f64>,
}

/// Payload for `back_to_arrangement` / `return_to_arrangement` (`M39.7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackToArrangementInput {
    #[serde(default = "default_true")]
    pub now: bool,
}

/// Payload for `set_punch_in_pad` (`M39.7`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetPunchInPadInput {
    #[serde(default, alias = "fx", alias = "pad_id")]
    pub fx_slug: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default = "default_085_f32")]
    pub intensity: f32,
}

/// Payload for `upsert_polyphonic_note` (`M39.8`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpsertPolyphonicNoteInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default)]
    pub step_index: usize,
    #[serde(default)]
    pub note_name: String,
    #[serde(default)]
    pub velocity: Option<f32>,
    #[serde(default)]
    pub duration_steps: Option<f32>,
    #[serde(default)]
    pub ratchet: Option<u8>,
    #[serde(default)]
    pub nudge_beats: Option<f32>,
    #[serde(default)]
    pub param_locks: Option<String>,
}

/// Payload for `update_polyphonic_note_fields` (`M39.8`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UpdatePolyphonicNoteFieldsInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default)]
    pub step_index: usize,
    #[serde(default)]
    pub pitch_midi: u8,
    #[serde(default)]
    pub velocity: Option<f32>,
    #[serde(default)]
    pub duration_steps: Option<f32>,
    #[serde(default)]
    pub ratchet: Option<u8>,
    #[serde(default)]
    pub nudge_beats: Option<f32>,
}

/// Payload for `remove_polyphonic_note` (`M39.8`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovePolyphonicNoteInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default)]
    pub step_index: usize,
    #[serde(default)]
    pub pitch_midi: u8,
}

/// Payload for `sync_polyphonic_step` (`M39.8`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncPolyphonicStepInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default)]
    pub step_index: usize,
    #[serde(default)]
    pub notes: Vec<PianoRollNoteEdit>,
    #[serde(default = "default_1_f32")]
    pub probability: f32,
}

/// Payload for `set_melodic_grid_division` (`M39.8`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetMelodicGridDivisionInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default)]
    pub grid: String,
}

/// Payload for `set_step_micro_timing_nudge` (`M39.8`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SetStepMicroTimingNudgeInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default)]
    pub step_index: usize,
    #[serde(default)]
    pub pitch_midi: Option<u8>,
    #[serde(default)]
    pub nudge_beats: f32,
}

/// Payload for `set_step_melodic_ratchet` (`M39.8`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetStepMelodicRatchetInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default)]
    pub step_index: usize,
    #[serde(default)]
    pub pitch_midi: Option<u8>,
    #[serde(default = "default_1_u8")]
    pub ratchet: u8,
}

/// Payload for `record_polyphonic_midi_notes` / `commit_timed_retroactive_midi` (`M39.8`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RecordPolyphonicMidiNotesInput {
    #[serde(default)]
    pub seq_index: Option<usize>,
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub notes: Vec<RecordedMidiNote>,
    #[serde(default, alias = "mode")]
    pub record_mode: Option<String>,
    #[serde(default = "default_true")]
    pub quantize: bool,
}

/// Payload for `set_drum_pattern_bars` (`M39.8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetDrumPatternBarsInput {
    #[serde(default)]
    pub pattern_index: usize,
    #[serde(default = "default_1_usize")]
    pub bars: usize,
}

/// Payload for `set_extended_drum_step` (`M39.8`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SetExtendedDrumStepInput {
    #[serde(default)]
    pub pattern_index: usize,
    #[serde(default)]
    pub step_index: usize,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub velocity: Option<f32>,
    #[serde(default)]
    pub probability: Option<f32>,
    #[serde(default)]
    pub subdivision: Option<u8>,
    #[serde(default)]
    pub is_flam: Option<bool>,
}

/// Payload for `set_drum_step_flam` (`M39.8`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetDrumStepFlamInput {
    #[serde(default)]
    pub pattern_index: usize,
    #[serde(default)]
    pub step_index: usize,
    #[serde(default)]
    pub is_flam: bool,
}

/// Payload for `set_drum_pattern_swing` (`M39.8`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SetDrumPatternSwingInput {
    #[serde(default)]
    pub pattern_index: usize,
    #[serde(default)]
    pub swing: f32,
}

/// Payload for `set_drum_groove_template` (`M39.8`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetDrumGrooveTemplateInput {
    #[serde(default, alias = "groove")]
    pub groove_tag: String,
}

/// Payload for `bind_drum_rack_pad_sample` (`M39.8`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindDrumRackPadSampleInput {
    #[serde(default)]
    pub rack_id: String,
    #[serde(default)]
    pub pad_index: usize,
    #[serde(default)]
    pub sample_path: String,
    #[serde(default)]
    pub choke_group: Option<u8>,
}

/// Payload for `set_drum_rack_pad_param` (`M39.8`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SetDrumRackPadParamInput {
    #[serde(default)]
    pub rack_id: String,
    #[serde(default)]
    pub pad_index: usize,
    #[serde(default)]
    pub gain: Option<f32>,
    #[serde(default)]
    pub pan: Option<f32>,
    #[serde(default)]
    pub tune: Option<f32>,
    #[serde(default)]
    pub choke_group: Option<u8>,
}

/// Payload for `set_session_recording_armed` (`M40.5`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SetSessionRecordingArmedInput {
    #[serde(default)]
    pub armed: bool,
    #[serde(default)]
    pub current_beat: Option<f64>,
    #[serde(default)]
    pub commit_spans: bool,
}

/// Payload for `move_polyphonic_notes` (`M40.5`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MovePolyphonicNotesInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default)]
    pub moves: Vec<PolyphonicNoteMove>,
}

/// Payload for `delete_polyphonic_notes` (`M40.5`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletePolyphonicNotesInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default, alias = "notes")]
    pub targets: Vec<PolyphonicNoteDelete>,
}

/// Payload for `resize_polyphonic_notes` (`M40.5`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResizePolyphonicNotesInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default, alias = "notes")]
    pub resizes: Vec<PolyphonicNoteResize>,
}

/// Payload for `paste_polyphonic_notes` (`M40.5`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PastePolyphonicNotesInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default, alias = "notes")]
    pub inserts: Vec<PolyphonicNoteInsert>,
}

/// Payload for `humanize_melodic_sequence` (`M40.5`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HumanizeMelodicSequenceInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default = "default_humanize_timing_beats")]
    pub timing_beats: f32,
    #[serde(default = "default_humanize_velocity_amount")]
    pub velocity_amount: f32,
    #[serde(default = "default_humanize_seed")]
    pub seed: u64,
    #[serde(default)]
    pub selected_only: Vec<(usize, u8)>,
}

/// Payload for `strum_melodic_sequence` (`M40.5`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrumMelodicSequenceInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default = "default_strum_spread_beats")]
    pub spread_beats: f32,
    #[serde(default)]
    pub direction: StrumDirection,
    #[serde(default = "default_strum_velocity_ramp")]
    pub velocity_ramp: f32,
    #[serde(default)]
    pub target_steps: Vec<usize>,
}

/// Payload for `legato_melodic_sequence` (`M40.5`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegatoMelodicSequenceInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default)]
    pub gap_steps: f32,
    #[serde(default = "default_legato_max_duration_steps")]
    pub max_duration_steps: f32,
    #[serde(default)]
    pub target_steps: Vec<usize>,
}

/// Payload for `apply_expression_curve_to_sequence` (`M40.5`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ApplyExpressionCurveToSequenceInput {
    #[serde(default)]
    pub seq_index: usize,
    #[serde(default)]
    pub lane: String,
    #[serde(default)]
    pub points: Vec<ExpressionCurvePoint>,
}

/// Payload for `note_off` live MIDI/QWERTY key release (`M40.5`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteOffEventInput {
    #[serde(default)]
    pub instrument_id: String,
    #[serde(default)]
    pub pitch: Option<u8>,
    #[serde(default)]
    pub note_name: Option<String>,
    #[serde(default)]
    pub channel: Option<u8>,
}

/// Payload for `set_cell_follow_action` per-cell `(scene_index, track_id)` follow action (`M40.5`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetCellFollowActionInput {
    #[serde(default)]
    pub scene_index: usize,
    #[serde(default)]
    pub section_name: Option<String>,
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub repeats: Option<u32>,
}

/// Payload for `update_track_eq_band` surgical 4-band EQ update (`M40.5`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateTrackEqBandInput {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub band: String,
    #[serde(default)]
    pub freq_hz: Option<f64>,
    #[serde(default)]
    pub gain_db: Option<f64>,
    #[serde(default)]
    pub q: Option<f64>,
    #[serde(default)]
    pub shape: Option<String>,
}

const fn default_humanize_timing_beats() -> f32 {
    0.025
}

const fn default_humanize_velocity_amount() -> f32 {
    0.08
}

const fn default_humanize_seed() -> u64 {
    42
}

const fn default_strum_spread_beats() -> f32 {
    0.06
}

const fn default_strum_velocity_ramp() -> f32 {
    -0.08
}

const fn default_legato_max_duration_steps() -> f32 {
    16.0
}

const fn default_true() -> bool {
    true
}

const fn default_4_f64() -> f64 {
    4.0
}

const fn default_2_f64() -> f64 {
    2.0
}

const fn default_085_f32() -> f32 {
    0.85
}

const fn default_1_f32() -> f32 {
    1.0
}

const fn default_1_u8() -> u8 {
    1
}

const fn default_1_usize() -> usize {
    1
}
