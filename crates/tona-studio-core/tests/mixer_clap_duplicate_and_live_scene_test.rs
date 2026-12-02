//! Regression tests for `StudioCore` drum-clap vs `.clap` plugin resolution,
//! full-fidelity `DuplicateTrack`, and unknown live `#section` rejection.

use tona_studio_core::{
    StudioCore,
    intents::live::{execute_live_command_str, parse_live_command},
    state::SectionState,
};
use tona_studio_protocol::{
    ids::{SectionId, TrackId},
    intent::StudioIntent,
};

const TEST_SONG_SOURCE: &str = "\
bpm: 126
lead = PolySynth(waveform: #saw, cutoff: 1850hz, res: 0.42).chorus(depth: 0.35).delay(time: 0.375, mix: 0.25)

mix {
    lead: -4.5db pan: -0.2
}

#intro 4bars {
    lead [C4 E4 G4 B4]
}

#chorus 4bars {
    lead [F4 A4 C5 E5]
}

song {
    #intro
    #chorus
    lead 1 #intro
}
";

#[test]
fn add_track_resolves_clap_and_handclap_to_drum_and_explicit_clap_plugin_to_clap() {
    let mut core = StudioCore::new();
    let load = core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(
            r#"bpm: 124
kick = Drum(#kick)
#intro 4bars {
    kick [x _ _ _]
}
song {
    #intro
}
"#,
        ),
    });
    assert!(load.is_ok(), "initial script load must succeed: {load:?}");

    let add_clap = core.apply_intent(StudioIntent::AddTrack {
        name: String::from("Clap"),
        track_type: String::from("drum"),
    });
    assert!(
        add_clap.is_ok(),
        "adding Clap drum track must succeed: {add_clap:?}"
    );
    assert!(
        !core.state.code_text.contains("Clap("),
        "drum track 'Clap' must never spawn external Clap(...) plugin, got:\n{}",
        core.state.code_text
    );
    assert!(
        core.state.code_text.contains("clap = Drum("),
        "drum track 'Clap' must spawn Drum(...), got:\n{}",
        core.state.code_text
    );

    let add_handclap = core.apply_intent(StudioIntent::AddTrack {
        name: String::from("Handclap"),
        track_type: String::from("instrument"),
    });
    assert!(
        add_handclap.is_ok(),
        "adding Handclap track must succeed: {add_handclap:?}"
    );
    assert!(
        !core.state.code_text.contains("Clap("),
        "track 'Handclap' must resolve to Drum, not external Clap(...) plugin, got:\n{}",
        core.state.code_text
    );
    assert!(
        core.state.code_text.contains("handclap = Drum("),
        "track 'Handclap' must spawn Drum(...), got:\n{}",
        core.state.code_text
    );

    // Explicit plugin track_type and `.clap` path must still spawn external Clap(...) plugin.
    let add_plugin = core.apply_intent(StudioIntent::AddTrack {
        name: String::from("PadHost"),
        track_type: String::from("clap_plugin"),
    });
    assert!(
        add_plugin.is_ok(),
        "adding explicit clap_plugin track must succeed: {add_plugin:?}"
    );
    assert!(
        core.state.code_text.contains("Clap("),
        "explicit clap_plugin track_type must spawn Clap(...), got:\n{}",
        core.state.code_text
    );

    let mut suffix_core = StudioCore::new();
    let suffix_load = suffix_core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(
            r#"bpm: 120
kick = Drum(#kick)
#intro 4bars {
    kick [x _ _ _]
}
song {
    #intro
}
"#,
        ),
    });
    assert!(suffix_load.is_ok());
    let add_suffix = suffix_core.apply_intent(StudioIntent::AddTrack {
        name: String::from("SynthLead.clap"),
        track_type: String::from("instrument"),
    });
    assert!(
        add_suffix.is_ok(),
        "adding .clap suffix track must succeed: {add_suffix:?}"
    );
    assert!(
        suffix_core.state.code_text.contains("Clap("),
        ".clap suffix must spawn Clap(...), got:\n{}",
        suffix_core.state.code_text
    );
}

#[test]
fn duplicate_track_preserves_synth_params_fx_chain_patterns_mix_and_song_clips() {
    let mut core = StudioCore::new();
    let load = core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(TEST_SONG_SOURCE),
    });
    assert!(load.is_ok(), "script load must succeed: {load:?}");

    let lead_id: TrackId = core
        .state
        .tracks
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case("lead"))
        .expect("lead track must exist after UpdateCodeText")
        .id;

    let dup = core.apply_intent(StudioIntent::DuplicateTrack { track_id: lead_id });
    assert!(dup.is_ok(), "DuplicateTrack must succeed: {dup:?}");

    let code = &core.state.code_text;
    assert!(
        code.contains("lead_2 = PolySynth(waveform: #saw, cutoff: 1850hz, res: 0.42).chorus(depth: 0.35).delay(time: 0.375, mix: 0.25)"),
        "duplicated track must preserve full synth params and FX chain, got:\n{code}"
    );
    assert!(
        code.contains("lead_2: -4.5db pan: -0.2") || code.contains("lead_2: -4.5db pan: -0.2"),
        "duplicated track must preserve mix row gain & pan, got:\n{code}"
    );
    assert!(
        code.contains("lead_2 [C4 E4 G4 B4]") && code.contains("lead_2 [F4 A4 C5 E5]"),
        "duplicated track must preserve section patterns in #intro and #chorus, got:\n{code}"
    );
    assert!(
        code.contains("lead_2 1 #intro"),
        "duplicated track must preserve song arrangement clip rows, got:\n{code}"
    );
}

#[test]
fn unknown_live_section_is_rejected_with_not_found_instead_of_launching_scene_zero() {
    let mut core = StudioCore::new();
    let add = core.apply_intent(StudioIntent::AddTrack {
        name: String::from("bass"),
        track_type: String::from("synth"),
    });
    assert!(add.is_ok());
    core.state.sections.push(SectionState {
        id: SectionId(1),
        name: String::from("intro"),
        length_bars: 4.0,
    });
    core.state.sections.push(SectionState {
        id: SectionId(2),
        name: String::from("drop"),
        length_bars: 8.0,
    });

    // Known section #drop launches scene 1.
    let ok_drop = execute_live_command_str(&mut core.state, "play #drop");
    assert!(ok_drop.is_ok(), "known #drop must launch: {ok_drop:?}");
    let bass = core
        .state
        .tracks
        .iter()
        .find(|t| t.name == "bass")
        .expect("bass track");
    assert_eq!(bass.active_clip_slot, Some(1));

    // Unknown section #does_not_exist must return 404 Reject::not_found and NEVER jump back to scene 0!
    let err_scene = execute_live_command_str(&mut core.state, "play #does_not_exist")
        .expect_err("unknown #section must be rejected");
    assert_eq!(err_scene.code, 404);
    let bass_after = core
        .state
        .tracks
        .iter()
        .find(|t| t.name == "bass")
        .expect("bass track");
    assert_eq!(
        bass_after.active_clip_slot,
        Some(1),
        "rejected unknown scene launch must not silently switch active_clip_slot to scene 0"
    );

    // Track-scoped unknown section must also return 404 and map to_studio_intent -> None.
    let err_slot = execute_live_command_str(&mut core.state, "play bass #missing_part")
        .expect_err("unknown track slot #section must be rejected");
    assert_eq!(err_slot.code, 404);

    let parsed_unknown = parse_live_command("play #does_not_exist").expect("valid syntax");
    assert_eq!(parsed_unknown.to_studio_intent(&core.state), None);
}
