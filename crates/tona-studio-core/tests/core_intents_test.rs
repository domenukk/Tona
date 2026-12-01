extern crate alloc;

use tona_studio_core::{ClipState, StudioCore, StudioState, TrackState};
use tona_studio_protocol::{
    ids::{Beat, ClipId, Db, DeviceId, NoteId, Pan, ParamId, SectionId, TrackId},
    intent::StudioIntent,
};

fn setup_test_studio() -> StudioCore {
    let mut state = StudioState::new();
    let track_id = TrackId(10);
    let mut track = TrackState::new(track_id, "Synth", "instrument");
    let clip_id = ClipId(20);
    let clip = ClipState::new(clip_id, track_id, "Lead Melody", Beat(0.0), Beat(8.0));
    track.clips.push(clip);
    state.tracks.push(track);
    StudioCore::with_state(state)
}

#[test]
fn test_mixer_domain_mutations_and_rejects() {
    let mut core = setup_test_studio();
    let track_id = TrackId(10);

    // 1. Rename track
    let res = core.apply_intent(StudioIntent::RenameTrack {
        track_id,
        name: "Lead Synth".into(),
    });
    assert!(res.is_ok());
    assert_eq!(
        core.state().find_track(track_id).unwrap().name,
        "Lead Synth"
    );

    // 2. Set track volume
    let res = core.apply_intent(StudioIntent::SetTrackVolumeDb {
        track_id,
        volume: Db(-6.0),
    });
    assert!(res.is_ok());
    assert_eq!(core.state().find_track(track_id).unwrap().volume, Db(-6.0));

    // 3. Set track pan
    let res = core.apply_intent(StudioIntent::SetTrackPan {
        track_id,
        pan: Pan(0.4),
    });
    assert!(res.is_ok());
    assert_eq!(core.state().find_track(track_id).unwrap().pan, Pan(0.4));

    // 4. Toggle mute, solo, arm
    assert!(
        core.apply_intent(StudioIntent::ToggleTrackMute { track_id })
            .is_ok()
    );
    assert!(core.state().find_track(track_id).unwrap().muted);

    assert!(
        core.apply_intent(StudioIntent::ToggleTrackSolo { track_id })
            .is_ok()
    );
    assert!(core.state().find_track(track_id).unwrap().soloed);

    assert!(
        core.apply_intent(StudioIntent::ToggleTrackArm { track_id })
            .is_ok()
    );
    assert!(core.state().find_track(track_id).unwrap().armed);

    // 5. Set send level
    assert!(
        core.apply_intent(StudioIntent::SetTrackSendLevel {
            track_id,
            send_index: 2,
            level_db: Db(-12.0),
        })
        .is_ok()
    );
    let track = core.state().find_track(track_id).unwrap();
    assert_eq!(track.sends.get(2).copied(), Some(Db(-12.0)));

    // 6. Add track
    let res = core.apply_intent(StudioIntent::AddTrack {
        name: "Bass".into(),
        track_type: "synth_bass".into(),
    });
    assert!(res.is_ok());
    assert_eq!(core.state().tracks.len(), 3); // Master + Synth + Bass

    // 7. Reorder track
    assert!(
        core.apply_intent(StudioIntent::ReorderTrack {
            track_id,
            new_index: 0,
        })
        .is_ok()
    );
    assert_eq!(core.state().tracks[0].id, track_id);

    // 8. Reorder out of bounds reject
    let bad_reorder = core.apply_intent(StudioIntent::ReorderTrack {
        track_id,
        new_index: 99,
    });
    assert!(bad_reorder.is_err());
    assert_eq!(bad_reorder.unwrap_err().code, 400);

    // 9. Non-existent track reject
    let bad_track = core.apply_intent(StudioIntent::SetTrackVolumeDb {
        track_id: TrackId(9999),
        volume: Db(0.0),
    });
    assert!(bad_track.is_err());
    assert_eq!(bad_track.unwrap_err().code, 404);

    // 10. Delete track
    assert!(
        core.apply_intent(StudioIntent::DeleteTrack { track_id })
            .is_ok()
    );
    assert!(core.state().find_track(track_id).is_none());
}

