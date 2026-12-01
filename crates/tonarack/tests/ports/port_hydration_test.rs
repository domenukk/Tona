use bevy::prelude::*;
use tonarack::{
    audio::graph::NodeId,
    core::module::ModuleRegistry,
    ui::{
        ui_actions::spawn_node_dynamic,
        widgets::ports::{Port, hydrate_ports},
    },
};

#[test]
fn test_port_hydration() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default()); // Needed for font loading in spawn_node_dynamic (NodeHeader)
    app.add_plugins(bevy::text::TextPlugin);

    // Setup Resources
    app.init_resource::<ModuleRegistry>();
    app.init_resource::<tonarack::core::state::TonaRackState>(); // Added

    // Register TestTone for dynamic spawn
    {
        let mut registry = app.world_mut().resource_mut::<ModuleRegistry>();
        registry.register::<tonarack::modules::oscillator::OscillatorModule>();
    }

    // Spawn Node
    let node_id = NodeId::default();

    // Simplest: Use a startup system to spawn.
    app.add_systems(
        Startup,
        move |mut commands: Commands,
              asset_server: Res<AssetServer>,
              registry: Res<ModuleRegistry>,
              mut state: ResMut<tonarack::core::state::TonaRackState>| {
            spawn_node_dynamic(
                &mut commands,
                &asset_server,
                &registry,
                &mut state,
                tonarack::ui::ui_actions::DynamicNodeParams {
                    name: "Oscillator",
                    pos: Vec2::ZERO,
                    options: tonarack::ui::ui_actions::SpawnNodeOptions {
                        id_override: Some(node_id),
                        ..default()
                    },
                },
            );
        },
    );

    // Apply Commands (Spawns entities)
    app.update();

    // Apply Commands (Spawns entities)
    app.update();

    // Check if hierarchy exists
    let ports = {
        let world = app.world_mut();
        let count = world.query::<&Port>().iter(world).count();
        assert!(count > 0, "Should have spawned ports");
        count
    };

    // BUT replace_file_content replaces a block.
    // I can put the check in a block.

    // Run Hydrate System
    app.add_systems(Update, hydrate_ports);
    app.update();

    // Verify NodeId
    let world = app.world_mut();
    let mut hydrated_count = 0;
    let mut query = world.query::<&Port>();
    for port in query.iter(world) {
        if port.node_id == node_id {
            hydrated_count += 1;
        } else {
            println!("Port NodeID mismatch: {:?} vs {:?}", port.node_id, node_id);
        }
    }

    assert_eq!(
        hydrated_count, ports,
        "All ports should be hydrated with correct NodeId"
    );
}
