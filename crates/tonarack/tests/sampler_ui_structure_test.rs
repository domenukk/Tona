use bevy::prelude::*;
use tonarack::{
    core::module::ModuleRegistry,
    ui::{
        ui_actions::{DynamicNodeParams, SpawnNodeOptions, spawn_node_dynamic},
        widgets::node::{NodeInputContainer, NodePortLocations},
    },
};

const EXPECTED_SAMPLER_INPUT_PORTS: [&str; 8] = [
    "midi",
    "pitch",
    "cutoff",
    "res",
    "record_in",
    "volume",
    "speed",
    "pan",
];

#[test]
fn test_sampler_node_spawns_ports() {
    // Setup app using production helper (headless)
    // SAFETY: Single-threaded test environment.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "true");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }
    let mut app = tonarack::create_app(false);
    app.world_mut()
        .resource_mut::<tonarack::core::module::ModuleRegistry>()
        .register::<tonarack::modules::sampler::SamplerModule>();

    app.add_systems(
        Update,
        tonarack::ui::layout_jobs::update_node_port_locations,
    );

    let registry = app.world().resource::<ModuleRegistry>();
    assert!(
        registry.get("Sampler").is_some(),
        "Sampler module not registered"
    );

    // Spawn Sampler Node directly
    {
        use bevy::ecs::system::SystemState;
        type SamplerUiSystemState<'w, 's> = (
            Commands<'w, 's>,
            Res<'w, ModuleRegistry>,
            ResMut<'w, tonarack::core::state::TonaRackState>,
            Res<'w, AssetServer>,
        );
        let mut system_state: SystemState<SamplerUiSystemState> = SystemState::new(app.world_mut());
        let (mut commands, registry, mut state, asset_server) =
            system_state.get_mut(app.world_mut()).unwrap();

        spawn_node_dynamic(
            &mut commands,
            &asset_server,
            &registry,
            &mut state,
            DynamicNodeParams {
                name: "Sampler",
                pos: Vec2::ZERO,
                options: SpawnNodeOptions::default(),
            },
        );
        system_state.apply(app.world_mut());
    }

    app.update(); // Process Spawn Commands
    app.update(); // Run Layout/Port Spawning

    // Check for Node
    let mut node_query = app.world_mut().query::<&tonarack::audio::graph::NodeId>();
    assert_eq!(
        node_query.iter(app.world()).len(),
        1,
        "Should have spawned 1 node"
    );

    // Check for Inputs
    let mut input_container_query = app.world_mut().query::<(&NodeInputContainer, &Children)>();
    let container = input_container_query.iter(app.world()).next();
    assert!(container.is_some(), "Should have Input Container");

    let (_, children) = container.unwrap();
    // Sampler has 8 inputs (midi, pitch, cutoff, res, record_in, volume, speed, pan)
    assert_eq!(
        children.len(),
        EXPECTED_SAMPLER_INPUT_PORTS.len(),
        "Should have {} input ports",
        EXPECTED_SAMPLER_INPUT_PORTS.len()
    );

    // Check NodePortLocations (might need layout update first)
    app.update();
    app.update();

    // Check PortLocations
    let mut root_query = app
        .world_mut()
        .query::<(&tonarack::audio::graph::NodeId, &NodePortLocations)>();
    let (_, locations) = root_query.iter(app.world()).next().unwrap();

    assert_eq!(
        locations.inputs.len(),
        EXPECTED_SAMPLER_INPUT_PORTS.len(),
        "NodePortLocations should register all {} Sampler input ports",
        EXPECTED_SAMPLER_INPUT_PORTS.len()
    );
    for port_name in EXPECTED_SAMPLER_INPUT_PORTS {
        assert!(
            locations.inputs.contains_key(port_name),
            "Should contain '{port_name}' input location"
        );
    }
}
