use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::ids::{Beat, ClipId, Db, DeviceId, MarkerId, NoteId, Pan, ParamId, SectionId, TrackId};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioIntent {
    EditCodeText {
        new_text: String,
    },
    MoveClip {
        track_id: TrackId,
        clip_id: ClipId,
        new_start: Beat,
        target_track_id: Option<TrackId>,
    },
    TrimClipStart {
        track_id: TrackId,
        clip_id: ClipId,
        new_start: Beat,
    },
    TrimClipEnd {
        track_id: TrackId,
        clip_id: ClipId,
        new_end: Beat,
    },
    SlipClipContent {
        track_id: TrackId,
        clip_id: ClipId,
        offset: Beat,
    },
    SplitClip {
        track_id: TrackId,
        clip_id: ClipId,
        split_at: Beat,
    },
    DuplicateClip {
        track_id: TrackId,
        clip_id: ClipId,
        target_start: Option<Beat>,
    },
    PasteClips {
        target_track_id: TrackId,
        paste_at: Beat,
        clip_ids: Vec<ClipId>,
    },
    DeleteClips {
        track_id: TrackId,
        clip_ids: Vec<ClipId>,
    },
    SetClipGainDb {
        track_id: TrackId,
        clip_id: ClipId,
        gain: Db,
    },
    SetClipFade {
        track_id: TrackId,
        clip_id: ClipId,
        fade_in: Beat,
        fade_out: Beat,
    },
    ToggleClipMute {
        track_id: TrackId,
        clip_id: ClipId,
    },
    RenameClip {
        track_id: TrackId,
        clip_id: ClipId,
        name: String,
    },
    SetClipColor {
        track_id: TrackId,
        clip_id: ClipId,
        color_hex: String,
    },
    SetLoopRegion {
        start: Beat,
        end: Beat,
    },
    ToggleLoop {
        enabled: Option<bool>,
    },
    UpsertMarker {
        marker_id: Option<MarkerId>,
        position: Beat,
        label: String,
        color_hex: Option<String>,
    },
    DeleteMarker {
        marker_id: MarkerId,
    },
    SetTempoBpm {
        bpm: f64,
    },
    SetTimeSignature {
        numerator: u8,
        denominator: u8,
    },
    AddTrack {
        name: String,
        track_type: String,
    },
    DuplicateTrack {
        track_id: TrackId,
    },
    DeleteTrack {
        track_id: TrackId,
    },
    RenameTrack {
        track_id: TrackId,
        name: String,
    },
    ReorderTrack {
        track_id: TrackId,
        new_index: u32,
    },
    SetTrackColor {
        track_id: TrackId,
        color_hex: String,
    },
    SetTrackVolumeDb {
        track_id: TrackId,
        volume: Db,
    },
    SetTrackPan {
        track_id: TrackId,
        pan: Pan,
    },
    ToggleTrackMute {
        track_id: TrackId,
    },
    ToggleTrackSolo {
        track_id: TrackId,
    },
    ToggleTrackArm {
        track_id: TrackId,
    },
    SetTrackSendLevel {
        track_id: TrackId,
        send_index: u32,
        level_db: Db,
    },
    InsertDevice {
        track_id: TrackId,
        device_id: Option<DeviceId>,
        device_type: String,
        slot_index: u32,
    },
    RemoveDevice {
        track_id: TrackId,
        device_id: DeviceId,
    },
    ReorderDevice {
        track_id: TrackId,
        device_id: DeviceId,
        new_slot_index: u32,
    },
    ToggleDeviceBypass {
        track_id: TrackId,
        device_id: DeviceId,
    },
    SetDeviceParam {
        track_id: TrackId,
        device_id: DeviceId,
        param_id: ParamId,
        value: f32,
    },
    ResetDeviceParam {
        track_id: TrackId,
        device_id: DeviceId,
        param_id: ParamId,
    },
    AddModulator {
        track_id: TrackId,
        modulator_type: String,
        target_device_id: DeviceId,
        target_param_id: ParamId,
    },
    SetModulationDepth {
        track_id: TrackId,
        modulator_id: u32,
        depth: f32,
    },
    RemoveModulator {
        track_id: TrackId,
        modulator_id: u32,
    },
    UpsertAutomationPoint {
        track_id: TrackId,
        lane_id: u32,
        position: Beat,
        value: f32,
    },
    MoveAutomationPoint {
        track_id: TrackId,
        lane_id: u32,
        point_index: u32,
        new_position: Beat,
        new_value: f32,
    },
    DeleteAutomationPoint {
        track_id: TrackId,
        lane_id: u32,
        point_index: u32,
    },
    SetAutomationCurve {
        track_id: TrackId,
        lane_id: u32,
        segment_index: u32,
        curve_type: String,
        tension: f32,
    },
    ToggleDrumStep {
        track_id: TrackId,
        pattern_index: u32,
        voice: u8,
        step: u16,
    },
    SetDrumStepVelocity {
        track_id: TrackId,
        pattern_index: u32,
        voice: u8,
        step: u16,
        velocity: u8,
    },
    SetDrumEuclid {
        track_id: TrackId,
        pattern_index: u32,
        voice: u8,
        hits: u16,
        steps: u16,
        rotation: u16,
    },
    AddNote {
        track_id: TrackId,
        clip_id: ClipId,
        note_id: Option<NoteId>,
        pitch: u8,
        start: Beat,
        duration: Beat,
        velocity: u8,
    },
    MoveNotes {
        track_id: TrackId,
        clip_id: ClipId,
        note_ids: Vec<NoteId>,
        delta_pitch: i16,
        delta_start: Beat,
    },
    ResizeNotes {
        track_id: TrackId,
        clip_id: ClipId,
        note_ids: Vec<NoteId>,
        delta_duration: Beat,
    },
    DeleteNotes {
        track_id: TrackId,
        clip_id: ClipId,
        note_ids: Vec<NoteId>,
    },
    SetNoteVelocity {
        track_id: TrackId,
        clip_id: ClipId,
        note_ids: Vec<NoteId>,
        velocity: u8,
    },
    SetNoteExpression {
        track_id: TrackId,
        clip_id: ClipId,
        note_id: NoteId,
        expression_kind: String,
        value: f32,
    },
    QuantizeNotes {
        track_id: TrackId,
        clip_id: ClipId,
        note_ids: Vec<NoteId>,
        grid: Beat,
    },
    LaunchScene {
        scene_index: u32,
    },
    LaunchClipSlot {
        track_id: TrackId,
        slot_index: u32,
    },
    StopClipTrack {
        track_id: TrackId,
    },
    ReturnToArrangement {
        track_id: Option<TrackId>,
    },
    SetSceneFollowAction {
        scene_index: u32,
        action: String,
        duration_beats: Beat,
    },
    ExecuteLiveCommand {
        command: String,
    },
    AddSection {
        name: String,
        length_bars: f64,
    },
    ResizeSection {
        section_id: SectionId,
        new_length_bars: f64,
    },
    RenameSection {
        section_id: SectionId,
        new_name: String,
    },
    DuplicateSection {
        section_id: SectionId,
    },
    DeleteSection {
        section_id: SectionId,
    },
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    #[test]
    fn test_clip_editing_verbs_serde_roundtrip() {
        let verbs = vec![
            StudioIntent::SplitClip {
                track_id: TrackId(1),
                clip_id: ClipId(10),
                split_at: Beat(4.0),
            },
            StudioIntent::DuplicateClip {
                track_id: TrackId(1),
                clip_id: ClipId(10),
                target_start: Some(Beat(8.0)),
            },
            StudioIntent::PasteClips {
                target_track_id: TrackId(2),
                paste_at: Beat(12.0),
                clip_ids: vec![ClipId(10), ClipId(11)],
            },
            StudioIntent::DeleteClips {
                track_id: TrackId(1),
                clip_ids: vec![ClipId(10)],
            },
            StudioIntent::ToggleClipMute {
                track_id: TrackId(1),
                clip_id: ClipId(10),
            },
            StudioIntent::SetClipGainDb {
                track_id: TrackId(1),
                clip_id: ClipId(10),
                gain: Db(-6.0),
            },
            StudioIntent::SetClipFade {
                track_id: TrackId(1),
                clip_id: ClipId(10),
                fade_in: Beat(0.5),
                fade_out: Beat(1.0),
            },
            StudioIntent::RenameClip {
                track_id: TrackId(1),
                clip_id: ClipId(10),
                name: "Bassline".into(),
            },
            StudioIntent::SetClipColor {
                track_id: TrackId(1),
                clip_id: ClipId(10),
                color_hex: "#ff0055".into(),
            },
            StudioIntent::MoveClip {
                track_id: TrackId(1),
                clip_id: ClipId(10),
                new_start: Beat(16.0),
                target_track_id: Some(TrackId(2)),
            },
            StudioIntent::TrimClipStart {
                track_id: TrackId(1),
                clip_id: ClipId(10),
                new_start: Beat(2.0),
            },
            StudioIntent::TrimClipEnd {
                track_id: TrackId(1),
                clip_id: ClipId(10),
                new_end: Beat(6.0),
            },
            StudioIntent::SlipClipContent {
                track_id: TrackId(1),
                clip_id: ClipId(10),
                offset: Beat(1.0),
            },
            StudioIntent::DuplicateTrack {
                track_id: TrackId(1),
            },
            StudioIntent::ExecuteLiveCommand {
                command: "play #drop".into(),
            },
        ];

        for verb in verbs {
            let serialized = postcard::to_allocvec(&verb).expect("postcard serialize must succeed");
            let deserialized: StudioIntent =
                postcard::from_bytes(&serialized).expect("postcard deserialize must succeed");
            assert_eq!(verb, deserialized);

            #[cfg(feature = "json")]
            {
                let json_str =
                    serde_json::to_string(&verb).expect("serde_json serialize must succeed");
                let deserialized_json: StudioIntent =
                    serde_json::from_str(&json_str).expect("serde_json deserialize must succeed");
                assert_eq!(verb, deserialized_json);
            }
        }
    }
}
