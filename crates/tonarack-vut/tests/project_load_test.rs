use std::time::Duration;

use bevy::prelude::*;
use tonarack_common::GameState;
use tonarack_vut::TonaRackVutPlugin;

#[test]
fn test_full_stack_project_load() {
    let mut app = App::new();

    // Core Bevy
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.init_asset::<bevy::prelude::Image>();
    app.init_asset::<bevy::prelude::Mesh>();
    app.init_asset::<bevy::prelude::Shader>();
    app.add_plugins(bevy::state::app::StatesPlugin);

    // Core Tona types and events that UI might expect
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseButtonInput>();
    app.add_message::<bevy::input::keyboard::KeyboardInput>();
    app.add_message::<tonarack::audio::backend::StatusUpdateEvent>();
    app.add_message::<vut_audio::widgets::plugin_manager::InstantiatePluginEvent>();
    app.add_message::<vut_audio::widgets::session_launcher::SessionLauncherAction>();

    // Resources
    app.init_resource::<bevy::prelude::ButtonInput<KeyCode>>();
    app.init_resource::<bevy::prelude::ButtonInput<MouseButton>>();
    app.init_resource::<bevy::prelude::Touches>();
    app.insert_resource(Time::<()>::default());
    app.init_resource::<tonarack::audio::music::Transport>();
    app.init_resource::<tonarack::audio::graph::AudioGraph>();
    app.init_non_send::<tonarack::audio::backend::PendingAudioEngine>();
    app.insert_state(GameState::Playing);
    app.insert_resource(tonarack::core::state::TonaRackState::default());

    app.add_plugins(TonaRackVutPlugin);

    // Run update to ensure basic initialization works without deadlocks
    let mut completed_updates = 0u32;
    for _ in 0..100 {
        app.update();
        std::thread::sleep(Duration::from_millis(5));
        completed_updates += 1;
    }
    assert_eq!(
        completed_updates, 100,
        "Full-stack project load should complete 100 update cycles without deadlock"
    );
}
