//! `M41.4` integration tests for `StudioCore`:
//! 1. `250 ms` same-target continuous gesture coalescing (`SetDeviceParam`, `SetTrackVolumeDb`,
//!    `SetTrackPan`) preventing 60 Hz drags from exhausting the undo stack while preserving
//!    separate undo steps across pauses (`> 250 ms`) and distinct targets.
//! 2. `FastSongUndoEntry` lossless round-tripping of `sections`, `time_signature`, and
//!    `track_automation_lanes_delta` on `song {}` edits.
//! 3. `SetSceneFollowAction` preserving explicit repeat counts (`x4 then #drop`) in `.vs` source.

extern crate alloc;

use alloc::{string::String, vec};

use tona_studio_core::{AutomationLaneState, AutomationPointState, StudioCore};
use tona_studio_protocol::{
    ids::{Beat, Db, Pan, ParamId},
    intent::StudioIntent,
};

#[test]
fn m41_4_gesture_coalescing_coalesces_60hz_drags_within_250ms_and_splits_after_pause() {
    let mut core = StudioCore::new();
    core.open_project_baseline(String::from(
        "bpm: 128\nlead = PolySynth(waveform: #saw).lpf(cutoff: 800hz)\npad = PolySynth(waveform: #triangle)\n#intro 4bars {\n    lead [C4 Eb4 G4 Bb4]\n    pad [C3:1bar]\n}\n",
    ))
    .expect("open baseline");

    let lead_id = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .expect("lead track")
        .id;
    let pad_id = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "pad")
        .expect("pad track")
        .id;
    let lead_dev_id = core
        .state()
        .find_track(lead_id)
        .expect("lead")
        .devices
        .get(1)
        .expect("lead lpf")
        .id;
    let baseline_param = core
        .state()
        .find_device(lead_id, lead_dev_id)
        .expect("lead dev")
        .params
        .get(&ParamId(1))
        .copied();

    // Simulate a 1-second 60 Hz continuous knob drag on `lead` LPF `cutoff` (`ParamId(1)`): 60 frames spaced 16 ms apart.
    for frame in 0_u64..60_u64 {
        let now_ms = 1_000 + frame * 16;
        let hz = 820.0 + (frame as f32) * 30.0;
        core.apply_intent_at(
            StudioIntent::SetDeviceParam {
                track_id: lead_id,
                device_id: lead_dev_id,
                param_id: ParamId(1),
                value: hz,
            },
            now_ms,
        )
        .expect("60 Hz SetDeviceParam frame");
    }

    assert_eq!(
        core.undo_depth(),
        1,
        "60 continuous SetDeviceParam frames spaced 16 ms apart must coalesce into 1 undo step"
    );

    // Pause 300 ms (> 250 ms) and drag lead volume across 30 frames at 16 ms intervals.
    core.advance_gesture_clock_ms(300);
    for frame in 0_u64..30_u64 {
        if frame > 0 {
            core.advance_gesture_clock_ms(16);
        }
        core.apply_intent(StudioIntent::SetTrackVolumeDb {
            track_id: lead_id,
            volume: Db(-0.2 * (frame + 1) as f32),
        })
        .expect("60 Hz SetTrackVolumeDb frame");
    }
    assert_eq!(
        core.undo_depth(),
        2,
        "after >250 ms pause, a 30-frame volume drag must add exactly 1 more undo step"
    );

    // Touching a DIFFERENT target (`pad` pan) immediately starts a separate undo step even within 16 ms.
    core.advance_gesture_clock_ms(16);
    core.apply_intent(StudioIntent::SetTrackPan {
        track_id: pad_id,
        pan: Pan(-0.35),
    })
    .expect("pad pan frame 1");
    core.advance_gesture_clock_ms(16);
    core.apply_intent(StudioIntent::SetTrackPan {
        track_id: pad_id,
        pan: Pan(-0.50),
    })
    .expect("pad pan frame 2");
    assert_eq!(core.undo_depth(), 3);

    // Undo 1 reverts pad pan back to 0.0 in 1 step.
    assert!(core.undo().is_some());
    assert_eq!(
        core.state().find_track(pad_id).expect("pad").pan,
        Pan(0.0),
        "single undo must revert entire pad pan gesture"
    );

    // Undo 2 reverts the entire 30-frame lead volume drag back to 0.0 dB in 1 step.
    assert!(core.undo().is_some());
    assert_eq!(
        core.state().find_track(lead_id).expect("lead").volume,
        Db(0.0),
        "single undo must revert entire 30-frame volume drag"
    );

    // Undo 3 reverts the entire 60-frame cutoff knob drag back to baseline 800 Hz in 1 step.
    assert!(core.undo().is_some());
    let restored_cutoff = core
        .state()
        .find_device(lead_id, lead_dev_id)
        .expect("lead dev")
        .params
        .get(&ParamId(1))
        .copied();
    assert_eq!(restored_cutoff, baseline_param);
    assert!(
        core.state().code_text.contains("800hz"),
        "undo must restore baseline 800hz in code_text, got:\n{}",
        core.state().code_text
    );
    assert!(!core.can_undo());

    // Redo restores the final dragged cutoff value (820 + 59 * 30 = 2590 Hz) in 1 step.
    assert!(core.redo().is_some());
    let redone_cutoff = core
        .state()
        .find_device(lead_id, lead_dev_id)
        .expect("lead dev")
        .params
        .get(&ParamId(1))
        .copied();
    assert_eq!(redone_cutoff, Some(2590.0));
}

