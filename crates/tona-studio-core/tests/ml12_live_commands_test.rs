//! Comprehensive test suite for ML.12 live console commands (`SPEC.md` §16.2, `TODO_TONALANG.md` §ML.12).

extern crate alloc;

use tona_studio_core::{
    intents::{
        GoTarget, LiveConsoleCommand, LoopTarget, execute_live_command, execute_live_command_str,
        parse_live_command,
    },
    state::{ClipSlotState, MarkerState, SectionState, StudioState, TrackState},
};
use tona_studio_protocol::{
    ids::{Beat, MarkerId, SectionId, TrackId},
    intent::StudioIntent,
};

fn setup_test_state() -> StudioState {
    let mut state = StudioState::new();

    // Set 4/4 meter at 120 bpm
    state.transport.bpm = 120.0;
    state.transport.time_signature = (4, 4);

    // Add tracks: Master (id 1, already in default), Bass (id 2), Drums (id 3)
    let mut bass = TrackState::new(TrackId(2), "bass", "synth");
    bass.clip_slots.push(ClipSlotState {
        slot_index: 0,
        clip_id: None,
        is_playing: false,
    });
    bass.clip_slots.push(ClipSlotState {
        slot_index: 1,
        clip_id: None,
        is_playing: false,
    });
    state.tracks.push(bass);

    let mut drums = TrackState::new(TrackId(3), "drums", "drums");
    drums.clip_slots.push(ClipSlotState {
        slot_index: 0,
        clip_id: None,
        is_playing: false,
    });
    drums.clip_slots.push(ClipSlotState {
        slot_index: 1,
        clip_id: None,
        is_playing: false,
    });
    state.tracks.push(drums);

    // Add sections: #intro (4 bars), #verse (16 bars), #chorus (8 bars), #break (4 bars)
    state
        .sections
        .push(SectionState::new(SectionId(1), "intro", 4.0));
    state
        .sections
        .push(SectionState::new(SectionId(2), "verse", 16.0));
    state
        .sections
        .push(SectionState::new(SectionId(3), "chorus", 8.0));
    state
        .sections
        .push(SectionState::new(SectionId(4), "break", 4.0));

    // Add markers: "Last chorus" at bar 57 downbeat: (57 - 1) * 4 = 224.0 beats
    state
        .markers
        .push(MarkerState::new(MarkerId(1), Beat(224.0), "Last chorus"));
    // "Vocals in" at bar 17 downbeat: (17 - 1) * 4 = 64.0 beats
    state
        .markers
        .push(MarkerState::new(MarkerId(2), Beat(64.0), "Vocals in"));

    state
}

