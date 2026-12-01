#![cfg(not(target_os = "macos"))]

use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioGraph, NodeId},
    core::{module::ModuleRegistry, state::TonaRackState},
    ui::{
        presets::setup_minimal_graph_system,
        view_map::NodeViewMap,
        widgets::cables_3d::{Cable3d, Cables3dPlugin},
    },
};

#[test]
#[cfg(not(target_os = "macos"))]
fn test_ui_layout_and_cables() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::window::WindowPlugin {
        primary_window: None,
        exit_condition: bevy::window::ExitCondition::DontExit,
        close_when_requested: false,
        ..default()
    });
    // Add UiPlugin explicitly (Layout logic)
    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::text::TextPlugin);

    // On Linux/Windows, we might still fail if Picking Plugins are missing resources, but let's try DefaultPickingPlugins.
    app.add_plugins(bevy::picking::DefaultPickingPlugins);

    // Mock Render events to satisfy systems if needed, but skipping RenderPlugin.
    app.init_asset::<bevy::prelude::Image>();
    app.init_asset::<Mesh>();
    app.init_asset::<StandardMaterial>();

    // Add Tona Plugins
    app.init_resource::<TonaRackState>();
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<NodeViewMap>();
    app.init_resource::<ModuleRegistry>();
    // Register Modules (Minimal)
    {
        let mut reg = app.world_mut().resource_mut::<ModuleRegistry>();
        reg.register::<tonarack::modules::oscillator::OscillatorModule>();

        reg.register::<tonarack::modules::reverb::ReverbModule>();
        reg.register::<tonarack::modules::output::OutputModule>();
        reg.register::<tonarack::modules::amplifier::AmplifierModule>();
        reg.register::<tonarack::modules::midi_input::MidiInputModule>();
        reg.register::<tonarack::modules::envelope::EnvelopeModule>();
        reg.register::<tonarack::modules::midi_utilities::NoteToFrequencyModule>();
        reg.register::<tonarack::modules::visualizer::VisualizerModule>();
    }

    // Manual init of assets
    app.init_resource::<Assets<Mesh>>();
    app.init_resource::<Assets<ColorMaterial>>();
    app.init_resource::<Assets<StandardMaterial>>();
    app.init_asset::<bevy::prelude::Shader>();
    app.init_asset::<bevy::prelude::Image>();
    app.init_asset::<TextureAtlasLayout>();
    // app.init_resource::<bevy::prelude::GizmoConfigStore>();
    app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
    app.add_plugins(bevy::gizmos::GizmoPlugin);

    // Add Cable Plugin
    app.add_plugins(Cables3dPlugin);

    // Add Graph Editor Systems
    app.add_systems(Startup, tonarack::ui::editor::spawn_graph_editor);
    app.add_systems(Startup, setup_minimal_graph_system);

    // Add layout system needed for cables
    app.add_systems(
        PostUpdate,
        tonarack::ui::layout_jobs::update_node_port_locations.after(bevy::ui::UiSystems::Layout),
    );

    // Add Debug System
    app.add_systems(Update, print_node_debug);

    // Initial Update
    app.update();

    // Run a few frames to let layout and systems settle
    for _ in 0..20 {
        app.update();
    }

    let cable_count_before = app
        .world_mut()
        .query::<&Cable3d>()
        .iter(app.world())
        .count();
    println!("Cables spawned initially: {cable_count_before}");
    assert!(cable_count_before > 0, "Expected cables to spawn");

    // Despawn a node visually
    let node_to_despawn = {
        let mut query = app
            .world_mut()
            .query_filtered::<Entity, With<tonarack::audio::graph::NodeId>>();
        query.iter(app.world()).next()
    };

    if let Some(entity) = node_to_despawn {
        // Remove wires from AudioGraph before despawning — mirrors production
        // RemoveNodeCommand behavior so reconcile_cables cleans up cables.
        let node_id = *app.world().get::<NodeId>(entity).unwrap();
        app.world_mut()
            .resource_mut::<AudioGraph>()
            .wires
            .retain(|w| w.source_node != node_id && w.target_node != node_id);

        println!("Despawning node visually: {entity:?}");
        tonarack::ui::world_despawn_recursive(app.world_mut(), entity);
    } else {
        panic!("No NodeId entity found to despawn");
    }

    // Run update or sync stage trigger cleanup
    app.update();
    app.update();

    let cable_count_after = app
        .world_mut()
        .query::<&Cable3d>()
        .iter(app.world())
        .count();
    println!("Cables after visual node despawn: {cable_count_after}");
    assert!(
        cable_count_after < cable_count_before,
        "Expected cables to be despawned on anchor failure. Before: {cable_count_before}, After: {cable_count_after}"
    );
}

type PrintNodeDebugQuery<'world, 'state> = Query<
    'world,
    'state,
    (
        Entity,
        &'static Node,
        &'static Transform,
        &'static GlobalTransform,
        Option<&'static Name>,
        Option<&'static ComputedNode>,
    ),
>;

#[cfg(not(target_os = "macos"))]
fn print_node_debug(nodes: PrintNodeDebugQuery) {
    for (_e, node, t, gt, name, computed) in &nodes {
        if let Some(n) = name {
            let s = n.as_str();
            // Log all UI nodes once (or if zero)
            // To avoid spam, log only if name relevant
            if s.contains("GraphEditor") || s.contains("Node:") {
                let comp_str = if let Some(c) = computed {
                    format!("Size: {:?}", c.size())
                } else {
                    "No ComputedNode".to_string()
                };

                println!(
                    "DEBUG NODE: {} | Style: L{:?} T{:?} | Trans: {:?} | Glob: {:?} | {}",
                    s,
                    node.left,
                    node.top,
                    t.translation,
                    gt.translation(),
                    comp_str
                );
            }
        }
    }
}