#[test]
fn test_timeline_domain_mutations_and_rejects() {
    let mut core = setup_test_studio();
    let track_id = TrackId(10);
    let clip_id = ClipId(20);

    // 1. Move clip
    assert!(
        core.apply_intent(StudioIntent::MoveClip {
            track_id,
            clip_id,
            new_start: Beat(4.0),
            target_track_id: None,
        })
        .is_ok()
    );
    assert_eq!(
        core.state().find_clip(track_id, clip_id).unwrap().start,
        Beat(4.0)
    );

    // 2. Trim clip start
    assert!(
        core.apply_intent(StudioIntent::TrimClipStart {
            track_id,
            clip_id,
            new_start: Beat(6.0),
        })
        .is_ok()
    );
    let clip = core.state().find_clip(track_id, clip_id).unwrap();
    assert_eq!(clip.start, Beat(6.0));
    assert_eq!(clip.duration, Beat(6.0)); // original end 12.0 - 6.0 = 6.0
    assert_eq!(clip.slip_offset, Beat(2.0));

    // 3. Trim clip end
    assert!(
        core.apply_intent(StudioIntent::TrimClipEnd {
            track_id,
            clip_id,
            new_end: Beat(10.0),
        })
        .is_ok()
    );
    assert_eq!(
        core.state().find_clip(track_id, clip_id).unwrap().duration,
        Beat(4.0)
    );

    // 4. Split clip
    assert!(
        core.apply_intent(StudioIntent::SplitClip {
            track_id,
            clip_id,
            split_at: Beat(8.0),
        })
        .is_ok()
    );
    let track = core.state().find_track(track_id).unwrap();
    assert_eq!(track.clips.len(), 2);
    let left = track.clips.iter().find(|c| c.id == clip_id).unwrap();
    assert_eq!(left.duration, Beat(2.0)); // 8.0 - 6.0

    // 5. Duplicate clip
    let right_id = track.clips.iter().find(|c| c.id != clip_id).unwrap().id;
    assert!(
        core.apply_intent(StudioIntent::DuplicateClip {
            track_id,
            clip_id: right_id,
            target_start: Some(Beat(16.0)),
        })
        .is_ok()
    );
    assert_eq!(core.state().find_track(track_id).unwrap().clips.len(), 3);

    // 6. Set gain, fade, mute, rename, color
    assert!(
        core.apply_intent(StudioIntent::SetClipGainDb {
            track_id,
            clip_id,
            gain: Db(-3.0),
        })
        .is_ok()
    );
    assert_eq!(
        core.state().find_clip(track_id, clip_id).unwrap().gain,
        Db(-3.0)
    );

    assert!(
        core.apply_intent(StudioIntent::SetClipFade {
            track_id,
            clip_id,
            fade_in: Beat(0.5),
            fade_out: Beat(0.5),
        })
        .is_ok()
    );
    let c = core.state().find_clip(track_id, clip_id).unwrap();
    assert_eq!(c.fade_in, Beat(0.5));
    assert_eq!(c.fade_out, Beat(0.5));

    assert!(
        core.apply_intent(StudioIntent::ToggleClipMute { track_id, clip_id })
            .is_ok()
    );
    assert!(core.state().find_clip(track_id, clip_id).unwrap().muted);

    // 7. Markers upsert and delete
    assert!(
        core.apply_intent(StudioIntent::UpsertMarker {
            marker_id: None,
            position: Beat(16.0),
            label: "Drop".into(),
            color_hex: Some("#ef4444".into()),
        })
        .is_ok()
    );
    assert_eq!(core.state().markers.len(), 1);
    let mid = core.state().markers[0].id;

    assert!(
        core.apply_intent(StudioIntent::DeleteMarker { marker_id: mid })
            .is_ok()
    );
    assert_eq!(core.state().markers.len(), 0);

    // 8. Rejects
    let bad_trim = core.apply_intent(StudioIntent::TrimClipStart {
        track_id,
        clip_id,
        new_start: Beat(100.0),
    });
    assert!(bad_trim.is_err());

    let bad_split = core.apply_intent(StudioIntent::SplitClip {
        track_id,
        clip_id,
        split_at: Beat(0.0),
    });
    assert!(bad_split.is_err());
}