#[test]
fn test_live_console_command_parsing() {
    // 1. Play commands
    assert_eq!(
        parse_live_command("play #drop").unwrap(),
        LiveConsoleCommand::Play {
            track: None,
            section: String::from("drop"),
            morph: None,
            now: false,
        }
    );

    assert_eq!(
        parse_live_command("play #drop now").unwrap(),
        LiveConsoleCommand::Play {
            track: None,
            section: String::from("drop"),
            morph: None,
            now: true,
        }
    );

    assert_eq!(
        parse_live_command("play #drop morph: 4.bars").unwrap(),
        LiveConsoleCommand::Play {
            track: None,
            section: String::from("drop"),
            morph: Some(String::from("4.bars")),
            now: false,
        }
    );

    assert_eq!(
        parse_live_command("play #drop now morph: 2.bars").unwrap(),
        LiveConsoleCommand::Play {
            track: None,
            section: String::from("drop"),
            morph: Some(String::from("2.bars")),
            now: true,
        }
    );

    assert_eq!(
        parse_live_command("play bass #drop").unwrap(),
        LiveConsoleCommand::Play {
            track: Some(String::from("bass")),
            section: String::from("drop"),
            morph: None,
            now: false,
        }
    );

    assert_eq!(
        parse_live_command("play bass #drop now").unwrap(),
        LiveConsoleCommand::Play {
            track: Some(String::from("bass")),
            section: String::from("drop"),
            morph: None,
            now: true,
        }
    );

    // 2. Stop commands
    assert_eq!(
        parse_live_command("stop").unwrap(),
        LiveConsoleCommand::Stop { track: None }
    );
    assert_eq!(
        parse_live_command("stop bass").unwrap(),
        LiveConsoleCommand::Stop {
            track: Some(String::from("bass"))
        }
    );

    // 3. Go commands
    assert_eq!(
        parse_live_command("go 49").unwrap(),
        LiveConsoleCommand::Go {
            target: GoTarget::Bar(49),
            now: false,
        }
    );
    assert_eq!(
        parse_live_command("go 49 now").unwrap(),
        LiveConsoleCommand::Go {
            target: GoTarget::Bar(49),
            now: true,
        }
    );
    assert_eq!(
        parse_live_command("go 17.3").unwrap(),
        LiveConsoleCommand::Go {
            target: GoTarget::BarBeat(17, 3),
            now: false,
        }
    );
    assert_eq!(
        parse_live_command("go #chorus").unwrap(),
        LiveConsoleCommand::Go {
            target: GoTarget::Section(String::from("chorus")),
            now: false,
        }
    );
    assert_eq!(
        parse_live_command("go \"Last chorus\"").unwrap(),
        LiveConsoleCommand::Go {
            target: GoTarget::Marker(String::from("Last chorus")),
            now: false,
        }
    );
    assert_eq!(
        parse_live_command("go \"Last chorus\" now").unwrap(),
        LiveConsoleCommand::Go {
            target: GoTarget::Marker(String::from("Last chorus")),
            now: true,
        }
    );

    // 4. Loop commands
    assert_eq!(
        parse_live_command("loop #break").unwrap(),
        LiveConsoleCommand::Loop {
            target: LoopTarget::Section(String::from("break")),
        }
    );
    assert_eq!(
        parse_live_command("loop 49..57").unwrap(),
        LiveConsoleCommand::Loop {
            target: LoopTarget::Range(49.0, 57.0),
        }
    );
    assert_eq!(
        parse_live_command("loop off").unwrap(),
        LiveConsoleCommand::Loop {
            target: LoopTarget::Off,
        }
    );

    // 5. Back command
    assert_eq!(
        parse_live_command("back").unwrap(),
        LiveConsoleCommand::Back
    );

    // 6. Record commands
    assert_eq!(
        parse_live_command("record").unwrap(),
        LiveConsoleCommand::Record { enabled: true }
    );
    assert_eq!(
        parse_live_command("record off").unwrap(),
        LiveConsoleCommand::Record { enabled: false }
    );
}

#[test]
fn test_jumping_to_marker_downbeat() {
    let mut state = setup_test_state();

    // Verify jumping to marker downbeat: `go "Last chorus"` resolves to marker bar position (224.0 beats)
    let res = execute_live_command_str(&mut state, "go \"Last chorus\"");
    assert!(res.is_ok(), "Failed to execute go marker: {res:?}");
    assert_eq!(state.transport.playhead, Beat(224.0));

    // Also test "Vocals in" (64.0 beats = bar 17 downbeat)
    let res2 = execute_live_command_str(&mut state, "go \"Vocals in\"");
    assert!(res2.is_ok(), "Failed to execute go marker: {res2:?}");
    assert_eq!(state.transport.playhead, Beat(64.0));
}

