use bevy::{
    input::keyboard::KeyCode,
    prelude::{Entity, Vec2, With},
};
use vut::Button;
use vut_audio::widgets::arrangement_timeline::{
    ArrangementTimeline, ArrangementTimelineState, LeftResizeHandle, TimelineClipMarker,
};

use super::{EventFired, handle_toggle_recording};

#[test]
fn test_arrangement_timeline_creation() {
    let mut harness = vut_audio::new_audio_test_harness();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<KeyCode>>();

    let timeline = ArrangementTimeline::new();

    harness.spawn(timeline);

    // Find the entity with ArrangementTimelineState
    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    assert_eq!(state_entities.len(), 1);

    let state_entity = state_entities[0];
    let state = harness.get::<ArrangementTimelineState>(state_entity);

    assert_eq!(state.clips.len(), 4); // Default clips count
    assert!((state.zoom_x - 1.0).abs() < f32::EPSILON);
    assert!((state.min_zoom_x - 0.1).abs() < f32::EPSILON);
    assert!((state.max_zoom_x - 10.0).abs() < f32::EPSILON);
}

#[test]
fn test_clips_rendering() {
    let mut harness = vut_audio::new_audio_test_harness();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<KeyCode>>();
    let timeline = ArrangementTimeline::new();
    harness.spawn(timeline);

    harness.tick(2);

    let clip_entities = harness.query_entities::<TimelineClipMarker>();
    assert_eq!(clip_entities.len(), 4);
}

#[test]
fn test_clip_resizing() {
    let mut harness = vut_audio::new_audio_test_harness();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<KeyCode>>();
    let timeline = ArrangementTimeline::new();
    harness.spawn(timeline);

    harness.tick(2);

    let clip_entities = harness.query_entities::<TimelineClipMarker>();
    assert_eq!(clip_entities.len(), 4);
    let clip_entity = clip_entities[0];

    let children = harness.children(clip_entity).unwrap();
    let mut left_handle = None;
    for child in children {
        if harness.has::<LeftResizeHandle>(*child) {
            left_handle = Some(*child);
            break;
        }
    }
    let left_handle = left_handle.unwrap();

    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];
    let initial_clip = harness.get::<ArrangementTimelineState>(state_entity).clips[0].clone();

    harness.simulate_drag(left_handle, Vec2::new(100.0, 0.0));
    harness.tick(1);

    let updated_clip = &harness.get::<ArrangementTimelineState>(state_entity).clips[0];
    assert!((updated_clip.start_beat - (initial_clip.start_beat + 1.0)).abs() < f64::EPSILON);
    assert!(
        (updated_clip.duration_beats - (initial_clip.duration_beats - 1.0)).abs() < f64::EPSILON
    );
}

#[test]
fn test_comping_interaction() {
    let mut harness = vut_audio::new_audio_test_harness();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<KeyCode>>();

    let timeline = ArrangementTimeline::new();
    harness.spawn(timeline);

    harness.tick(1);

    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];

    {
        let mut state = harness
            .app
            .world_mut()
            .get_mut::<ArrangementTimelineState>(state_entity)
            .unwrap();
        state.tracks[0].is_expanded = true;
        state.track_comping[0]
            .lanes
            .push(audio_engine::data_model::sequencer::CompLane {
                name: "Take 1".into(),
                regions: vec![audio_engine::data_model::sequencer::TakeRegion {
                    id: "take_1".into(),
                    start_beat: 1.0,
                    length_beats: 2.0,
                    ..Default::default()
                }],
            });
    }

    harness.tick(2); // Trigger re-render

    let region_entities =
        harness.query_entities::<vut_audio::widgets::arrangement_timeline::TakeRegionMarker>();
    assert_eq!(region_entities.len(), 1);
    let region_entity = region_entities[0];

    harness.simulate_click(region_entity);
    harness.tick(1);

    // Verify that a CompZone was created in the state
    let state = harness.get::<ArrangementTimelineState>(state_entity);
    assert_eq!(state.track_comping[0].active_zones.len(), 1);
    assert_eq!(state.track_comping[0].active_zones[0].take_id, "take_1");
}

#[test]
fn test_track_recording_toggle() {
    let mut harness = vut_audio::new_audio_test_harness();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<KeyCode>>();
    harness
        .app
        .add_message::<vut_audio::widgets::arrangement_timeline::ToggleTrackRecording>();

    harness.app.init_resource::<EventFired>();
    harness.app.add_observer(handle_toggle_recording);

    let timeline = ArrangementTimeline::new();
    harness.spawn(timeline);

    harness.tick(2);

    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];

    // Find the Record button for track 0
    let mut button_query = harness.app.world_mut().query_filtered::<(
        Entity,
        &vut_audio::widgets::arrangement_timeline::TrackRecordButton,
    ), With<Button>>();
    let button_entity = button_query
        .iter(harness.app.world())
        .find(|(_, b)| b.0 == 0)
        .map(|(e, _)| e)
        .unwrap();

    // Verify initial state
    let state = harness.get::<ArrangementTimelineState>(state_entity);
    assert!(!state.tracks[0].is_recording);

    // Simulate click
    harness.simulate_click(button_entity);
    harness.tick(1);

    // Verify updated state
    let state = harness.get::<ArrangementTimelineState>(state_entity);
    assert!(state.tracks[0].is_recording);

    // Verify event was triggered
    assert!(harness.app.world().resource::<EventFired>().0);
}