#[test]
fn test_devices_domain_mutations_and_rejects() {
    let mut core = setup_test_studio();
    let track_id = TrackId(10);
    let dev_id = DeviceId(50);

    // 1. Insert device
    assert!(
        core.apply_intent(StudioIntent::InsertDevice {
            track_id,
            device_id: Some(dev_id),
            device_type: "analog_filter".into(),
            slot_index: 0,
        })
        .is_ok()
    );
    let dev = core.state().find_device(track_id, dev_id).unwrap();
    assert_eq!(dev.device_type, "analog_filter");

    // 2. Set param
    let cutoff_param = ParamId(1);
    assert!(
        core.apply_intent(StudioIntent::SetDeviceParam {
            track_id,
            device_id: dev_id,
            param_id: cutoff_param,
            value: 1200.0,
        })
        .is_ok()
    );
    let dev = core.state().find_device(track_id, dev_id).unwrap();
    assert_eq!(dev.params.get(&cutoff_param).copied(), Some(1200.0));

    // 3. Toggle bypass
    assert!(
        core.apply_intent(StudioIntent::ToggleDeviceBypass {
            track_id,
            device_id: dev_id
        })
        .is_ok()
    );
    assert!(core.state().find_device(track_id, dev_id).unwrap().bypassed);

    // 4. Add modulator
    assert!(
        core.apply_intent(StudioIntent::AddModulator {
            track_id,
            modulator_type: "lfo".into(),
            target_device_id: dev_id,
            target_param_id: cutoff_param,
        })
        .is_ok()
    );
    let track = core.state().find_track(track_id).unwrap();
    assert_eq!(track.modulators.len(), 1);
    let mod_id = track.modulators[0].id;

    // 5. Set modulation depth
    assert!(
        core.apply_intent(StudioIntent::SetModulationDepth {
            track_id,
            modulator_id: mod_id,
            depth: 0.75,
        })
        .is_ok()
    );
    assert_eq!(
        core.state().find_track(track_id).unwrap().modulators[0].depth,
        0.75
    );

    // 6. Automation point upsert, move, curve, delete
    assert!(
        core.apply_intent(StudioIntent::UpsertAutomationPoint {
            track_id,
            lane_id: 1,
            position: Beat(0.0),
            value: 0.2,
        })
        .is_ok()
    );
    assert!(
        core.apply_intent(StudioIntent::UpsertAutomationPoint {
            track_id,
            lane_id: 1,
            position: Beat(4.0),
            value: 0.8,
        })
        .is_ok()
    );
    let lane = &core.state().find_track(track_id).unwrap().automation_lanes[0];
    assert_eq!(lane.points.len(), 2);

    assert!(
        core.apply_intent(StudioIntent::MoveAutomationPoint {
            track_id,
            lane_id: 1,
            point_index: 1,
            new_position: Beat(5.0),
            new_value: 0.9,
        })
        .is_ok()
    );
    let lane = &core.state().find_track(track_id).unwrap().automation_lanes[0];
    assert_eq!(lane.points[1].position, Beat(5.0));

    assert!(
        core.apply_intent(StudioIntent::SetAutomationCurve {
            track_id,
            lane_id: 1,
            segment_index: 0,
            curve_type: "s_curve".into(),
            tension: 0.4,
        })
        .is_ok()
    );
    let lane = &core.state().find_track(track_id).unwrap().automation_lanes[0];
    assert_eq!(lane.points[0].curve_type, "s_curve");

    // 7. Remove device cascaded check
    assert!(
        core.apply_intent(StudioIntent::RemoveDevice {
            track_id,
            device_id: dev_id
        })
        .is_ok()
    );
    let track = core.state().find_track(track_id).unwrap();
    assert_eq!(track.devices.len(), 0);
    assert_eq!(track.modulators.len(), 0); // Modulator removed along with target device

    // 8. Rejects
    let bad_dev = core.apply_intent(StudioIntent::SetDeviceParam {
        track_id,
        device_id: DeviceId(999),
        param_id: ParamId(1),
        value: 0.0,
    });
    assert!(bad_dev.is_err());
}

