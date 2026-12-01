#![cfg(feature = "tonalang")]

extern crate alloc;

use alloc::string::String;

use tona_studio_core::{StudioState, reduce_intent};
use tona_studio_protocol::{
    ids::{Beat, ClipId, DeviceId, MarkerId, NoteId, ParamId, SectionId, TrackId},
    intent::StudioIntent,
    server::StudioSlice,
};

fn assert_code_synced_and_workspace_emitted(
    state: &mut StudioState,
    intent: StudioIntent,
    label: &str,
) {
    let prev_code = state.code_text.clone();
    let delta = reduce_intent(state, intent)
        .unwrap_or_else(|e| panic!("{label} should succeed, got {e:?}"));
    assert_ne!(
        state.code_text, prev_code,
        "{label} must mutate state.code_text when non-empty"
    );
    let has_workspace = delta
        .changed_slices
        .iter()
        .any(|s| matches!(s, StudioSlice::Workspace(ws) if ws.code_text == state.code_text));
    assert!(
        has_workspace,
        "{label} must emit StudioSlice::Workspace with updated code_text"
    );
}

fn seeded_studio_state() -> (StudioState, TrackId, TrackId, SectionId) {
    let mut state = StudioState::new();
    let initial_vs = "\
bpm: 124
kick = Drum(#kick, tune: 55hz)
lead = PolySynth(waveform: #saw, cutoff: 1200hz)

#intro 8bars {
    kick [x _ _ _ x _ _ _]
    lead [C4 E4 G4 B4]
}

mix {
    kick 0.0db pan: 0.0
    lead -3.0db pan: 0.1
}
";
    reduce_intent(
        &mut state,
        StudioIntent::EditCodeText {
            new_text: String::from(initial_vs),
        },
    )
    .expect("EditCodeText should succeed");

    let kick_id = state
        .tracks
        .iter()
        .find(|t| t.name == "kick")
        .expect("kick track must exist")
        .id;
    let lead_id = state
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .expect("lead track must exist")
        .id;
    let intro_id = state.sections.first().expect("intro section must exist").id;
    (state, kick_id, lead_id, intro_id)
}

#[test]
fn test_mixer_intents_sync_code_text_and_emit_workspace_slice() {
    let (mut state, kick_id, lead_id, _) = seeded_studio_state();

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::RenameTrack {
            track_id: kick_id,
            name: String::from("Sub Kick"),
        },
        "RenameTrack",
    );
    assert!(state.code_text.contains("sub_kick"));

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::ReorderTrack {
            track_id: lead_id,
            new_index: 0,
        },
        "ReorderTrack",
    );
    let lead_pos = state
        .code_text
        .find("lead")
        .expect("lead declaration in code_text");
    let kick_pos = state
        .code_text
        .find("sub_kick")
        .expect("sub_kick declaration in code_text");
    assert!(
        lead_pos < kick_pos,
        "ReorderTrack(lead -> 0) must move lead before sub_kick in code_text:\n{}",
        state.code_text
    );

    let solo_delta = reduce_intent(
        &mut state,
        StudioIntent::ToggleTrackSolo { track_id: lead_id },
    )
    .expect("ToggleTrackSolo should succeed");
    assert!(
        solo_delta
            .changed_slices
            .iter()
            .any(|s| matches!(s, StudioSlice::TracksMixer(tm) if tm.tracks.iter().any(|t| t.id == lead_id && t.soloed))),
        "ToggleTrackSolo must update session-local solo state in StudioSlice::TracksMixer"
    );

    let arm_delta = reduce_intent(
        &mut state,
        StudioIntent::ToggleTrackArm { track_id: lead_id },
    )
    .expect("ToggleTrackArm should succeed");
    assert!(
        arm_delta
            .changed_slices
            .iter()
            .any(|s| matches!(s, StudioSlice::TracksMixer(tm) if tm.tracks.iter().any(|t| t.id == lead_id && t.armed))),
        "ToggleTrackArm must update session-local arm state in StudioSlice::TracksMixer"
    );
}

