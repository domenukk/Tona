use std::collections::HashMap;

use bevy::{camera::visibility::RenderLayers, prelude::*};
use tonarack::{
    audio::graph::{AudioGraph, NodeDefinitionComponent, NodeId},
    core::state::{NodeData, NodeMetadata, TonaRackState},
    ui::{
        editor::{CableCamera, GraphEditorWorld},
        widgets::{
            cables_3d::{Cable3d, Cables3dPlugin, PortVisualMap},
            node::NodePortLocations,
        },
    },
};
use uuid::Uuid;

/// Verifies that cable segment endpoints (first and last) exactly match the
/// positions stored in the `PortVisualMap` after physics settle.
///
/// This is the definitive cable-to-port alignment test: it sets up two nodes
/// with ports, seeds the `PortVisualMap` with known world-space positions,
/// runs several frames for cable physics to converge, then asserts the cable
/// endpoints are within 1px of the seeded positions.
#[test]
fn cable_endpoints_align_with_port_visual_map() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_asset::<Mesh>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<Image>();
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    app.init_resource::<tonarack::ui::view_map::NodeViewMap>();
    app.insert_resource(bevy::ui::UiScale(1.0));
    app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
    app.add_plugins(bevy::gizmos::GizmoPlugin);
    app.add_plugins(bevy::window::WindowPlugin::default());
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(Cables3dPlugin);

    let id_src = NodeId(Uuid::new_v4());
    let id_tgt = NodeId(Uuid::new_v4());
    let src_pos = Vec2::new(100.0, 100.0);
    let tgt_pos = Vec2::new(400.0, 200.0);

    // These are the KNOWN world-space port positions we'll seed into the PortVisualMap.
    // They simulate where the PortCircle centers would be after full UI layout.
    let src_port_world = Vec3::new(-520.0, 250.0, 0.0);
    let tgt_port_world = Vec3::new(-235.0, 150.0, 0.0);

    // Populate TonaRackState with known node positions.
    {
        let mut state = app.world_mut().resource_mut::<TonaRackState>();
        state.nodes.insert(
            id_src.0,
            NodeData {
                name: None,
                position: src_pos,
                state: Box::new(()),
                metadata: NodeMetadata::default(),
                group_id: None,
            },
        );
        state.nodes.insert(
            id_tgt.0,
            NodeData {
                name: None,
                position: tgt_pos,
                state: Box::new(()),
                metadata: NodeMetadata::default(),
                group_id: None,
            },
        );
    }

    // Add a wire between the two nodes.
    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.wires.push(tonarack::audio::graph::Wire {
            source_node: id_src,
            source_pin: "out".to_string(),
            target_node: id_tgt,
            target_pin: "in".to_string(),
        });
    }

    // Seed the PortVisualMap with known positions. This is what the real
    // `update_port_visual_map` system produces after UI layout — we bypass
    // the layout pipeline (which requires a GPU/window) and inject directly.
    {
        let mut port_map = app.world_mut().resource_mut::<PortVisualMap>();
        port_map
            .map
            .insert((id_src, "out".to_string()), (src_port_world, false));
        port_map
            .map
            .insert((id_tgt, "in".to_string()), (tgt_port_world, true));
    }

    // Spawn minimal node entities (NodeId + NodePortLocations + NodeDefinitionComponent).
    let src_definition = audio_engine::graph::NodeDefinition {
        name: "TestSrc".to_string(),
        outputs: vec![audio_engine::graph::PortDefinition {
            name: "out".to_string(),
            data_types: vec![tonarack::audio::graph::DataType::Audio],
            documentation: String::new(),
            required: audio_engine::graph::PortType::Optional,
            group: None,
            group_index: None,
        }],
        ..Default::default()
    };
    let _src_entity = app
        .world_mut()
        .spawn((
            Node {
                left: Val::Px(src_pos.x),
                top: Val::Px(src_pos.y),
                ..default()
            },
            id_src,
            NodePortLocations {
                inputs: HashMap::default(),
                outputs: [("out".to_string(), Vec2::new(20.0, 15.0))].into(),
            },
            NodeDefinitionComponent(src_definition),
            Transform::default(),
            GlobalTransform::default(),
            bevy::ui::UiTransform::default(),
            ComputedNode::default(),
        ))
        .id();

    let tgt_definition = audio_engine::graph::NodeDefinition {
        name: "TestTgt".to_string(),
        inputs: vec![audio_engine::graph::PortDefinition {
            name: "in".to_string(),
            data_types: vec![tonarack::audio::graph::DataType::Audio],
            documentation: String::new(),
            required: audio_engine::graph::PortType::Optional,
            group: None,
            group_index: None,
        }],
        ..Default::default()
    };
    let _tgt_entity = app
        .world_mut()
        .spawn((
            Node {
                left: Val::Px(tgt_pos.x),
                top: Val::Px(tgt_pos.y),
                ..default()
            },
            id_tgt,
            NodePortLocations {
                inputs: [("in".to_string(), Vec2::new(5.0, 15.0))].into(),
                outputs: HashMap::default(),
            },
            NodeDefinitionComponent(tgt_definition),
            Transform::default(),
            GlobalTransform::default(),
            bevy::ui::UiTransform::default(),
            ComputedNode::default(),
        ))
        .id();

    // Spawn GraphEditorWorld.
    app.world_mut().spawn((
        GraphEditorWorld,
        Transform::default(),
        GlobalTransform::default(),
        bevy::ui::UiTransform::default(),
        bevy::ui::UiGlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));

    // Spawn Camera with viewport matching a 1280×720 window.
    app.world_mut().spawn((
        CableCamera,
        Camera2d,
        Camera {
            viewport: Some(bevy::camera::Viewport {
                physical_position: UVec2::ZERO,
                physical_size: UVec2::new(1280, 720),
                depth: 0.0..1.0,
            }),
            ..default()
        },
        Projection::Orthographic(OrthographicProjection::default_2d()),
        Transform::default(),
        GlobalTransform::default(),
        RenderLayers::layer(0),
    ));

    // Run enough frames for cable spawning + physics settle.
    for _ in 0..20 {
        app.update();
    }

    // Verify a Cable3d was spawned.
    let mut cable_query = app.world_mut().query::<&Cable3d>();
    let cables: Vec<_> = cable_query.iter(app.world()).collect();
    assert!(!cables.is_empty(), "A Cable3d must be spawned for the wire");

    let cable = cables[0];
    assert!(
        cable.segments.len() >= 2,
        "Cable must have at least 2 segments"
    );

    let cable_start = cable.segments[0];
    let cable_end = cable.segments[cable.segments.len() - 1];

    println!("Cable start: {cable_start:?}");
    println!("Cable end: {cable_end:?}");
    println!("Expected start (seeded): {src_port_world:?}");
    println!("Expected end (seeded): {tgt_port_world:?}");

    // Cable endpoints must be within 1px of the seeded PortVisualMap positions.
    let start_distance = (cable_start - src_port_world).length();
    let end_distance = (cable_end - tgt_port_world).length();
    println!("Start distance: {start_distance}px, End distance: {end_distance}px");

    assert!(
        start_distance < 1.0,
        "Cable start must be within 1px of source port position \
         (seeded={src_port_world:?}, cable={cable_start:?}, distance={start_distance}px)"
    );
    assert!(
        end_distance < 1.0,
        "Cable end must be within 1px of target port position \
         (seeded={tgt_port_world:?}, cable={cable_end:?}, distance={end_distance}px)"
    );

    // Endpoints must be at different positions (nodes are far apart).
    let endpoint_distance = (cable_start - cable_end).length();
    assert!(
        endpoint_distance > 10.0,
        "Cable endpoints must be at different positions for separated nodes, \
         got distance {endpoint_distance}"
    );

    println!("PASS: Cable endpoints align exactly with PortVisualMap positions");
}