#[test]
fn test_patterns_domain_mutations_and_rejects() {
    let mut core = setup_test_studio();
    let track_id = TrackId(10);
    let clip_id = ClipId(20);

    // 1. Drum steps toggle and velocity
    assert!(
        core.apply_intent(StudioIntent::ToggleDrumStep {
            track_id,
            pattern_index: 0,
            voice: 0,
            step: 0,
        })
        .is_ok()
    );
    let track = core.state().find_track(track_id).unwrap();
    assert!(track.drum_patterns[0].steps.get(&(0, 0)).unwrap().active);

    assert!(
        core.apply_intent(StudioIntent::SetDrumStepVelocity {
            track_id,
            pattern_index: 0,
            voice: 0,
            step: 0,
            velocity: 115,
        })
        .is_ok()
    );
    let track = core.state().find_track(track_id).unwrap();
    assert_eq!(
        track.drum_patterns[0].steps.get(&(0, 0)).unwrap().velocity,
        115
    );

    // 2. Euclidean rhythm
    core.apply_intent(StudioIntent::SetDrumEuclid {
        track_id,
        pattern_index: 0,
        voice: 1,
        hits: 3,
        steps: 8,
        rotation: 0,
    })
    .expect("SetDrumEuclid should succeed");
    let track = core.state().find_track(track_id).unwrap();
    let hits_count = (0..8)
        .filter(|&s| {
            track.drum_patterns[0]
                .steps
                .get(&(1, s))
                .is_some_and(|st| st.active)
        })
        .count();
    assert_eq!(hits_count, 3);

    // 3. Notes add, move, resize, velocity, expression, quantize, delete
    let note_id = NoteId(100);
    core.apply_intent(StudioIntent::AddNote {
        track_id,
        clip_id,
        note_id: Some(note_id),
        pitch: 60,
        start: Beat(1.12),
        duration: Beat(0.88),
        velocity: 90,
    })
    .expect("AddNote should succeed");

    let clip = core.state().find_clip(track_id, clip_id).unwrap();
    assert_eq!(clip.notes.len(), 1);
    assert_eq!(clip.notes[0].pitch, 60);

    assert!(
        core.apply_intent(StudioIntent::MoveNotes {
            track_id,
            clip_id,
            note_ids: alloc::vec![note_id],
            delta_pitch: 7,
            delta_start: Beat(0.0),
        })
        .is_ok()
    );
    let clip = core.state().find_clip(track_id, clip_id).unwrap();
    assert_eq!(clip.notes[0].pitch, 67);

    assert!(
        core.apply_intent(StudioIntent::ResizeNotes {
            track_id,
            clip_id,
            note_ids: alloc::vec![note_id],
            delta_duration: Beat(0.12),
        })
        .is_ok()
    );
    let clip = core.state().find_clip(track_id, clip_id).unwrap();
    assert_eq!(clip.notes[0].duration, Beat(1.0));

    assert!(
        core.apply_intent(StudioIntent::SetNoteVelocity {
            track_id,
            clip_id,
            note_ids: alloc::vec![note_id],
            velocity: 120,
        })
        .is_ok()
    );
    assert_eq!(
        core.state().find_clip(track_id, clip_id).unwrap().notes[0].velocity,
        120
    );

    assert!(
        core.apply_intent(StudioIntent::SetNoteExpression {
            track_id,
            clip_id,
            note_id,
            expression_kind: "timbre".into(),
            value: 0.65,
        })
        .is_ok()
    );
    let exprs = &core.state().find_clip(track_id, clip_id).unwrap().notes[0].expressions;
    assert_eq!(exprs.get("timbre").copied(), Some(0.65));

    assert!(
        core.apply_intent(StudioIntent::QuantizeNotes {
            track_id,
            clip_id,
            note_ids: alloc::vec![note_id],
            grid: Beat(0.25),
        })
        .is_ok()
    );
    // 1.12 snapped to 0.25 grid -> 1.0
    assert_eq!(
        core.state().find_clip(track_id, clip_id).unwrap().notes[0].start,
        Beat(1.0)
    );

    assert!(
        core.apply_intent(StudioIntent::DeleteNotes {
            track_id,
            clip_id,
            note_ids: alloc::vec![note_id],
        })
        .is_ok()
    );
    assert_eq!(
        core.state()
            .find_clip(track_id, clip_id)
            .unwrap()
            .notes
            .len(),
        0
    );

    // 4. Rejects
    let bad_euclid = core.apply_intent(StudioIntent::SetDrumEuclid {
        track_id,
        pattern_index: 0,
        voice: 0,
        hits: 4,
        steps: 0, // invalid steps
        rotation: 0,
    });
    assert!(bad_euclid.is_err());
}