#[test]
fn test_timeline_and_section_intents_sync_code_text_and_emit_workspace_slice() {
    let (mut state, kick_id, lead_id, intro_id) = seeded_studio_state();
    let clip_id = state
        .find_track(lead_id)
        .and_then(|t| t.clips.first().map(|c| c.id))
        .unwrap_or(ClipId(1));

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::RenameClip {
            track_id: lead_id,
            clip_id,
            name: String::from("Main Hook"),
        },
        "RenameClip",
    );

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::SetClipColor {
            track_id: lead_id,
            clip_id,
            color_hex: String::from("#ff5500"),
        },
        "SetClipColor",
    );
    assert!(state.code_text.contains("#ff5500"));

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::DuplicateClip {
            track_id: lead_id,
            clip_id,
            target_start: Some(Beat(32.0)),
        },
        "DuplicateClip",
    );

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::PasteClips {
            target_track_id: kick_id,
            paste_at: Beat(16.0),
            clip_ids: alloc::vec![clip_id],
        },
        "PasteClips",
    );

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::DeleteClips {
            track_id: lead_id,
            clip_ids: alloc::vec![clip_id],
        },
        "DeleteClips",
    );

    let marker_id = MarkerId(77);
    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::UpsertMarker {
            marker_id: Some(marker_id),
            position: Beat(16.0),
            label: String::from("Drop Cue"),
            color_hex: Some(String::from("#00ffaa")),
        },
        "UpsertMarker",
    );
    assert!(state.code_text.contains("Drop Cue"));

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::DeleteMarker { marker_id },
        "DeleteMarker",
    );

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::RenameSection {
            section_id: intro_id,
            new_name: String::from("Opening Groove"),
        },
        "RenameSection",
    );
    assert!(state.code_text.contains("#opening_groove"));
}

#[test]
fn test_pattern_note_intents_sync_code_text_and_emit_workspace_slice() {
    let (mut state, _, lead_id, _) = seeded_studio_state();
    let clip_id = ClipId(1);
    let note_id = NoteId(10);

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::AddNote {
            track_id: lead_id,
            clip_id,
            note_id: Some(note_id),
            pitch: 72,
            start: Beat(1.0),
            duration: Beat(0.5),
            velocity: 110,
        },
        "AddNote",
    );
    assert!(state.code_text.contains("C5"));

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::MoveNotes {
            track_id: lead_id,
            clip_id,
            note_ids: alloc::vec![note_id],
            delta_pitch: 2,
            delta_start: Beat(0.12),
        },
        "MoveNotes",
    );
    assert!(state.code_text.contains("D5"));

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::ResizeNotes {
            track_id: lead_id,
            clip_id,
            note_ids: alloc::vec![note_id],
            delta_duration: Beat(0.25),
        },
        "ResizeNotes",
    );

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::SetNoteVelocity {
            track_id: lead_id,
            clip_id,
            note_ids: alloc::vec![note_id],
            velocity: 120,
        },
        "SetNoteVelocity",
    );

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::SetNoteExpression {
            track_id: lead_id,
            clip_id,
            note_id,
            expression_kind: String::from("timbre"),
            value: 0.75,
        },
        "SetNoteExpression",
    );
    assert!(state.code_text.contains("timbre"));

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::QuantizeNotes {
            track_id: lead_id,
            clip_id,
            note_ids: alloc::vec![note_id],
            grid: Beat(0.5),
        },
        "QuantizeNotes",
    );

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::DeleteNotes {
            track_id: lead_id,
            clip_id,
            note_ids: alloc::vec![note_id],
        },
        "DeleteNotes",
    );
}

