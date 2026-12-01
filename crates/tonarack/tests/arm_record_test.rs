use bevy::prelude::*;
use vut_audio::widgets::arrangement_timeline::{
    ArrangementTimelineState, PlaybackPosition, TimelineTrackMetadata, components::*,
};

#[test]
fn test_arm_record_visuals() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);

    // Add the systems we want to test
    app.add_systems(
        Update,
        (
            vut_audio::widgets::arrangement_timeline::update_live_recording_clips,
            vut_audio::widgets::arrangement_timeline::pulse_recording_headers,
            vut_audio::widgets::arrangement_timeline::render_track_headers,
        ),
    );

    // Setup initial state
    let state = ArrangementTimelineState {
        is_master_recording: true,
        recording_start_beat: Some(0.0),
        tracks: vec![TimelineTrackMetadata {
            name: "Track 1".to_string(),
            is_recording: true,
            ..default()
        }],
        ..Default::default()
    };

    app.world_mut().spawn((
        state,
        PlaybackPosition(1.0), // 1 beat elapsed
    ));

    // We need a TimelineContent entity for update_live_recording_clips to work
    app.world_mut().spawn(TimelineContent);

    // We need a TrackHeadersContent entity for render_track_headers to work
    app.world_mut().spawn(TrackHeadersContent);

    // Run update
    app.update();

    // Verify that RecordingTrackHeader was added to the track header
    let mut query = app
        .world_mut()
        .query_filtered::<Entity, With<RecordingTrackHeader>>();
    let recording_headers: Vec<Entity> = query.iter(app.world()).collect();
    assert_eq!(
        recording_headers.len(),
        1,
        "Should have 1 recording track header"
    );

    // Verify that LiveRecordingClipMarker was spawned
    let mut clip_query = app
        .world_mut()
        .query_filtered::<Entity, With<LiveRecordingClipMarker>>();
    let live_clips: Vec<Entity> = clip_query.iter(app.world()).collect();
    assert_eq!(live_clips.len(), 1, "Should have 1 live recording clip");

    // Verify that LiveWaveformBar was spawned as children
    let mut bar_query = app
        .world_mut()
        .query_filtered::<Entity, With<LiveWaveformBar>>();
    let bars: Vec<Entity> = bar_query.iter(app.world()).collect();
    assert!(!bars.is_empty(), "Should have spawned live waveform bars");
}