#[test]
fn m41_4_fast_song_undo_entry_roundtrips_sections_time_signature_and_automation_lanes() {
    let initial = "\
bpm: 124
meter: 4/4
lead = PolySynth(waveform: #saw, cutoff: 1200hz)
#intro 4bars {
    lead [C4 _ Eb4 _]
}
#drop 8bars {
    lead [G4 Bb4 C5 G4]
}
song {
    1 #intro
    5 #drop
    lead.gain 1: 0.25 5: 0.85
}
";
    let mut core = StudioCore::new();
    core.open_project_baseline(String::from(initial))
        .expect("open baseline");
    assert_eq!(core.state().transport.time_signature, (4, 4));
    assert_eq!(core.state().sections.len(), 2);

    let lead_id = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .expect("lead")
        .id;

    let initial_lanes = vec![AutomationLaneState {
        lane_id: 2,
        points: vec![
            AutomationPointState {
                position: Beat(0.0),
                value: 0.25,
                curve_type: String::from("smooth"),
                tension: 0.0,
            },
            AutomationPointState {
                position: Beat(16.0),
                value: 0.85,
                curve_type: String::from("smooth"),
                tension: 0.0,
            },
        ],
    }];
    core.state_mut()
        .find_track_mut(lead_id)
        .expect("lead mut")
        .automation_lanes
        .clone_from(&initial_lanes);

    // Mutate only the trailing `song {}` block (adding `meter: 3/4` inside `song {}` and deleting point 0).
    let mutated_song = "\
bpm: 124
meter: 4/4
lead = PolySynth(waveform: #saw, cutoff: 1200hz)
#intro 4bars {
    lead [C4 _ Eb4 _]
}
#drop 8bars {
    lead [G4 Bb4 C5 G4]
}
song {
    meter: 3/4
    1 #intro
    lead.gain 5: 0.85
}
";
    let prev_lanes = core
        .state()
        .find_track(lead_id)
        .expect("lead")
        .automation_lanes
        .clone();
    core.apply_code_edit_state_only(String::from(mutated_song))
        .expect("apply song-only edit");
    core.state_mut()
        .find_track_mut(lead_id)
        .expect("lead mut")
        .automation_lanes[0]
        .points
        .remove(0);
    core.attach_track_automation_lanes_undo(lead_id, prev_lanes);

    assert_eq!(core.state().transport.time_signature, (3, 4));
    assert_eq!(
        core.state()
            .find_track(lead_id)
            .expect("lead")
            .automation_lanes[0]
            .points
            .len(),
        1
    );

    // Undo restores `(4, 4)` time signature and both automation points!
    assert!(core.undo().is_some());
    assert_eq!(core.state().transport.time_signature, (4, 4));
    assert_eq!(
        core.state()
            .find_track(lead_id)
            .expect("lead")
            .automation_lanes,
        initial_lanes
    );

    // Redo re-applies `(3, 4)` time signature and 1-point automation lane!
    assert!(core.redo().is_some());
    assert_eq!(core.state().transport.time_signature, (3, 4));
    assert_eq!(
        core.state()
            .find_track(lead_id)
            .expect("lead")
            .automation_lanes[0]
            .points
            .len(),
        1
    );
}

#[test]
fn m41_4_live_scene_follow_action_preserves_repeats_in_source() {
    let mut core = StudioCore::new();
    core.open_project_baseline(String::from(
        "bpm: 128\nlead = PolySynth(waveform: #saw)\n#intro 4bars {\n    lead [C4 Eb4 G4 Bb4]\n}\n#drop 4bars {\n    lead [G4 Bb4 C5 Eb5]\n}\n",
    ))
    .expect("open baseline");

    core.apply_intent(StudioIntent::SetSceneFollowAction {
        scene_index: 0,
        action: String::from("x4 then #drop"),
        duration_beats: Beat(16.0),
    })
    .expect("set scene follow action with repeats");

    let code = &core.state().code_text;
    let norm = code
        .split_whitespace()
        .collect::<alloc::vec::Vec<_>>()
        .join(" ");
    assert!(
        norm.contains("#intro x4 then #drop"),
        "SetSceneFollowAction must preserve x4 repeat count in live block, got:\n{code}"
    );
}