#[test]
fn test_devices_modulators_and_live_intents_sync_code_text_and_emit_workspace_slice() {
    let (mut state, _, lead_id, _) = seeded_studio_state();
    let dev_id = state
        .find_track(lead_id)
        .and_then(|t| t.devices.first().map(|d| d.id))
        .unwrap_or(DeviceId(101));

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::AddModulator {
            track_id: lead_id,
            modulator_type: String::from("lfo"),
            target_device_id: dev_id,
            target_param_id: ParamId(1),
        },
        "AddModulator",
    );
    let mod_id = state
        .find_track(lead_id)
        .and_then(|t| t.modulators.first().map(|m| m.id))
        .expect("modulator should exist");

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::SetModulationDepth {
            track_id: lead_id,
            modulator_id: mod_id,
            depth: 0.65,
        },
        "SetModulationDepth",
    );
    assert!(state.code_text.contains("0.65"));

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::RemoveModulator {
            track_id: lead_id,
            modulator_id: mod_id,
        },
        "RemoveModulator",
    );

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::UpsertAutomationPoint {
            track_id: lead_id,
            lane_id: 0,
            position: Beat(4.0),
            value: 0.5,
        },
        "UpsertAutomationPoint",
    );
    assert!(state.code_text.contains("lead.cutoff"));
    assert!(
        state.code_text.contains("632.46hz"),
        "normalized 0.5 cutoff must scale logarithmically to 632.46hz, got:\n{}",
        state.code_text
    );

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::DeleteAutomationPoint {
            track_id: lead_id,
            lane_id: 0,
            point_index: 0,
        },
        "DeleteAutomationPoint",
    );

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::SetSceneFollowAction {
            scene_index: 0,
            action: String::from("next"),
            duration_beats: Beat(16.0),
        },
        "SetSceneFollowAction",
    );

    for (label, live_intent) in [
        ("LaunchScene", StudioIntent::LaunchScene { scene_index: 0 }),
        (
            "LaunchClipSlot",
            StudioIntent::LaunchClipSlot {
                track_id: lead_id,
                slot_index: 1,
            },
        ),
        (
            "StopClipTrack",
            StudioIntent::StopClipTrack { track_id: lead_id },
        ),
        (
            "ReturnToArrangement",
            StudioIntent::ReturnToArrangement {
                track_id: Some(lead_id),
            },
        ),
    ] {
        let delta = reduce_intent(&mut state, live_intent)
            .unwrap_or_else(|e| panic!("{label} should succeed, got {e:?}"));
        assert!(
            delta
                .changed_slices
                .iter()
                .any(|s| matches!(s, StudioSlice::Live(_))),
            "{label} must emit StudioSlice::Live"
        );
    }

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::ExecuteLiveCommand {
            command: String::from("loop 1..5"),
        },
        "ExecuteLiveCommand(loop)",
    );
}

#[test]
fn test_cutoff_automation_point_scales_normalized_log_hz_and_preserves_hz_domain() {
    let (mut state, _, lead_id, _) = seeded_studio_state();

    for (beat, raw_val, expected_token) in [
        (0.0, 0.0_f32, "20hz"),
        (4.0, 0.5_f32, "632.46hz"),
        (8.0, 1.0_f32, "20000hz"),
        (12.0, 1500.0_f32, "1500hz"),
    ] {
        assert_code_synced_and_workspace_emitted(
            &mut state,
            StudioIntent::UpsertAutomationPoint {
                track_id: lead_id,
                lane_id: 0,
                position: Beat(beat),
                value: raw_val,
            },
            "UpsertAutomationPoint(cutoff)",
        );
        assert!(
            state.code_text.contains(expected_token),
            "Expected '{expected_token}' for input {raw_val}, got:\n{}",
            state.code_text
        );
    }

    assert_code_synced_and_workspace_emitted(
        &mut state,
        StudioIntent::MoveAutomationPoint {
            track_id: lead_id,
            lane_id: 0,
            point_index: 1,
            new_position: Beat(6.0),
            new_value: 2400.0,
        },
        "MoveAutomationPoint(cutoff)",
    );
    assert!(
        state.code_text.contains("2400hz"),
        "Expected '2400hz' after moving cutoff point, got:\n{}",
        state.code_text
    );
}
