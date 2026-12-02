use tona_studio_core::{StudioState, intents::reduce_intent, slices::extract_all_slices};
use tona_studio_protocol::{
    ids::{Beat, Db, MarkerId, ParamId, SliceVersion, TrackId},
    intent::StudioIntent,
    serialize_postcard,
    server::StudioSlice,
};

#[test]
fn test_set_device_param_scrubbing_emits_devices_and_workspace_slices() {
    let mut state = StudioState::default();
    let track_id = TrackId(1);
    let device_id = state.next_device_id();

    // Insert a device first
    reduce_intent(
        &mut state,
        StudioIntent::InsertDevice {
            track_id,
            device_id: Some(device_id),
            device_type: String::from("synth"),
            slot_index: 0,
        },
    )
    .expect("Failed to insert device");

    let initial_versions = state.slice_versions;
    assert_eq!(initial_versions.devices, SliceVersion(2));
    assert_eq!(initial_versions.workspace, SliceVersion(1));
    assert_eq!(initial_versions.arrangement, SliceVersion(1));
    assert_eq!(initial_versions.tracks_mixer, SliceVersion(1));
    assert_eq!(initial_versions.pattern_editor, SliceVersion(1));
    assert_eq!(initial_versions.live, SliceVersion(1));
    assert_eq!(initial_versions.transport, SliceVersion(1));
    assert_eq!(initial_versions.collab, SliceVersion(1));
    assert_eq!(initial_versions.agent_chat, SliceVersion(1));
    assert_eq!(initial_versions.preferences, SliceVersion(1));

    // Scrub device knob parameter
    let delta = reduce_intent(
        &mut state,
        StudioIntent::SetDeviceParam {
            track_id,
            device_id,
            param_id: ParamId(42),
            value: 0.73,
        },
    )
    .expect("Failed to set device param");

    // 1. Verify changed_slices contains exactly Devices and Workspace slices
    assert_eq!(delta.changed_slices.len(), 2);
    let has_devices = delta
        .changed_slices
        .iter()
        .any(|s| matches!(s, StudioSlice::Devices(_)));
    let has_workspace = delta
        .changed_slices
        .iter()
        .any(|s| matches!(s, StudioSlice::Workspace(_)));
    assert!(
        has_devices,
        "delta.changed_slices must contain DevicesSlice"
    );
    assert!(
        has_workspace,
        "delta.changed_slices must contain WorkspaceSlice"
    );

    // 2. Verify only devices and workspace slice versions bumped
    assert_eq!(state.slice_versions.devices, SliceVersion(3));
    assert_eq!(state.slice_versions.workspace, SliceVersion(2));
    assert_eq!(
        state.slice_versions.arrangement,
        initial_versions.arrangement
    );
    assert_eq!(
        state.slice_versions.tracks_mixer,
        initial_versions.tracks_mixer
    );
    assert_eq!(
        state.slice_versions.pattern_editor,
        initial_versions.pattern_editor
    );
    assert_eq!(state.slice_versions.live, initial_versions.live);
    assert_eq!(state.slice_versions.transport, initial_versions.transport);
    assert_eq!(state.slice_versions.collab, initial_versions.collab);
    assert_eq!(state.slice_versions.agent_chat, initial_versions.agent_chat);
    assert_eq!(
        state.slice_versions.preferences,
        initial_versions.preferences
    );

    // 3. Verify payload sizes < 2048 bytes (2 KB)
    let json_bytes = serde_json::to_vec(&delta).expect("Serialization to JSON failed");
    assert!(
        json_bytes.len() < 2048,
        "JSON payload size must be < 2048 bytes, was {} bytes",
        json_bytes.len()
    );

    let postcard_bytes = serialize_postcard(&delta).expect("Serialization to postcard failed");
    assert!(
        postcard_bytes.len() < 2048,
        "Postcard payload size must be < 2048 bytes, was {} bytes",
        postcard_bytes.len()
    );
}

