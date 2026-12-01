use audio_engine::commands::AudioCommand;
use bevy::prelude::*;
use tonarack::audio::backend::AudioBackend;
use tonarack_vut::ui::widgets::session_launcher::SessionLauncherPlugin;
use vut_audio::widgets::session_launcher::SessionLauncherAction;

#[test]
fn test_ui_session_launcher_actions() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_message::<SessionLauncherAction>();

    // Initialize AudioBackend with dummy queues
    let command_queue = audio_engine::queues::CommandQueue::with_capacity(100);
    let status_queue = std::sync::Arc::new(audio_engine::queues::StatusQueue::new());
    let undo_queue = std::sync::Arc::new(audio_engine::queues::UndoQueue::new());

    app.insert_resource(AudioBackend {
        command_sender: command_queue.clone(),
        status_queue,
        undo_queue,
        ..Default::default()
    });

    app.add_plugins(SessionLauncherPlugin);

    // Trigger PlayClip action
    app.world_mut()
        .write_message(SessionLauncherAction::PlayClip {
            track_index: 1,
            scene_index: 2,
        });

    app.update();

    let cmd1 = command_queue.pop().expect("Command should be in queue");
    match cmd1 {
        AudioCommand::PlayClip {
            track_index,
            scene_index,
        } => {
            assert_eq!(track_index, 1);
            assert_eq!(scene_index, 2);
        }
        _ => panic!("Expected PlayClip command"),
    }

    // Trigger RecordClip action
    app.world_mut()
        .write_message(SessionLauncherAction::RecordClip {
            track_index: 3,
            scene_index: 4,
        });

    app.update();

    let cmd2 = command_queue.pop().expect("Command should be in queue");
    match cmd2 {
        AudioCommand::RecordClip {
            track_index,
            scene_index,
        } => {
            assert_eq!(track_index, 3);
            assert_eq!(scene_index, 4);
        }
        _ => panic!("Expected RecordClip command"),
    }

    // Trigger PlayScene action
    app.world_mut()
        .write_message(SessionLauncherAction::PlayScene { scene_index: 5 });

    app.update();

    let cmd3 = command_queue.pop().expect("Command should be in queue");
    match cmd3 {
        AudioCommand::PlayScene { scene_index } => {
            assert_eq!(scene_index, 5);
        }
        _ => panic!("Expected PlayScene command"),
    }

    assert!(command_queue.is_empty(), "Command queue should be empty");
}

#[test]
fn test_ui_session_launcher_sync() {
    use audio_engine::{
        dsp::mixing::FadeCurve,
        modules::clip_launcher::{ClipLauncherState, ClipSlot, TrackSlot},
    };
    use tonarack::core::state::{NodeData, TonaRackState};
    use vut_audio::widgets::session_launcher::{ClipStatus, SessionLauncherState};

    let mut app = App::new();
    app.add_plugins(MinimalPlugins);

    // Setup state
    let mut state = TonaRackState::default();

    let mut clip_state = ClipLauncherState::default();
    clip_state.tracks.push(TrackSlot {
        clips: vec![
            Some(ClipSlot {
                name: "Clip1".to_string(),
                pattern_index: 0,
                loop_length_beats: 4.0,
                follow_action: None,
                fade_in_beats: 0.0,
                fade_out_beats: 0.0,
                fade_curve: FadeCurve::default(),
                length_override: None,
                dynamic_length_variations: vec![],
                ..Default::default()
            }),
            None,
        ],
    });
    clip_state.playing_clip_index.push(Some(0));

    let node_data = NodeData {
        state: Box::new(clip_state),
        name: None,
        position: bevy::math::Vec2::ZERO,
        metadata: tonarack::core::state::NodeMetadata::default(),
        group_id: None,
    };
    state.nodes.insert(uuid::Uuid::new_v4(), node_data);

    app.insert_resource(state);

    // Setup UI state
    let entity = app.world_mut().spawn(SessionLauncherState::default()).id();

    app.add_systems(
        Update,
        tonarack_vut::ui::sync::sync_session_launcher_from_state,
    );
    app.update();

    let ui_state = app.world().get::<SessionLauncherState>(entity).unwrap();
    assert_eq!(ui_state.tracks, 17); // Default is 16 tracks + 1 we pushed
    assert_eq!(ui_state.scenes, 2); // The pushed track has 2 clips
    assert_eq!(ui_state.clips.len(), 1); // Only 1 clip
    assert_eq!(ui_state.clips[0].status, ClipStatus::Playing);
}