#[test]
fn test_sections_domain_mutations_and_rejects() {
    let mut core = setup_test_studio();

    // 1. Add section
    assert!(
        core.apply_intent(StudioIntent::AddSection {
            name: "Intro".into(),
            length_bars: 8.0,
        })
        .is_ok()
    );
    assert_eq!(core.state().sections.len(), 1);
    let sec_id = core.state().sections[0].id;

    // 2. Resize section
    assert!(
        core.apply_intent(StudioIntent::ResizeSection {
            section_id: sec_id,
            new_length_bars: 16.0,
        })
        .is_ok()
    );
    assert_eq!(core.state().find_section(sec_id).unwrap().length_bars, 16.0);

    // 3. Rename section
    assert!(
        core.apply_intent(StudioIntent::RenameSection {
            section_id: sec_id,
            new_name: "Extended Intro".into(),
        })
        .is_ok()
    );
    assert_eq!(
        core.state().find_section(sec_id).unwrap().name,
        "Extended Intro"
    );

    // 4. Duplicate section
    assert!(
        core.apply_intent(StudioIntent::DuplicateSection { section_id: sec_id })
            .is_ok()
    );
    assert_eq!(core.state().sections.len(), 2);

    // 5. Delete section
    assert!(
        core.apply_intent(StudioIntent::DeleteSection { section_id: sec_id })
            .is_ok()
    );
    assert_eq!(core.state().sections.len(), 1);

    // 6. Rejects
    let bad_add = core.apply_intent(StudioIntent::AddSection {
        name: "Zero".into(),
        length_bars: 0.0,
    });
    assert!(bad_add.is_err());

    let bad_sec = core.apply_intent(StudioIntent::ResizeSection {
        section_id: SectionId(9999),
        new_length_bars: 4.0,
    });
    assert!(bad_sec.is_err());
}

#[test]
fn test_live_domain_mutations_and_rejects() {
    let mut core = setup_test_studio();
    let track_id = TrackId(10);

    // 1. Launch clip slot
    assert!(
        core.apply_intent(StudioIntent::LaunchClipSlot {
            track_id,
            slot_index: 0,
        })
        .is_ok()
    );
    let track = core.state().find_track(track_id).unwrap();
    assert!(track.in_session_mode);
    assert_eq!(track.active_clip_slot, Some(0));
    assert!(track.clip_slots[0].is_playing);

    // 2. Stop track
    assert!(
        core.apply_intent(StudioIntent::StopClipTrack { track_id })
            .is_ok()
    );
    let track = core.state().find_track(track_id).unwrap();
    assert_eq!(track.active_clip_slot, None);
    assert!(!track.clip_slots[0].is_playing);

    // 3. Launch scene
    assert!(
        core.apply_intent(StudioIntent::LaunchScene { scene_index: 0 })
            .is_ok()
    );
    let track = core.state().find_track(track_id).unwrap();
    assert!(track.in_session_mode);

    // 4. Scene follow action
    assert!(
        core.apply_intent(StudioIntent::SetSceneFollowAction {
            scene_index: 0,
            action: "next".into(),
            duration_beats: Beat(16.0),
        })
        .is_ok()
    );
    assert!(core.state().scenes[0].follow_action.is_some());

    // 5. Return to arrangement
    assert!(
        core.apply_intent(StudioIntent::ReturnToArrangement {
            track_id: Some(track_id),
        })
        .is_ok()
    );
    let track = core.state().find_track(track_id).unwrap();
    assert!(!track.in_session_mode);

    // 6. Rejects
    let bad_live = core.apply_intent(StudioIntent::LaunchClipSlot {
        track_id: TrackId(9999),
        slot_index: 0,
    });
    assert!(bad_live.is_err());
}

#[test]
fn test_transport_domain_mutations_and_rejects() {
    let mut core = setup_test_studio();

    // 1. Set loop region
    assert!(
        core.apply_intent(StudioIntent::SetLoopRegion {
            start: Beat(4.0),
            end: Beat(12.0),
        })
        .is_ok()
    );
    assert_eq!(core.state().transport.loop_region, (Beat(4.0), Beat(12.0)));

    // 2. Toggle loop
    assert!(
        core.apply_intent(StudioIntent::ToggleLoop {
            enabled: Some(true)
        })
        .is_ok()
    );
    assert!(core.state().transport.loop_enabled);
    assert!(
        core.apply_intent(StudioIntent::ToggleLoop { enabled: None })
            .is_ok()
    );
    assert!(!core.state().transport.loop_enabled);

    // 3. Set tempo BPM
    assert!(
        core.apply_intent(StudioIntent::SetTempoBpm { bpm: 142.5 })
            .is_ok()
    );
    assert_eq!(core.state().transport.bpm, 142.5);

    // 4. Set time signature
    assert!(
        core.apply_intent(StudioIntent::SetTimeSignature {
            numerator: 7,
            denominator: 8,
        })
        .is_ok()
    );
    assert_eq!(core.state().transport.time_signature, (7, 8));

    // 5. Rejects
    let bad_bpm = core.apply_intent(StudioIntent::SetTempoBpm { bpm: 0.0 });
    assert!(bad_bpm.is_err());

    let bad_loop = core.apply_intent(StudioIntent::SetLoopRegion {
        start: Beat(10.0),
        end: Beat(5.0),
    });
    assert!(bad_loop.is_err());

    let bad_sig = core.apply_intent(StudioIntent::SetTimeSignature {
        numerator: 0,
        denominator: 4,
    });
    assert!(bad_sig.is_err());
}

