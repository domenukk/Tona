use audio_engine::data_model::sequencer::{
    CompLane, DEFAULT_TRACK_COUNT, TakeRegion, TrackCompingState,
};
use bevy::prelude::*;
use tonarack::{
    audio::music::Transport,
    core::{data_model::SequencerState, state::TonaRackState},
};
use tonarack_vut::ui::widgets::timeline::TimelinePlugin;
use vut_audio::widgets::arrangement_timeline::ArrangementTimelineState;

#[test]
fn test_ui_arrangement_sync() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);

    // Initialize TonaRackState with SequencerState
    let mut tonarack_state = TonaRackState::default();
    let mut sequencer_state = SequencerState::default();

    // Setup armed tracks
    sequencer_state.sequencer_data.tracks[0].armed = true;
    sequencer_state.sequencer_data.tracks[1].armed = false;
    sequencer_state.sequencer_data.tracks[2].armed = true;
    sequencer_state.sequencer_data.tracks[3].armed = false;

    // Setup comping lanes and regions
    sequencer_state.sequencer_data.tracks[0].comping = TrackCompingState {
        lanes: vec![CompLane {
            name: "Lane 1".into(),
            regions: vec![TakeRegion {
                id: "take_1".into(),
                start_beat: 0.0,
                length_beats: 4.0,
                media_offset_beats: 0.0,
                notes: Vec::new(),
            }],
        }],
        active_zones: Vec::new(),
    };
    sequencer_state.sequencer_data.tracks[1].comping = TrackCompingState::default();
    sequencer_state.sequencer_data.tracks[2].comping = TrackCompingState {
        lanes: vec![CompLane {
            name: "Lane 1".into(),
            regions: vec![TakeRegion {
                id: "take_2".into(),
                start_beat: 4.0,
                length_beats: 4.0,
                media_offset_beats: 0.0,
                notes: Vec::new(),
            }],
        }],
        active_zones: Vec::new(),
    };
    sequencer_state.sequencer_data.tracks[3].comping = TrackCompingState::default();

    tonarack_state.insert_global(Box::new(sequencer_state));
    app.insert_resource(tonarack_state);

    // Setup Transport
    app.insert_resource(Transport {
        is_recording: true,
        position_beats: 8.0,
        ..Default::default()
    });

    app.add_plugins(TimelinePlugin);

    // Spawn ArrangementTimelineState
    let timeline_entity = app
        .world_mut()
        .spawn(ArrangementTimelineState::default())
        .id();

    // Run update to trigger sync_comping_to_timeline
    app.update();

    // Verify ArrangementTimelineState
    let timeline_state = app
        .world()
        .get::<ArrangementTimelineState>(timeline_entity)
        .expect("ArrangementTimelineState should exist");

    assert!(
        timeline_state.is_master_recording,
        "Master recording should be true"
    );
    assert_eq!(
        timeline_state.recording_start_beat,
        Some(8.0),
        "Recording start beat should be 8.0"
    );

    assert_eq!(
        timeline_state.tracks.len(),
        DEFAULT_TRACK_COUNT,
        "Tracks should be resized to DEFAULT_TRACK_COUNT"
    );
    assert!(
        timeline_state.tracks[0].is_recording,
        "Track 0 should be recording"
    );
    assert!(
        !timeline_state.tracks[1].is_recording,
        "Track 1 should not be recording"
    );
    assert!(
        timeline_state.tracks[2].is_recording,
        "Track 2 should be recording"
    );
    assert!(
        !timeline_state.tracks[3].is_recording,
        "Track 3 should not be recording"
    );

    assert_eq!(
        timeline_state.track_comping.len(),
        DEFAULT_TRACK_COUNT,
        "Should have comping state for DEFAULT_TRACK_COUNT tracks"
    );

    let track0_comp = &timeline_state.track_comping[0];
    assert_eq!(track0_comp.lanes.len(), 1);
    assert_eq!(track0_comp.lanes[0].name, "Lane 1");
    assert_eq!(track0_comp.lanes[0].regions.len(), 1);
    assert_eq!(track0_comp.lanes[0].regions[0].id, "take_1");
    assert_eq!(track0_comp.lanes[0].regions[0].start_beat, 0.0);
    assert_eq!(track0_comp.lanes[0].regions[0].length_beats, 4.0);

    let track2_comp = &timeline_state.track_comping[2];
    assert_eq!(track2_comp.lanes.len(), 1);
    assert_eq!(track2_comp.lanes[0].name, "Lane 1");
    assert_eq!(track2_comp.lanes[0].regions.len(), 1);
    assert_eq!(track2_comp.lanes[0].regions[0].id, "take_2");
    assert_eq!(track2_comp.lanes[0].regions[0].start_beat, 4.0);
    assert_eq!(track2_comp.lanes[0].regions[0].length_beats, 4.0);
}
