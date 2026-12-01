use bevy::{prelude::*, ui::UiScale};
use tonarack::{
    audio::graph::{AudioGraph, DataType, NodeId},
    core::state::TonaRackState,
    ui::{
        editor::{GraphEditorPlugin, GraphEditorWorld},
        theme::ThemePlugin,
        view_map::ViewMapPlugin,
        widgets::{
            cables_3d::{Cable3d, Cables3dPlugin},
            node::NodePortLocations,
            ports::{Port, PortPlugin},
        },
    },
};

// Minimal plugins setup for headless testing
#[test]
fn test_logical_cable_alignment() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<Font>();

    app.init_asset::<Image>();

    app.add_plugins(bevy::window::WindowPlugin::default());
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::input::InputPlugin);

    // Picking Support
    app.add_plugins(bevy::picking::DefaultPickingPlugins);
    app.add_plugins(bevy::text::TextPlugin);
    app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
    app.add_plugins(bevy::gizmos::GizmoPlugin); // For cable debug gizmos

    app.add_plugins(bevy::core_pipeline::CorePipelinePlugin);
    app.add_plugins(bevy::ui::UiPlugin);

    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    app.add_plugins(ThemePlugin);
    app.add_plugins(ViewMapPlugin);
    app.add_plugins(Cables3dPlugin);
    app.add_plugins(PortPlugin);
    app.add_plugins(GraphEditorPlugin);

    // Setup — must run after spawn_graph_editor so GraphEditorWorld exists
    app.add_systems(
        Startup,
        setup_logical_test.after(tonarack::ui::editor::spawn_graph_editor),
    );

    // Run Frames to Settle Layout
    for i in 0..20 {
        app.update();
        println!("Frame {i} complete");
    }

    // 1. Check Initial Alignment
    check_alignment(&mut app, "Initial State");

    // 2. Zoom In (Scale 2.0)
    println!(">>> SETTING ZOOM TO 2.0");
    set_zoom(&mut app, 2.0);
    for _ in 0..10 {
        app.update();
    }
    check_alignment(&mut app, "Zoom 2.0");

    // 3. Move Node
    println!(">>> MOVING NODE");
    move_node(&mut app, Vec2::new(100.0, 50.0));
    for _ in 0..10 {
        app.update();
    }
    check_alignment(&mut app, "Moved Node");
}

fn setup_logical_test(mut commands: Commands, world_query: Query<Entity, With<GraphEditorWorld>>) {
    let node_id = NodeId::default();
    let target_id = NodeId::default();

    // Use the GraphEditorWorld already spawned by GraphEditorPlugin
    // instead of spawning a duplicate.
    let world_entity = world_query
        .iter()
        .next()
        .expect("GraphEditorWorld should be spawned by GraphEditorPlugin");

    // Spawn Node 1 (Source)
    let node1 = commands
        .spawn((
            Node {
                width: Val::Px(100.0),
                height: Val::Px(100.0),
                left: Val::Px(50.0),
                top: Val::Px(50.0),
                position_type: PositionType::Absolute,
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            tonarack::ui::widgets::node::NodeBody,
            // Add NodePortLocations explicitly though spawn_node_shell usually adds it
            // But we are manually spawning here
            NodePortLocations::default(),
            node_id,
        ))
        .id();

    // Spawn Output Container (needed for layout_jobs)
    let out_cont = commands
        .spawn((
            Node::default(),
            tonarack::ui::widgets::node::NodeOutputContainer,
        ))
        .id();

    // Spawn Port
    let port1 = commands
        .spawn((
            Node {
                width: Val::Px(10.0),
                height: Val::Px(10.0),
                ..default()
            },
            Port {
                node_id,
                pin_id: "out".to_string(),
                is_input: false,
                data_type: DataType::Audio,
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();

    commands.entity(out_cont).add_child(port1);
    commands.entity(node1).add_child(out_cont);
    commands.entity(world_entity).add_child(node1);

    // Push wire to AudioGraph — reconcile_cables will spawn the Cable3d.
    commands.queue(move |world: &mut World| {
        let mut graph = world.resource_mut::<AudioGraph>();
        graph.wires.push(tonarack::audio::graph::Wire {
            source_node: node_id,
            source_pin: "out".to_string(),
            target_node: target_id,
            target_pin: "in".to_string(),
        });
    });
}

fn check_alignment(app: &mut App, phase: &str) {
    println!("\n=== CHECK: {phase} ===");
    let world = app.world_mut();

    let cables: Vec<_> = world.query::<(Entity, &Cable3d)>().iter(world).collect();
    if cables.is_empty() {
        println!("WARNING: No cables found!");
        return;
    }
    let (_, cable) = cables[0];
    let p0_local = cable.segments[0];

    // Convert Cable Local -> Global
    // Cable is child of GraphEditorWorld.
    let (_w_e, w_gt) = world
        .query_filtered::<(Entity, &GlobalTransform), With<GraphEditorWorld>>()
        .single(world)
        .unwrap();

    // Scale Check
    println!("World Scale: {:?}", w_gt.compute_transform().scale);

    let p0_global = w_gt.transform_point(p0_local);

    // 2. Get Port Global
    let mut port_global = Vec3::ZERO;
    let mut found = false;
    for (_e, p, gt) in world
        .query::<(Entity, &Port, &GlobalTransform)>()
        .iter(world)
    {
        if p.pin_id == "out" {
            port_global = gt.translation();
            found = true;
            break;
        }
    }
    assert!(found, "Port not found!");

    let diff = p0_global.distance(port_global);
    println!("Port Global: {port_global:?}");
    println!("Cable Global: {p0_global:?} (Local: {p0_local:?})");
    println!("Diff: {diff}");

    assert!(
        diff <= 1.0,
        "ALIGNMENT FAILURE in phase '{phase}'! Diff: {diff}"
    );
    println!("SUCCESS: Alignment OK");
}

fn move_node(app: &mut App, pos: Vec2) {
    let world = app.world_mut();
    let mut q = world.query_filtered::<&mut Node, With<tonarack::ui::widgets::node::NodeBody>>();
    for mut node in q.iter_mut(world) {
        node.left = Val::Px(pos.x);
        node.top = Val::Px(pos.y);
    }
}

fn set_zoom(app: &mut App, scale: f32) {
    let mut ui_scale = app.world_mut().resource_mut::<UiScale>();
    ui_scale.0 = scale;
}