#[test]
fn test_live_console_command_executions() {
    let mut state = setup_test_state();

    // 1. Play scene: play #intro (scene 0)
    let cmd = parse_live_command("play #intro").unwrap();
    let res = execute_live_command(&mut state, &cmd);
    assert!(res.is_ok());
    let bass = state.tracks.iter().find(|t| t.name == "bass").unwrap();
    assert!(bass.in_session_mode);
    assert_eq!(bass.active_clip_slot, Some(0));

    // 2. Play single track slot: play bass #verse (scene 1)
    let res = execute_live_command_str(&mut state, "play bass #verse");
    assert!(res.is_ok());
    let bass = state.tracks.iter().find(|t| t.name == "bass").unwrap();
    assert_eq!(bass.active_clip_slot, Some(1));
    // Drums should still be in slot 0
    let drums = state.tracks.iter().find(|t| t.name == "drums").unwrap();
    assert_eq!(drums.active_clip_slot, Some(0));

    // 3. Stop single track: stop bass
    let res = execute_live_command_str(&mut state, "stop bass");
    assert!(res.is_ok());
    let bass = state.tracks.iter().find(|t| t.name == "bass").unwrap();
    assert_eq!(bass.active_clip_slot, None);
    let drums = state.tracks.iter().find(|t| t.name == "drums").unwrap();
    assert_eq!(drums.active_clip_slot, Some(0));

    // 4. Stop all: stop
    let res = execute_live_command_str(&mut state, "stop");
    assert!(res.is_ok());
    let drums = state.tracks.iter().find(|t| t.name == "drums").unwrap();
    assert_eq!(drums.active_clip_slot, None);

    // 5. Go bar: go 49 -> (49 - 1) * 4 = 192.0 beats
    let res = execute_live_command_str(&mut state, "go 49");
    assert!(res.is_ok());
    assert_eq!(state.transport.playhead, Beat(192.0));

    // 6. Go bar.beat: go 17.3 -> (17 - 1) * 4 + (3 - 1) = 66.0 beats
    let res = execute_live_command_str(&mut state, "go 17.3");
    assert!(res.is_ok());
    assert_eq!(state.transport.playhead, Beat(66.0));

    // 7. Go section: go #chorus -> intro (4 bars) + verse (16 bars) = 20 bars = 80.0 beats
    let res = execute_live_command_str(&mut state, "go #chorus");
    assert!(res.is_ok());
    assert_eq!(state.transport.playhead, Beat(80.0));

    // 8. Loop range: loop 49..57 -> 192.0..224.0 beats
    let res = execute_live_command_str(&mut state, "loop 49..57");
    assert!(res.is_ok());
    assert!(state.transport.loop_enabled);
    assert_eq!(state.transport.loop_region, (Beat(192.0), Beat(224.0)));

    // 9. Loop section: loop #break -> intro(4) + verse(16) + chorus(8) = 28 bars = 112.0 beats..128.0 beats
    let res = execute_live_command_str(&mut state, "loop #break");
    assert!(res.is_ok());
    assert!(state.transport.loop_enabled);
    assert_eq!(state.transport.loop_region, (Beat(112.0), Beat(128.0)));

    // 10. Loop off
    let res = execute_live_command_str(&mut state, "loop off");
    assert!(res.is_ok());
    assert!(!state.transport.loop_enabled);

    // 11. Back: return all tracks to arrangement
    let res = execute_live_command_str(&mut state, "play #intro");
    assert!(res.is_ok());
    assert!(state.tracks.iter().any(|t| t.in_session_mode));
    let res = execute_live_command_str(&mut state, "back");
    assert!(res.is_ok());
    for t in &state.tracks {
        assert!(!t.in_session_mode);
        assert_eq!(t.active_clip_slot, None);
    }

    // 12. Record toggle
    let res = execute_live_command_str(&mut state, "record");
    assert!(res.is_ok());
    let res = execute_live_command_str(&mut state, "record off");
    assert!(res.is_ok());
}

#[test]
fn test_live_console_command_mapping_to_studio_intent() {
    let state = setup_test_state();

    // Play #intro -> LaunchScene { scene_index: 0 }
    let cmd = parse_live_command("play #intro").unwrap();
    assert_eq!(
        cmd.to_studio_intent(&state),
        Some(StudioIntent::LaunchScene { scene_index: 0 })
    );

    // Play bass #verse -> LaunchClipSlot { track_id: TrackId(2), slot_index: 1 }
    let cmd = parse_live_command("play bass #verse").unwrap();
    assert_eq!(
        cmd.to_studio_intent(&state),
        Some(StudioIntent::LaunchClipSlot {
            track_id: TrackId(2),
            slot_index: 1,
        })
    );

    // Stop bass -> StopClipTrack { track_id: TrackId(2) }
    let cmd = parse_live_command("stop bass").unwrap();
    assert_eq!(
        cmd.to_studio_intent(&state),
        Some(StudioIntent::StopClipTrack {
            track_id: TrackId(2)
        })
    );

    // Loop 49..57 -> SetLoopRegion
    let cmd = parse_live_command("loop 49..57").unwrap();
    assert_eq!(
        cmd.to_studio_intent(&state),
        Some(StudioIntent::SetLoopRegion {
            start: Beat(192.0),
            end: Beat(224.0),
        })
    );

    // Loop off -> ToggleLoop { enabled: Some(false) }
    let cmd = parse_live_command("loop off").unwrap();
    assert_eq!(
        cmd.to_studio_intent(&state),
        Some(StudioIntent::ToggleLoop {
            enabled: Some(false)
        })
    );

    // Back -> ReturnToArrangement { track_id: None }
    let cmd = parse_live_command("back").unwrap();
    assert_eq!(
        cmd.to_studio_intent(&state),
        Some(StudioIntent::ReturnToArrangement { track_id: None })
    );
}
