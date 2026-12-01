use bevy::prelude::*;
use tonarack::{
    audio::graph::NodeId,
    core::{module::ModuleRegistry, state::TonaRackState},
    modules::output::MasterOutputNode,
    ui::ui_actions::{DynamicNodeParams, SpawnNodeOptions, spawn_node_dynamic},
};

#[test]
fn test_output_node_has_master_marker_on_root() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    // Required resources
    app.init_resource::<TonaRackState>();
    app.init_resource::<ModuleRegistry>();
    app.init_asset::<Font>();
    app.init_asset::<Image>();
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);

    // Register Output Module
    {
        let mut registry = app.world_mut().resource_mut::<ModuleRegistry>();
        registry.register::<tonarack::modules::output::OutputModule>();
    }

    // Spawn Output Node directly via dynamic spawn
    app.world_mut().spawn_empty(); // dummy to get commands? No, need system context or World
    // We can run a system to spawn it
    app.add_systems(Startup, spawn_output_node_system);
    app.update();

    // Verify
    let world = app.world_mut();

    // Find entity with NodeId and HelperNodeName("Output")
    let mut node_query =
        world.query_filtered::<(Entity, &NodeId), With<tonarack::audio::graph::HelperNodeName>>();
    let found_root = if let Some((entity, id)) = node_query.iter(world).next() {
        println!("Found output node entity {entity:?} with id {id:?}");
        Some(entity)
    } else {
        None
    };

    assert!(found_root.is_some(), "Output node should have been spawned");
    let root_entity = found_root.unwrap();

    // Check if root has MasterOutputNode
    let has_marker = world.entity(root_entity).contains::<MasterOutputNode>();

    // Debug: Check children for marker
    let children_have_marker = world.query::<&MasterOutputNode>().iter(world).count() > 0;

    println!("Root Entity: {root_entity:?}, Has Marker: {has_marker}");
    println!("Total Marker Count in World: {children_have_marker}");

    assert!(
        has_marker,
        "Output Node Root Entity MUST have MasterOutputNode component for backend sync to find it!"
    );
}

fn spawn_output_node_system(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    registry: Res<ModuleRegistry>,
    mut state: ResMut<TonaRackState>,
) {
    spawn_node_dynamic(
        &mut commands,
        &asset_server,
        &registry,
        &mut state,
        DynamicNodeParams {
            name: "Output",
            pos: Vec2::ZERO,
            options: SpawnNodeOptions::default(),
        },
    );
}
