use bevy::{input::keyboard::KeyCode, prelude::*};
use vut::Interaction;
use vut_audio::widgets::session_launcher::{
    ClipSlotButton, EmptyClipSlotButton, SceneLaunchButton, SessionLauncher, SessionLauncherAction,
    SessionLauncherState,
};

#[test]
fn test_session_launcher_creation() {
    let mut harness = vut_audio::new_audio_test_harness();
    let launcher = SessionLauncher::new();

    harness.spawn(launcher);

    let state_entities = harness.query_entities::<SessionLauncherState>();
    assert_eq!(state_entities.len(), 1);

    let state = harness.get::<SessionLauncherState>(state_entities[0]);
    assert_eq!(state.tracks, 4);
    assert_eq!(state.scenes, 8);
    assert_eq!(state.clips.len(), 3);
}

#[derive(bevy::prelude::Resource, Default)]
struct ReceivedActions {
    pub actions: Vec<SessionLauncherAction>,
}

fn handle_action(
    mut events: bevy::prelude::MessageReader<SessionLauncherAction>,
    mut received: bevy::prelude::ResMut<ReceivedActions>,
) {
    for ev in events.read() {
        received.actions.push(ev.clone());
    }
}

#[test]
fn test_session_launcher_interactions() {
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

    harness.app.add_message::<SessionLauncherAction>();
    harness.app.init_resource::<ReceivedActions>();
    harness.app.add_systems(
        bevy::prelude::Update,
        handle_action
            .after(vut_audio::widgets::session_launcher::handle_session_launcher_interactions),
    );

    let launcher = SessionLauncher::new();
    harness.spawn(launcher);

    harness.tick(2);

    let clip_slots = harness.query_entities::<ClipSlotButton>();
    assert_ne!(clip_slots.len(), 0);

    let empty_clip_slots = harness.query_entities::<EmptyClipSlotButton>();
    assert_ne!(empty_clip_slots.len(), 0);

    let scene_buttons = harness.query_entities::<SceneLaunchButton>();
    assert_ne!(scene_buttons.len(), 0);

    // 1. Click a clip slot
    let clip_button_entity = clip_slots[0];
    let cb = harness.get::<ClipSlotButton>(clip_button_entity);
    let cb_track = cb.track_index;
    let cb_scene = cb.scene_index;

    *harness
        .app
        .world_mut()
        .get_mut::<Interaction>(clip_button_entity)
        .unwrap() = Interaction::Pressed;
    harness.tick(1);

    {
        let received = harness.app.world().resource::<ReceivedActions>();
        println!("Actions received: {:?}", received.actions);
        assert_eq!(received.actions.len(), 1);
        match &received.actions[0] {
            SessionLauncherAction::PlayClip {
                track_index,
                scene_index,
            } => {
                assert_eq!(*track_index, cb_track);
                assert_eq!(*scene_index, cb_scene);
            }
            _ => panic!("Expected PlayClip"),
        }
    }

    // Clear actions
    harness
        .app
        .world_mut()
        .resource_mut::<ReceivedActions>()
        .actions
        .clear();

    // 2. Click an empty slot
    let empty_button_entity = empty_clip_slots[0];
    let eb = harness.get::<EmptyClipSlotButton>(empty_button_entity);
    let eb_track = eb.track_index;
    let eb_scene = eb.scene_index;

    *harness
        .app
        .world_mut()
        .get_mut::<Interaction>(empty_button_entity)
        .unwrap() = Interaction::Pressed;
    harness.tick(1);

    {
        let received = harness.app.world().resource::<ReceivedActions>();
        assert_eq!(received.actions.len(), 1);
        match &received.actions[0] {
            SessionLauncherAction::RecordClip {
                track_index,
                scene_index,
            } => {
                assert_eq!(*track_index, eb_track);
                assert_eq!(*scene_index, eb_scene);
            }
            _ => panic!("Expected RecordClip"),
        }
    }

    // Clear actions
    harness
        .app
        .world_mut()
        .resource_mut::<ReceivedActions>()
        .actions
        .clear();

    // 3. Click a scene button
    let scene_button_entity = scene_buttons[0];
    let sb = harness.get::<SceneLaunchButton>(scene_button_entity);
    let sb_scene = sb.scene_index;

    *harness
        .app
        .world_mut()
        .get_mut::<Interaction>(scene_button_entity)
        .unwrap() = Interaction::Pressed;
    harness.tick(1);

    {
        let received = harness.app.world().resource::<ReceivedActions>();
        assert_eq!(received.actions.len(), 1);
        match &received.actions[0] {
            SessionLauncherAction::PlayScene { scene_index } => {
                assert_eq!(*scene_index, sb_scene);
            }
            _ => panic!("Expected PlayScene"),
        }
    }
}
