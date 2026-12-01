use bevy::prelude::*;
use tonarack::{
    audio::graph::AudioGraph, core::module::ModuleRegistry, ui::presets::setup_minimal_graph_system,
};

#[test]
fn verify_default_graph_connections() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // Minimally setup App to run default graph setup
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_asset::<Font>(); // Fix for Font asset panic

    // Registry
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    app.insert_resource(registry);

    // Dummy resources needed by DefaultGraphParams
    app.world_mut()
        .spawn((Node::default(), tonarack::ui::editor::GraphEditorWorld));

    // Run setup
    app.add_systems(Startup, setup_minimal_graph_system);
    app.update(); // Runs startup systems

    // Extract wires first to avoid borrowing conflict
    let wires = app.world().resource::<AudioGraph>().wires.clone();
    println!("Verifying {} wires...", wires.len());
    assert!(!wires.is_empty(), "Default graph should have wires");

    for wire in wires {
        // Use mutable world for querying entities
        let world = app.world_mut();

        let src_entity = find_entity_by_id(world, wire.source_node).unwrap();
        let dst_entity = find_entity_by_id(world, wire.target_node).unwrap();

        // Use immutable access for resources and components
        let world_ref = world as &World;
        let registry = world_ref.resource::<ModuleRegistry>();

        // Validating Source
        let src_type = world_ref
            .entity(src_entity)
            .get::<tonarack::core::module::ModuleTypeComponent>()
            .unwrap();
        let src_module = registry.get(&src_type.0).unwrap();
        let src_def = src_module.spawn_audio_node().definition();
        let src_pin_exists = src_def.outputs.iter().any(|p| p.name == wire.source_pin);
        assert!(
            src_pin_exists,
            "Wire source pin '{}' not found on node '{:?}' (Type: {})",
            wire.source_pin, wire.source_node, src_type.0
        );

        // Validating Target
        let dst_type = world_ref
            .entity(dst_entity)
            .get::<tonarack::core::module::ModuleTypeComponent>()
            .unwrap();
        let dst_module = registry.get(&dst_type.0).unwrap();
        let dst_def = dst_module.spawn_audio_node().definition();
        let dst_pin_exists = dst_def.inputs.iter().any(|p| p.name == wire.target_pin);
        assert!(
            dst_pin_exists,
            "Wire target pin '{}' not found on node '{:?}' (Type: {})",
            wire.target_pin, wire.target_node, dst_type.0
        );
    }
}

fn find_entity_by_id(world: &mut World, id: tonarack::audio::graph::NodeId) -> Option<Entity> {
    let mut q = world.query::<(Entity, &tonarack::audio::graph::NodeId)>();
    for (e, node_id) in q.iter(world) {
        if *node_id == id {
            return Some(e);
        }
    }
    None
}
