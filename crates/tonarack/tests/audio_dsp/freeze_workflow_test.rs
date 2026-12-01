use std::time::Duration;

use audio_engine::data_model::TrackCompingState;
use bevy::prelude::*;
use tonarack::{
    audio::{graph::NodeId, persistence::*},
    core::{module::*, state::*},
};
use uuid::Uuid;
use vut_audio::widgets::arrangement_timeline::{
    events::FreezeTrack,
    types::{ArrangementTimelineState, AutomationRecordMode, TimelineTool, TimelineTrackMetadata},
};

#[test]
fn test_background_pre_render_and_freeze_workflow() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // Minimal plugins
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::log::LogPlugin::default());
    app.add_plugins(bevy::state::app::StatesPlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());

    // Messages and persistence plugin
    app.add_message::<tonarack::core::events::AppEvent>();
    app.add_plugins(PersistencePlugin);
    app.init_resource::<tonarack::audio::graph::AudioGraph>();

    let mut module_registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut module_registry);
    app.insert_resource(module_registry);

    let mut state = TonaRackState::new_default();
    let node_id = NodeId(Uuid::new_v4());

    // Add dummy node
    let module = app
        .world()
        .resource::<ModuleRegistry>()
        .get("Amplifier")
        .unwrap();

    state.nodes.insert(
        node_id.0,
        NodeData {
            name: None,
            state: module.default_state(),
            position: Vec2::ZERO,
            metadata: NodeMetadata::new(),
            group_id: None,
        },
    );

    app.insert_resource(state);

    // Spawn timeline state
    let timeline_entity = app
        .world_mut()
        .spawn(ArrangementTimelineState {
            active_tool: TimelineTool::default(),
            zoom_x: 1.0,
            target_zoom_x: 1.0,
            offset: Vec2::ZERO,
            target_offset: Vec2::ZERO,
            min_zoom_x: 0.1,
            max_zoom_x: 10.0,
            track_headers: None,
            clips: vec![],
            tracks: vec![TimelineTrackMetadata {
                name: "Track 1".into(),
                is_expanded: false,
                is_recording: false,
                is_automation_expanded: false,
                is_frozen: false,
                height: 100.0,
                target_height: 100.0,
                color: Color::WHITE,
                comp_lanes: vec![],
                automation_mode: AutomationRecordMode::default(),
                is_automation_armed: false,
            }],
            track_comping: vec![TrackCompingState::default()],
            is_master_recording: false,
            recording_start_beat: None,
        })
        .id();

    app.update();

    // Trigger freeze track 0
    app.world_mut()
        .commands()
        .entity(timeline_entity)
        .trigger(move |entity| FreezeTrack {
            target: entity,
            track_index: 0,
        });

    app.update();

    // We should see an OfflineRenderTask and FreezeTrackTask
    let mut query = app.world_mut().query::<&FreezeTrackTask>();
    let freeze_task = query.iter(app.world()).next();
    assert!(freeze_task.is_some(), "FreezeTrackTask was not spawned");

    // Simulate completion
    let max_updates = 20000;
    let mut completed = false;
    for i in 0..max_updates {
        app.update();
        std::thread::sleep(Duration::from_millis(10));

        // Print progress
        let mut q_render = app
            .world_mut()
            .query::<&tonarack::ui::top_panel::OfflineRenderTask>();
        if let Some(task) = q_render.iter(app.world()).next() {
            while let Ok(progress) = task.receiver.try_recv() {
                if i % 100 == 0 {
                    println!("Render progress: {}%", (progress * 100.0) as u32);
                }
            }
        }

        let mut q = app.world_mut().query::<&FreezeTrackTask>();
        if q.iter(app.world()).next().is_none() {
            completed = true;
            break;
        }
    }
    assert!(completed, "FreezeTrackTask did not complete in time");

    // Verify track is frozen and clip is added
    let timeline_state = app
        .world()
        .get::<ArrangementTimelineState>(timeline_entity)
        .unwrap();
    assert!(
        timeline_state.tracks[0].is_frozen,
        "Track 0 should be frozen"
    );
    assert_eq!(
        timeline_state.clips.len(),
        1,
        "A frozen clip should be added"
    );
    assert!(
        timeline_state.clips[0].name.contains("(Frozen)"),
        "Clip name should indicate it's frozen"
    );
    assert!(
        timeline_state.clips[0]
            .file_path
            .contains("samples/frozen_track_0.wav"),
        "Frozen file path should be set"
    );

    // Now trigger unfreeze
    app.world_mut()
        .commands()
        .entity(timeline_entity)
        .trigger(move |entity| FreezeTrack {
            target: entity,
            track_index: 0,
        });

    app.update();

    let timeline_state = app
        .world()
        .get::<ArrangementTimelineState>(timeline_entity)
        .unwrap();
    assert!(
        !timeline_state.tracks[0].is_frozen,
        "Track 0 should be unfrozen"
    );
    assert_eq!(
        timeline_state.clips.len(),
        0,
        "Frozen clip should be removed"
    );
}
