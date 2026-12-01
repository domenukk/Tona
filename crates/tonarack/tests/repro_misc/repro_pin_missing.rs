use bevy::{ecs::system::SystemState, prelude::*};
use tonarack::{
    core::{module::ModuleRegistry, state::TonaRackState},
    ui::{layout_jobs::update_node_port_locations, widgets::node::NodePortLocations},
};

#[test]
fn test_gain_node_ports_spawned() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::ui::UiPlugin); // Needed for Node layout logic? Or at least components.
    app.add_plugins(bevy::picking::DefaultPickingPlugins);
    app.add_message::<bevy::window::WindowEvent>();
    app.add_message::<bevy::input::mouse::MouseMotion>(); // Often needed by picking
    app.add_message::<bevy::input::mouse::MouseButtonInput>(); // Often needed by picking
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<bevy::picking::pointer::PointerInput>(); // Picking internal
    app.add_message::<bevy::picking::backend::PointerHits>(); // Picking internal

    // Input resources
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();

    let mut registry = ModuleRegistry::default();
    registry.register::<tonarack::modules::amplifier::AmplifierModule>();
    app.insert_resource(registry);
    app.init_resource::<TonaRackState>();

    // Add Systems
    // We need update_node_port_locations to run
    app.add_systems(Update, update_node_port_locations);

    // Build the app to register systems
    // app.update();

    // Tests usually interact with world directly.

    // Use SystemState to avoid borrow checker issues
    let mut system_state: SystemState<(Commands, Res<ModuleRegistry>, Res<AssetServer>)> =
        SystemState::new(app.world_mut());
    let (mut commands, registry, asset_server) = system_state.get_mut(app.world_mut()).unwrap();

    let node_id = tonarack::audio::graph::NodeId::default();
    let params =
        tonarack::ui::ui_actions::SpawnNodeParams::<std::collections::hash_map::RandomState> {
            registry: &registry,
            name: "Amplifier",
            display_name: None,
            pos: Vec2::ZERO,
            node_id,
            parent: None,
            initial_settings: None,
            node_data: None,
        };

    tonarack::ui::ui_actions::spawn_node_core(&mut commands, &asset_server, params);

    // Apply commands
    system_state.apply(app.world_mut());

    // Flush commands
    app.update();

    let mut query = app
        .world_mut()
        .query::<(&tonarack::audio::graph::NodeId, &NodePortLocations)>();
    let (nid, locations) = query.single(app.world()).unwrap();

    println!("Initial Locations for {nid:?}: {locations:?}");

    // If locations are empty, run update again (since update_node_port_locations might need frame separation?)
    if locations.inputs.is_empty() {
        println!("Locations empty, running update again...");
        app.update();
    }

    let (nid2, locations2) = query.single(app.world()).unwrap();
    println!("Locations for {nid2:?} after update: {locations2:?}");

    assert!(
        locations2.inputs.contains_key("in_signal"),
        "Input 'in_signal' not found in NodePortLocations. Inputs: {:?}",
        locations2.inputs.keys()
    );
    assert!(
        locations2.outputs.contains_key("out"),
        "Output 'out' not found in NodePortLocations. Outputs: {:?}",
        locations2.outputs.keys()
    );
}