#[test]
fn test_undo_and_redo_full_fidelity() {
    let mut core = setup_test_studio();
    let track_id = TrackId(10);

    let initial_volume = core.state().find_track(track_id).unwrap().volume;
    assert_eq!(initial_volume, Db(0.0));
    assert!(!core.can_undo());
    assert!(!core.can_redo());

    // Mutation 1: Change volume
    assert!(
        core.apply_intent(StudioIntent::SetTrackVolumeDb {
            track_id,
            volume: Db(-9.5),
        })
        .is_ok()
    );
    assert_eq!(core.state().find_track(track_id).unwrap().volume, Db(-9.5));
    assert!(core.can_undo());
    assert_eq!(core.undo_depth(), 1);

    // Mutation 2: Change tempo
    assert!(
        core.apply_intent(StudioIntent::SetTempoBpm { bpm: 174.0 })
            .is_ok()
    );
    assert_eq!(core.state().transport.bpm, 174.0);
    assert_eq!(core.undo_depth(), 2);

    // Undo 1: Reverts tempo back to 120.0
    let undo_res1 = core.undo();
    assert!(undo_res1.is_some());
    assert_eq!(core.state().transport.bpm, 120.0);
    assert_eq!(core.state().find_track(track_id).unwrap().volume, Db(-9.5));
    assert!(core.can_redo());
    assert_eq!(core.redo_depth(), 1);

    // Undo 2: Reverts volume back to 0.0
    let undo_res2 = core.undo();
    assert!(undo_res2.is_some());
    assert_eq!(core.state().find_track(track_id).unwrap().volume, Db(0.0));
    assert!(!core.can_undo());
    assert_eq!(core.redo_depth(), 2);

    // Undo at empty stack returns None
    assert!(core.undo().is_none());

    // Redo 1: Re-applies volume -9.5 dB
    let redo_res1 = core.redo();
    assert!(redo_res1.is_some());
    assert_eq!(core.state().find_track(track_id).unwrap().volume, Db(-9.5));
    assert_eq!(core.state().transport.bpm, 120.0);
    assert!(core.can_undo());
    assert_eq!(core.redo_depth(), 1);

    // Redo 2: Re-applies tempo 174.0 BPM
    let redo_res2 = core.redo();
    assert!(redo_res2.is_some());
    assert_eq!(core.state().transport.bpm, 174.0);
    assert!(!core.can_redo());

    // Redo at empty stack returns None
    assert!(core.redo().is_none());

    // Verify: Applying new intent after undo clears redo stack
    assert!(core.undo().is_some()); // Revert tempo
    assert!(core.can_redo());
    assert!(
        core.apply_intent(StudioIntent::SetTempoBpm { bpm: 90.0 })
            .is_ok()
    );
    assert!(!core.can_redo()); // Redo stack was cleared!
    assert_eq!(core.state().transport.bpm, 90.0);
}

#[test]
fn test_undo_stack_bounded_capacity() {
    let mut core = setup_test_studio();
    let track_id = TrackId(10);
    core.set_max_history(5);

    for i in 1..=10 {
        assert!(
            core.apply_intent(StudioIntent::SetTrackVolumeDb {
                track_id,
                volume: Db(-(i as f32)),
            })
            .is_ok()
        );
    }

    assert_eq!(core.undo_depth(), 5);
    // Can only undo 5 times
    for _ in 0..5 {
        assert!(core.undo().is_some());
    }
    assert!(core.undo().is_none());
}
