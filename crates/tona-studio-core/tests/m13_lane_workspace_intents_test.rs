use tona_studio_core::{StudioState, reduce_intent};
use tona_studio_protocol::{
    ids::{Beat, ClipId, Db, DeviceId, ParamId, TrackId},
    intent::StudioIntent,
};

const MULTI_LANE_FIXTURE: &str = "\
bpm: 128
root: C3
scale: #minor

kick = Drum(#kick, punch: 0.85)
bass = PolySynth(waveform: #saw, cutoff: 800hz, decay: 220ms)
lead = PolySynth(waveform: #square, cutoff: 1200hz, decay: 180ms)

mix {
    kick -2db
    bass -3.5db pan: 0.0
    lead -4db pan: 0.1
}

#intro 4bars {
    kick [x _ _ _ x _ _ _ x _ _ _ x _ _ _]
    bass [C2 _ G2 _]
    lead [C4 _ Eb4 _]
}

song {
    #intro
}
";

fn state_from_fixture(source: &str) -> StudioState {
    let mut state = StudioState::new();
    reduce_intent(
        &mut state,
        StudioIntent::EditCodeText {
            new_text: String::from(source),
        },
    )
    .expect("EditCodeText should initialize fixture state");
    state
}

/// 1-based registry `ParamId` of `param` on `module`, derived from the engine registry.
fn registry_param_id(module: &str, param: &str) -> ParamId {
    let schema = tonalang::lens::module_param_schema(module).expect("registered module");
    let index = schema
        .iter()
        .position(|entry| entry.name == param)
        .unwrap_or_else(|| panic!("'{param}' in {module} schema: {schema:?}"));
    ParamId(u16::try_from(index + 1).expect("small schema"))
}

#[test]
fn move_clip_on_bass_modifies_only_tracks_bass_vs() {
    let mut state = state_from_fixture(MULTI_LANE_FIXTURE);
    let before_files = state.workspace_files();
    let before_main = before_files.get("main.tona").expect("main.tona").clone();
    let before_kick = before_files
        .get("tracks/kick.tona")
        .expect("tracks/kick.tona")
        .clone();
    let before_lead = before_files
        .get("tracks/lead.tona")
        .expect("tracks/lead.tona")
        .clone();
    let before_bass = before_files
        .get("tracks/bass.tona")
        .expect("tracks/bass.tona")
        .clone();

    let bass_track = state
        .tracks
        .iter()
        .find(|t| t.name == "bass")
        .expect("bass track");
    let bass_track_id: TrackId = bass_track.id;
    let bass_clip_id: ClipId = bass_track.clips.first().expect("bass clip").id;

    reduce_intent(
        &mut state,
        StudioIntent::MoveClip {
            track_id: bass_track_id,
            clip_id: bass_clip_id,
            new_start: Beat(4.0),
            target_track_id: None,
        },
    )
    .expect("MoveClip on bass should succeed");

    let after_files = state.workspace_files();
    assert_eq!(
        after_files.get("main.tona").expect("main.tona"),
        &before_main,
        "main.tona must remain byte-for-byte identical after single-lane MoveClip"
    );
    assert_eq!(
        after_files
            .get("tracks/kick.tona")
            .expect("tracks/kick.tona"),
        &before_kick,
        "tracks/kick.tona must remain byte-for-byte identical after single-lane MoveClip on bass"
    );
    assert_eq!(
        after_files
            .get("tracks/lead.tona")
            .expect("tracks/lead.tona"),
        &before_lead,
        "tracks/lead.tona must remain byte-for-byte identical after single-lane MoveClip on bass"
    );
    assert_ne!(
        after_files
            .get("tracks/bass.tona")
            .expect("tracks/bass.tona"),
        &before_bass,
        "tracks/bass.tona must reflect the MoveClip edit"
    );
    assert_eq!(
        state.last_changed_files,
        vec![String::from("tracks/bass.tona")]
    );
}

#[test]
fn single_lane_mix_and_device_edits_modify_only_target_lane_file() {
    let mut state = state_from_fixture(MULTI_LANE_FIXTURE);
    let before_files = state.workspace_files();
    let before_main = before_files.get("main.tona").expect("main.tona").clone();
    let before_kick = before_files
        .get("tracks/kick.tona")
        .expect("tracks/kick.tona")
        .clone();
    let before_lead = before_files
        .get("tracks/lead.tona")
        .expect("tracks/lead.tona")
        .clone();

    let bass_track = state
        .tracks
        .iter()
        .find(|t| t.name == "bass")
        .expect("bass track")
        .clone();
    let bass_track_id: TrackId = bass_track.id;

    reduce_intent(
        &mut state,
        StudioIntent::SetTrackVolumeDb {
            track_id: bass_track_id,
            volume: Db(-7.5),
        },
    )
    .expect("SetTrackVolumeDb on bass should succeed");

    let after_mix_files = state.workspace_files();
    assert_eq!(
        after_mix_files.get("main.tona").expect("main.tona"),
        &before_main
    );
    assert_eq!(
        after_mix_files
            .get("tracks/kick.tona")
            .expect("tracks/kick.tona"),
        &before_kick
    );
    assert_eq!(
        after_mix_files
            .get("tracks/lead.tona")
            .expect("tracks/lead.tona"),
        &before_lead
    );
    assert!(
        after_mix_files
            .get("tracks/bass.tona")
            .expect("tracks/bass.tona")
            .contains("-7.5db")
    );
    assert_eq!(
        state.last_changed_files,
        vec![String::from("tracks/bass.tona")]
    );

    if let Some(dev) = bass_track.devices.first() {
        let device_id: DeviceId = dev.id;
        let param_id: ParamId = registry_param_id("PolySynth", "cutoff");
        reduce_intent(
            &mut state,
            StudioIntent::SetDeviceParam {
                track_id: bass_track_id,
                device_id,
                param_id,
                value: 1500.0,
            },
        )
        .expect("SetDeviceParam on bass should succeed");

        let after_dev_files = state.workspace_files();
        assert_eq!(
            after_dev_files.get("main.tona").expect("main.tona"),
            &before_main
        );
        assert_eq!(
            after_dev_files
                .get("tracks/kick.tona")
                .expect("tracks/kick.tona"),
            &before_kick
        );
        assert_eq!(
            after_dev_files
                .get("tracks/lead.tona")
                .expect("tracks/lead.tona"),
            &before_lead
        );
        let bass_src = after_dev_files
            .get("tracks/bass.tona")
            .expect("tracks/bass.tona");
        assert!(
            bass_src.contains("1.5khz"),
            "Expected canonical 1.5khz in tracks/bass.tona, got:\n{bass_src}"
        );
        assert_eq!(
            state.last_changed_files,
            vec![String::from("tracks/bass.tona")]
        );
    }
}

#[test]
fn add_rename_delete_and_reorder_track_route_through_workspace_lanes() {
    let mut state = state_from_fixture(MULTI_LANE_FIXTURE);
    let before_kick = state
        .workspace_files()
        .get("tracks/kick.tona")
        .expect("tracks/kick.tona")
        .clone();
    let before_bass = state
        .workspace_files()
        .get("tracks/bass.tona")
        .expect("tracks/bass.tona")
        .clone();
    let before_lead = state
        .workspace_files()
        .get("tracks/lead.tona")
        .expect("tracks/lead.tona")
        .clone();

    // 1. ReorderTrack modifies only main.tona (`use "tracks/..."` order) and leaves tracks/*.tona intact.
    let lead_id = state
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .expect("lead")
        .id;
    reduce_intent(
        &mut state,
        StudioIntent::ReorderTrack {
            track_id: lead_id,
            new_index: 0,
        },
    )
    .expect("ReorderTrack should succeed");

    let after_reorder = state.workspace_files();
    assert_eq!(
        after_reorder
            .get("tracks/kick.tona")
            .expect("tracks/kick.tona"),
        &before_kick
    );
    assert_eq!(
        after_reorder
            .get("tracks/bass.tona")
            .expect("tracks/bass.tona"),
        &before_bass
    );
    assert_eq!(
        after_reorder
            .get("tracks/lead.tona")
            .expect("tracks/lead.tona"),
        &before_lead
    );
    assert!(
        after_reorder.get("main.tona").expect("main.tona").contains(
            "use \"tracks/lead.tona\"\nuse \"tracks/kick.tona\"\nuse \"tracks/bass.tona\""
        )
    );
    assert_eq!(state.last_changed_files, vec![String::from("main.tona")]);

    // 2. AddTrack creates `tracks/arp_synth.tona` and registers `arp_synth` in `main.tona`.
    reduce_intent(
        &mut state,
        StudioIntent::AddTrack {
            name: String::from("arp_synth"),
            track_type: String::from("PolySynth"),
        },
    )
    .expect("AddTrack should succeed");
    let after_add = state.workspace_files();
    assert!(after_add.contains_key("tracks/arp_synth.tona"));
    assert!(
        after_add
            .get("main.tona")
            .expect("main.tona")
            .contains("arp_synth")
    );

    // 3. RenameTrack renames `tracks/arp_synth.tona` -> `tracks/acid_arp.tona`.
    let arp_id = state
        .tracks
        .iter()
        .find(|t| t.name == "arp_synth")
        .expect("arp_synth")
        .id;
    reduce_intent(
        &mut state,
        StudioIntent::RenameTrack {
            track_id: arp_id,
            name: String::from("acid_arp"),
        },
    )
    .expect("RenameTrack should succeed");
    let after_rename = state.workspace_files();
    assert!(!after_rename.contains_key("tracks/arp_synth.tona"));
    assert!(after_rename.contains_key("tracks/acid_arp.tona"));
    assert!(
        after_rename
            .get("tracks/acid_arp.tona")
            .expect("tracks/acid_arp.tona")
            .contains("acid_arp = PolySynth")
    );

    // 4. DeleteTrack removes `tracks/acid_arp.tona` and leaves other lanes intact.
    reduce_intent(&mut state, StudioIntent::DeleteTrack { track_id: arp_id })
        .expect("DeleteTrack should succeed");
    let after_delete = state.workspace_files();
    assert!(!after_delete.contains_key("tracks/acid_arp.tona"));
    assert!(after_delete.contains_key("tracks/kick.tona"));
    assert!(after_delete.contains_key("tracks/bass.tona"));
    assert!(after_delete.contains_key("tracks/lead.tona"));
}
