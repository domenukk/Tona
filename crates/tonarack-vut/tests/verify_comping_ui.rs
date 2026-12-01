use audio_engine::data_model::sequencer::{CompLane, TakeRegion, TrackCompingState};
use bevy::prelude::*;
use vut::Widget;
use vut_audio::widgets::arrangement_timeline::{
    ArrangementTimeline, ArrangementTimelineState, CreateCompZone, TimelineContainer,
};

#[test]
fn test_comping_ui_interaction() {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(bevy::window::WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                close_when_requested: false,
                ..default()
            })
            .set(bevy::render::RenderPlugin {
                render_creation: bevy::render::settings::RenderCreation::Automatic(Box::new(
                    bevy::render::settings::WgpuSettings {
                        backends: None,
                        ..default()
                    },
                )),
                ..default()
            })
            .disable::<bevy::audio::AudioPlugin>()
            .disable::<bevy::winit::WinitPlugin>(),
    );
    app.add_plugins(vut::VutPlugin);

    let timeline = ArrangementTimeline::new();

    let root = app.world_mut().spawn(Node::default()).id();

    app.world_mut()
        .commands()
        .entity(root)
        .with_children(|parent| {
            timeline.spawn(parent, &vut::environment::VutEnvironment::default());
        });

    app.world_mut().flush();

    let mut query = app
        .world_mut()
        .query_filtered::<Entity, With<TimelineContainer>>();
    let container_entity = query.single(app.world()).unwrap();

    {
        let mut state = app
            .world_mut()
            .get_mut::<ArrangementTimelineState>(container_entity)
            .unwrap();
        state.track_comping.push(TrackCompingState {
            lanes: vec![CompLane {
                regions: vec![TakeRegion {
                    id: "take_1".into(),
                    start_beat: 0.0,
                    length_beats: 1.0,
                    media_offset_beats: 0.0,
                    notes: Vec::new(),
                }],
                ..Default::default()
            }],
            ..Default::default()
        });
    }

    // Trigger CreateCompZone on this container_entity!
    app.world_mut()
        .commands()
        .entity(container_entity)
        .trigger(|entity| CreateCompZone {
            target: entity,
            track_index: 0,
            take_id: "take_1".into(),
            start_beat: 0.0,
            length_beats: 1.0,
        });

    // Run systems again to process the triggered event!
    app.world_mut().flush();
    app.update();

    // Verify that state was updated!
    let state = app
        .world()
        .get::<ArrangementTimelineState>(container_entity)
        .unwrap();
    assert_eq!(state.track_comping[0].active_zones.len(), 1);
    assert_eq!(
        state.track_comping[0].active_zones[0].take_id.as_ref(),
        "take_1"
    );
}
