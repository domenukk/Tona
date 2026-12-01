use std::path::PathBuf;

use bevy::prelude::*;
use tonarack::{
    core::state::TonaRackState, modules::sampler::LoadSampleFromPath, ui::file_browser::*,
};
use vut::Interaction;

#[derive(Resource, Default)]
struct EventReceived(bool);

fn listen_for_event(
    mut events: MessageReader<LoadSampleFromPath>,
    mut received: ResMut<EventReceived>,
) {
    for _ in events.read() {
        received.0 = true;
    }
}

#[test]
fn test_file_browser_state_initialization() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);

    // We need AssetPlugin for AssetServer, but it might fail in headless if not configured.
    // Let's try to use it without full render setup.
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.init_asset::<Image>();
    app.init_asset::<Font>();

    app.add_systems(Startup, spawn_file_browser);

    app.update(); // Run startup

    // Assert that FileBrowserPanel exists
    let mut query = app.world_mut().query::<&FileBrowserPanel>();
    assert_eq!(query.iter(app.world()).count(), 1);

    // Assert that FileBrowserState exists and has correct initial path
    let mut state_query = app.world_mut().query::<&FileBrowserState>();
    let state = state_query.iter(app.world()).next().unwrap();
    assert_eq!(state.current_path, PathBuf::from("assets/audio"));
}

fn resolve_audio_assets_dir() -> PathBuf {
    let local = PathBuf::from("assets/audio");
    if local.is_dir() {
        local
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/audio")
    }
}

#[test]
fn test_file_browser_populate() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.init_asset::<Image>();
    app.init_asset::<Font>();

    app.init_resource::<TonaRackState>();
    app.add_systems(Startup, spawn_file_browser);
    app.add_systems(Update, populate_file_browser);

    app.update(); // Run startup
    let audio_dir = resolve_audio_assets_dir();
    assert!(
        audio_dir.is_dir(),
        "Audio assets dir missing at {}",
        audio_dir.display()
    );
    let mut state_query = app.world_mut().query::<&mut FileBrowserState>();
    for mut state in state_query.iter_mut(app.world_mut()) {
        state.current_path.clone_from(&audio_dir);
    }
    app.update(); // Run update to populate

    // Assert that FileBrowserContent has children (items)
    // This assumes "assets/audio" exists and has files, which it should in the workspace.
    let mut content_query = app
        .world_mut()
        .query::<(Entity, &FileBrowserContent, &Children)>();
    let found = content_query.iter(app.world()).next();

    assert!(
        found.is_some(),
        "FileBrowserContent missing or has no children"
    );
    let (_, _, children) = found.unwrap();
    assert!(!children.is_empty(), "No file items spawned");
}

#[test]
fn test_file_browser_interaction() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.init_asset::<Image>();
    app.init_asset::<Font>();
    app.add_message::<LoadSampleFromPath>();
    app.add_message::<SpawnPluginNode>();

    app.init_resource::<TonaRackState>();
    app.add_systems(Startup, spawn_file_browser);
    app.add_systems(
        Update,
        (populate_file_browser, handle_file_browser_interactions),
    );

    app.update(); // Run startup
    let audio_dir = resolve_audio_assets_dir();
    assert!(
        audio_dir.is_dir(),
        "Audio assets dir missing at {}",
        audio_dir.display()
    );
    let mut state_query = app.world_mut().query::<&mut FileBrowserState>();
    for mut state in state_query.iter_mut(app.world_mut()) {
        state.current_path.clone_from(&audio_dir);
    }
    app.update(); // Run update to populate

    // Find a file item and simulate click
    let mut item_query = app.world_mut().query::<(Entity, &FileBrowserItem)>();
    let mut target_file = None;
    for (entity, item) in item_query.iter(app.world()) {
        if !item.is_dir
            && let Some(ext) = item.path.extension()
        {
            let ext_str = ext.to_string_lossy().to_lowercase();
            if ext_str == "wav" || ext_str == "mp3" || ext_str == "flac" {
                target_file = Some(entity);
                break;
            }
        }
    }

    assert!(
        target_file.is_some(),
        "No supported audio file item found to test interaction"
    );
    let target_file = target_file.unwrap();

    // Simulate click (Interaction::Pressed)
    app.world_mut()
        .entity_mut(target_file)
        .insert(Interaction::Pressed);

    app.insert_resource(EventReceived(false));
    app.add_systems(Update, listen_for_event);

    app.update(); // Process interaction

    // Check if LoadSampleFromPath event was written
    let received = app.world().resource::<EventReceived>();
    assert!(received.0, "LoadSampleFromPath event not emitted");
}

#[test]
fn test_update_plugin_cpu_labels() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);

    let plugin_path = PathBuf::from("/usr/lib/clap/test_plugin.clap");
    let cpu_usage = 2.5f32;
    let cpu_bits = cpu_usage.to_bits();
    let arc = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(cpu_bits));

    // Spawn mock running plugin state
    app.world_mut().spawn((
        tonarack::modules::clap_host::ClapHostState {
            plugin_path: Some(plugin_path.to_string_lossy().to_string()),
            ..default()
        },
        tonarack::modules::clap_host::ClapCpuUsage(arc),
    ));

    // Spawn mock UI label
    let label_entity = app
        .world_mut()
        .spawn((Text::new("0.0% CPU"), PluginCpuLabel { plugin_path }))
        .id();

    app.add_systems(Update, update_plugin_cpu_labels);

    app.update(); // Run system

    // Verify text was updated
    let text = app.world().get::<Text>(label_entity).unwrap();
    assert_eq!(**text, "2.5% CPU");
}