#[test]
fn test_all_slices_granular_emission_and_monotonicity() {
    let mut state = StudioState::default();
    let track_id = TrackId(1);

    // 1. Timeline intent -> ArrangementSlice
    let initial_arrangement_version = state.slice_versions.arrangement;
    let delta_timeline = reduce_intent(
        &mut state,
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(101)),
            position: Beat(4.0),
            label: String::from("Chorus"),
            color_hex: None,
        },
    )
    .expect("UpsertMarker failed");

    assert_eq!(delta_timeline.changed_slices.len(), 1);
    assert!(matches!(
        delta_timeline.changed_slices[0],
        StudioSlice::Arrangement(_)
    ));
    assert_eq!(
        state.slice_versions.arrangement,
        SliceVersion(initial_arrangement_version.0 + 1)
    );

    // 2. Mixer intent -> TracksMixerSlice
    let initial_mixer_version = state.slice_versions.tracks_mixer;
    let delta_mixer = reduce_intent(
        &mut state,
        StudioIntent::SetTrackVolumeDb {
            track_id,
            volume: Db(-3.5),
        },
    )
    .expect("SetTrackVolumeDb failed");

    assert_eq!(delta_mixer.changed_slices.len(), 1);
    assert!(matches!(
        delta_mixer.changed_slices[0],
        StudioSlice::TracksMixer(_)
    ));
    assert_eq!(
        state.slice_versions.tracks_mixer,
        SliceVersion(initial_mixer_version.0 + 1)
    );

    // 3. PatternEditor intent -> PatternEditorSlice
    let initial_pattern_version = state.slice_versions.pattern_editor;
    let delta_pattern = reduce_intent(
        &mut state,
        StudioIntent::ToggleDrumStep {
            track_id,
            pattern_index: 0,
            voice: 0,
            step: 0,
        },
    )
    .expect("ToggleDrumStep failed");

    assert_eq!(delta_pattern.changed_slices.len(), 1);
    assert!(matches!(
        delta_pattern.changed_slices[0],
        StudioSlice::PatternEditor(_)
    ));
    assert_eq!(
        state.slice_versions.pattern_editor,
        SliceVersion(initial_pattern_version.0 + 1)
    );

    // 4. Live intent -> LiveSlice
    let initial_live_version = state.slice_versions.live;
    let delta_live = reduce_intent(&mut state, StudioIntent::LaunchScene { scene_index: 0 })
        .expect("LaunchScene failed");

    assert_eq!(delta_live.changed_slices.len(), 1);
    assert!(matches!(delta_live.changed_slices[0], StudioSlice::Live(_)));
    assert_eq!(
        state.slice_versions.live,
        SliceVersion(initial_live_version.0 + 1)
    );

    // 5. Transport intent -> TransportSlice
    let initial_transport_version = state.slice_versions.transport;
    let delta_transport = reduce_intent(&mut state, StudioIntent::SetTempoBpm { bpm: 128.0 })
        .expect("SetTempoBpm failed");

    assert_eq!(delta_transport.changed_slices.len(), 1);
    assert!(matches!(
        delta_transport.changed_slices[0],
        StudioSlice::Transport(_)
    ));
    assert_eq!(
        state.slice_versions.transport,
        SliceVersion(initial_transport_version.0 + 1)
    );

    // 6. Code intent -> WorkspaceSlice + TransportSlice (synced from bpm/meter)
    let initial_workspace_version = state.slice_versions.workspace;
    let delta_code = reduce_intent(
        &mut state,
        StudioIntent::EditCodeText {
            new_text: String::from(
                r#"bpm: 128
track master {}"#,
            ),
        },
    )
    .expect("EditCodeText failed");

    assert_eq!(delta_code.changed_slices.len(), 2);
    assert!(matches!(
        delta_code.changed_slices[0],
        StudioSlice::Workspace(_)
    ));
    assert!(matches!(
        delta_code.changed_slices[1],
        StudioSlice::Transport(_)
    ));
    assert_eq!(
        state.slice_versions.workspace,
        SliceVersion(initial_workspace_version.0 + 1)
    );
}

#[test]
fn test_extract_all_10_slices_and_roundtrip() {
    let mut state = StudioState::default();
    state.code_text = String::from("let x = 42;");
    state.theme = String::from("cyberpunk");

    let slices = extract_all_slices(&state);
    assert_eq!(slices.len(), 10);

    let mut found_workspace = false;
    let mut found_arrangement = false;
    let mut found_mixer = false;
    let mut found_devices = false;
    let mut found_pattern = false;
    let mut found_live = false;
    let mut found_transport = false;
    let mut found_collab = false;
    let mut found_agent = false;
    let mut found_preferences = false;

    for slice in &slices {
        match slice {
            StudioSlice::Workspace(w) => {
                found_workspace = true;
                assert_eq!(w.code_text, "let x = 42;");
            }
            StudioSlice::Arrangement(_) => found_arrangement = true,
            StudioSlice::TracksMixer(_) => found_mixer = true,
            StudioSlice::Devices(_) => found_devices = true,
            StudioSlice::PatternEditor(_) => found_pattern = true,
            StudioSlice::Live(_) => found_live = true,
            StudioSlice::Transport(t) => {
                found_transport = true;
                assert_eq!(t.bpm, 120.0);
            }
            StudioSlice::Collab(_) => found_collab = true,
            StudioSlice::AgentChat(_) => found_agent = true,
            StudioSlice::Preferences(p) => {
                found_preferences = true;
                assert_eq!(p.theme, "cyberpunk");
            }
        }
    }

    assert!(found_workspace);
    assert!(found_arrangement);
    assert!(found_mixer);
    assert!(found_devices);
    assert!(found_pattern);
    assert!(found_live);
    assert!(found_transport);
    assert!(found_collab);
    assert!(found_agent);
    assert!(found_preferences);

    // Serialization roundtrip check for each slice
    for slice in &slices {
        let json = serde_json::to_string(slice).expect("Slice serialization to JSON failed");
        let decoded: StudioSlice =
            serde_json::from_str(&json).expect("Slice deserialization from JSON failed");
        assert_eq!(slice, &decoded);

        let postcard_bytes =
            serialize_postcard(slice).expect("Slice serialization to postcard failed");
        let decoded_postcard: StudioSlice =
            tona_studio_protocol::deserialize_postcard(&postcard_bytes)
                .expect("Slice deserialization from postcard failed");
        assert_eq!(slice, &decoded_postcard);
    }
}
