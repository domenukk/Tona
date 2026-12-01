use bevy::prelude::*;
use tonarack::{
    core::{module::ModuleRegistry, state::TonaRackState},
    ui::ui_actions::{SpawnNodeOptions, spawn_node_dynamic},
};

#[test]
fn test_spawn_all_nodes() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());

    // Register resources
    app.init_resource::<TonaRackState>();
    app.init_resource::<ModuleRegistry>();
    app.init_asset::<Font>();
    app.init_asset::<Image>();

    // Setup AudioGraph
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);

    {
        let mut registry = app.world_mut().resource_mut::<ModuleRegistry>();
        tonarack::register_default_modules(&mut registry);
    }

    // Run a system that spawns them all
    app.add_systems(Startup, spawn_test_nodes_system);
    app.update();

    // Verify results
    let world = app.world_mut();
    let mut query = world.query::<&tonarack::audio::graph::HelperNodeName>();
    let count = query.iter(world).count();

    let mut expected_count = 10;
    #[cfg(feature = "all_nodes")]
    {
        expected_count += 1;
    }
    #[cfg(feature = "super-nodes")]
    {
        expected_count += 1;
    }

    assert_eq!(
        count, expected_count,
        "Should have spawned expected number of nodes"
    );
}

fn spawn_test_nodes_system(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    registry: Res<ModuleRegistry>,
    mut state: ResMut<TonaRackState>,
) {
    let mut nodes_to_test = vec![
        "Oscillator",
        "Ladder Filter",
        "Amplifier",
        "Envelope",
        "Output",
        "Midi Input",
        "Drum Machine",
        "Delay",
        "Reverb",
        "Universal Sequencer",
    ];

    #[cfg(feature = "all_nodes")]
    nodes_to_test.push("Note to Freq");

    #[cfg(feature = "super-nodes")]
    nodes_to_test.push("Sampler");

    for (i, node_name) in nodes_to_test.iter().enumerate() {
        spawn_node_dynamic(
            &mut commands,
            &asset_server,
            &registry,
            &mut state,
            tonarack::ui::ui_actions::DynamicNodeParams {
                name: node_name,
                pos: Vec2::new(0.0, i as f32 * 100.0),
                options: SpawnNodeOptions::default(),
            },
        );
    }
}
