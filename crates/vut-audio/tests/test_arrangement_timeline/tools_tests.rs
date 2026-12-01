use bevy::input::keyboard::KeyCode;
use vut_audio::widgets::arrangement_timeline::{
    ArrangementTimeline, ArrangementTimelineState, TimelineClipMarker,
};

use super::test_handle_quantize_clip;

#[test]
fn test_ruler_click_updates_playback() {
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

    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];

    // Simulate RulerClicked trigger
    harness
        .app
        .world_mut()
        .commands()
        .entity(state_entity)
        .trigger(
            |_entity| vut_audio::widgets::arrangement_timeline::RulerClicked {
                target: state_entity,
                beat: 4.5,
            },
        );

    harness.tick(1);

    let playback =
        harness.get::<vut_audio::widgets::arrangement_timeline::PlaybackPosition>(state_entity);
    assert!((playback.0 - 4.5).abs() < f64::EPSILON);
}

#[test]
fn test_loop_region_dragged_updates_loop() {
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

    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];

    harness
        .app
        .world_mut()
        .commands()
        .entity(state_entity)
        .trigger(
            |_entity| vut_audio::widgets::arrangement_timeline::LoopRegionDragged {
                target: state_entity,
                delta_beats: 1.0,
            },
        );

    harness.tick(1);

    let loop_region =
        harness.get::<vut_audio::widgets::arrangement_timeline::LoopRegion>(state_entity);
    assert!((loop_region.start - 1.0).abs() < f64::EPSILON);
    assert!((loop_region.end - 5.0).abs() < f64::EPSILON);
}

#[test]
fn test_scissors_tool_splits_clip() {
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

    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];

    // Enable the Scissors tool
    {
        let mut state = harness
            .app
            .world_mut()
            .get_mut::<ArrangementTimelineState>(state_entity)
            .unwrap();
        state.active_tool = vut_audio::widgets::arrangement_timeline::TimelineTool::Scissors;
    }

    let clip_entities = harness.query_entities::<TimelineClipMarker>();
    let clip_entity = clip_entities[0];

    let initial_clip = harness.get::<ArrangementTimelineState>(state_entity).clips[0].clone();

    // Timeline transform needed to simulate exact pointer positions (assuming center is duration * 50).
    let click_local_x =
        initial_clip.start_beat as f32 * 100.0 + (initial_clip.duration_beats as f32 * 50.0);

    harness
        .app
        .world_mut()
        .entity_mut(clip_entity)
        .trigger(move |e| bevy::prelude::PointerClick {
            entity: e,
            pointer: bevy::picking::events::Pointer::new(
                bevy_picking::pointer::PointerId::Mouse,
                bevy_picking::pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(bevy::prelude::Entity::PLACEHOLDER))
                        .unwrap(),
                    position: bevy::math::Vec2::new(click_local_x, 0.0),
                },
            ),
            button: bevy::prelude::PointerButton::Primary,
            hit: bevy_picking::backend::HitData {
                camera: bevy::prelude::Entity::PLACEHOLDER,
                depth: 0.0,
                position: None,
                normal: None,
                extra: None,
            },
            duration: core::time::Duration::from_millis(50),
            count: 1,
        });

    harness.tick(1);

    let state = harness.get::<ArrangementTimelineState>(state_entity);
    // 4 original clips -> 5 clips after split
    assert_eq!(state.clips.len(), 5);
}

#[test]
fn test_quantize_tool_quantizes_clip() {
    let mut harness = vut_audio::new_audio_test_harness();
    harness.app.add_observer(test_handle_quantize_clip);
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

    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];

    // Offset the clip and set tool to Quantize
    {
        let mut state = harness
            .app
            .world_mut()
            .get_mut::<ArrangementTimelineState>(state_entity)
            .unwrap();
        state.active_tool = vut_audio::widgets::arrangement_timeline::TimelineTool::Quantize;
        state.clips[0].start_beat = 1.1; // Off-grid
    }

    let clip_entities = harness.query_entities::<TimelineClipMarker>();
    let clip_entity = clip_entities[0];

    harness.simulate_click(clip_entity);
    harness.tick(1);

    let state = harness.get::<ArrangementTimelineState>(state_entity);
    assert!((state.clips[0].start_beat - 1.0).abs() < f64::EPSILON);
}

#[test]
fn test_auto_crossfade_on_clip_drag() {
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

    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];

    // Set up overlapping clips on the same track
    {
        let mut state = harness
            .app
            .world_mut()
            .get_mut::<ArrangementTimelineState>(state_entity)
            .unwrap();
        state.clips.clear();
        state
            .clips
            .push(vut_audio::widgets::arrangement_timeline::TimelineClip {
                track_index: 0,
                start_beat: 0.0,
                duration_beats: 2.0,
                ..Default::default()
            });
        state
            .clips
            .push(vut_audio::widgets::arrangement_timeline::TimelineClip {
                track_index: 0,
                start_beat: 3.0,
                duration_beats: 2.0,
                ..Default::default()
            });
    }

    harness.tick(2);

    let clip_entities = harness.query_entities::<TimelineClipMarker>();
    let second_clip_entity = clip_entities[1];

    // Drag the second clip left by 1.5 beats (-150 pixels) so it overlaps with the first clip (duration 0.5 beats overlap).
    harness.simulate_drag(second_clip_entity, bevy::math::Vec2::new(-150.0, 0.0));
    harness.tick(1);

    let state = harness.get::<ArrangementTimelineState>(state_entity);
    let clip1 = &state.clips[0];
    let clip2 = &state.clips[1];

    assert!((clip2.start_beat - 1.5).abs() < f64::EPSILON);
    assert!((clip1.fade_out - 0.5).abs() < f64::EPSILON);
    assert!((clip2.fade_in - 0.5).abs() < f64::EPSILON);
}
