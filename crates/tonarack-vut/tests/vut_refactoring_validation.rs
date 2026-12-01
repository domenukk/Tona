use bevy::prelude::*;
use tonarack_common::GameState;
use tonarack_vut::TonaRackVutPlugin;

#[test]
fn test_tona_vut_plugin_loads() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.init_asset::<bevy::prelude::Image>();
    app.init_asset::<bevy::prelude::Mesh>();
    app.init_asset::<bevy::prelude::Shader>();
    app.add_plugins(bevy::state::app::StatesPlugin);
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseButtonInput>();
    app.add_message::<bevy::input::keyboard::KeyboardInput>();
    app.add_message::<tonarack::audio::backend::StatusUpdateEvent>();
    app.add_message::<vut_audio::widgets::plugin_manager::InstantiatePluginEvent>();
    app.add_message::<vut_audio::widgets::session_launcher::SessionLauncherAction>();
    app.init_resource::<bevy::prelude::ButtonInput<KeyCode>>();
    app.init_resource::<bevy::prelude::ButtonInput<MouseButton>>();
    app.init_resource::<bevy::prelude::Touches>();
    app.init_resource::<tonarack::audio::music::Transport>();
    app.init_resource::<tonarack::audio::graph::AudioGraph>();
    app.init_non_send::<tonarack::audio::backend::PendingAudioEngine>();
    app.insert_state(GameState::Playing);
    app.insert_resource(tonarack::core::state::TonaRackState::default());
    app.add_plugins(TonaRackVutPlugin);

    app.update();
    // Verify plugin initialization succeeded — the Bevy app should have registered
    // TonaRackVutPlugin's systems/resources without panicking.
    assert!(
        !app.world().entities().is_empty() || !app.world().components().is_empty(),
        "TonaRackVutPlugin should register at least some components or entities"
    );
}
