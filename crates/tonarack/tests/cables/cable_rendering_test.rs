#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use bevy::camera::visibility::RenderLayers; // Fixed paths
    use bevy::prelude::*;
    use tonarack::{
        audio::graph::{AudioGraph, NodeId},
        core::state::{NodeMetadata, TonaRackState},
        ui::{
            editor::CableCamera,
            widgets::cables_3d::{Cable3d, Cables3dPlugin},
        },
    };
    use uuid::Uuid;

    #[test]
    fn test_cable_spawning_and_components() {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(AssetPlugin::default());
        app.init_asset::<Mesh>();
        app.init_asset::<ColorMaterial>();
        app.init_asset::<Image>(); // Required by camera_system
        app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
        app.init_resource::<TonaRackState>();
        app.init_resource::<tonarack::ui::view_map::NodeViewMap>();
        app.insert_resource(bevy::ui::UiScale(1.0));
        app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
        app.add_plugins(bevy::gizmos::GizmoPlugin);

        // Mock Window for Cables3dPlugin (it queries Window)
        app.add_plugins(bevy::window::WindowPlugin::default());
        app.add_plugins(bevy::transform::TransformPlugin);

        app.add_plugins(Cables3dPlugin);

        let id_src = NodeId(Uuid::new_v4());
        let id_tgt = NodeId(Uuid::new_v4());

        // Populate TonaRackState with node positions for fallback anchor calculation
        {
            let mut state = app.world_mut().resource_mut::<TonaRackState>();
            let src_node_data = tonarack::core::state::NodeData {
                name: None,
                position: Vec2::new(100.0, 100.0),
                state: Box::new(()),
                metadata: NodeMetadata::default(),
                group_id: None,
            };
            state.nodes.insert(id_src.0, src_node_data);
            let tgt_node_data = tonarack::core::state::NodeData {
                name: None,
                position: Vec2::new(300.0, 300.0),
                state: Box::new(()),
                metadata: NodeMetadata::default(),
                group_id: None,
            };
            state.nodes.insert(id_tgt.0, tgt_node_data);
        }

        // Add a wire
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.wires.push(tonarack::audio::graph::Wire {
            source_node: id_src,
            source_pin: "Out".to_string(),
            target_node: id_tgt,
            target_pin: "In".to_string(),
        });

        // Create Nodes with PortLocations
        let src_entity = app
            .world_mut()
            .spawn((
                Node {
                    left: Val::Px(100.0),
                    top: Val::Px(100.0),
                    ..default()
                },
                id_src,
                tonarack::ui::widgets::node::NodePortLocations {
                    inputs: HashMap::default(),
                    outputs: [(
                        "Out".to_string(),
                        Vec2::ZERO, // Offset 0,0 relative to Node
                    )]
                    .into(),
                },
                Transform::default(),
                GlobalTransform::default(),
                bevy::ui::UiTransform::default(),
                ComputedNode::default(),
            ))
            .id();

        let src_port = app
            .world_mut()
            .spawn((
                tonarack::ui::widgets::ports::Port {
                    pin_id: "Out".to_string(),
                    node_id: id_src,
                    is_input: false,
                    data_type: tonarack::audio::graph::DataType::Audio,
                },
                Transform::default(),
                GlobalTransform::default(),
                bevy::ui::UiTransform::default(),
                ComputedNode::default(),
            ))
            .id();
        app.world_mut()
            .entity_mut(src_port)
            .set_parent_in_place(src_entity);
        let src_circle = app
            .world_mut()
            .spawn((
                tonarack::ui::widgets::ports::PortCircle,
                Transform::default(),
                GlobalTransform::default(),
                bevy::ui::UiTransform::default(),
                ComputedNode::default(),
            ))
            .id();
        app.world_mut()
            .entity_mut(src_circle)
            .set_parent_in_place(src_port);

        let tgt_entity = app
            .world_mut()
            .spawn((
                Node {
                    left: Val::Px(300.0),
                    top: Val::Px(300.0),
                    ..default()
                },
                id_tgt,
                tonarack::ui::widgets::node::NodePortLocations {
                    inputs: [("In".to_string(), Vec2::ZERO)].into(),
                    outputs: HashMap::default(),
                },
                Transform::default(),
                GlobalTransform::default(),
                bevy::ui::UiTransform::default(),
                ComputedNode::default(),
            ))
            .id();

        let tgt_port = app
            .world_mut()
            .spawn((
                tonarack::ui::widgets::ports::Port {
                    pin_id: "In".to_string(),
                    node_id: id_tgt,
                    is_input: true,
                    data_type: tonarack::audio::graph::DataType::Audio,
                },
                Transform::default(),
                GlobalTransform::default(),
                bevy::ui::UiTransform::default(),
                ComputedNode::default(),
            ))
            .id();
        app.world_mut()
            .entity_mut(tgt_port)
            .set_parent_in_place(tgt_entity);
        let tgt_circle = app
            .world_mut()
            .spawn((
                tonarack::ui::widgets::ports::PortCircle,
                Transform::default(),
                GlobalTransform::default(),
                bevy::ui::UiTransform::default(),
                ComputedNode::default(),
            ))
            .id();
        app.world_mut()
            .entity_mut(tgt_circle)
            .set_parent_in_place(tgt_port);

        // Register in NodeViewMap and TonaRackState
        {
            let mut node_view = app
                .world_mut()
                .resource_mut::<tonarack::ui::view_map::NodeViewMap>();
            node_view.node_entities.insert(id_src, src_entity);
            node_view.node_entities.insert(id_tgt, tgt_entity);

            let mut state = app
                .world_mut()
                .resource_mut::<tonarack::core::state::TonaRackState>();
            state.nodes.insert(
                id_src.0,
                tonarack::core::state::NodeData {
                    name: None,
                    position: Vec2::new(100.0, 100.0),
                    state: Box::<tonarack::core::data_model::GlobalSettings>::default(),
                    metadata: NodeMetadata::default(),
                    group_id: None,
                },
            );
            state.nodes.insert(
                id_tgt.0,
                tonarack::core::state::NodeData {
                    name: None,
                    position: Vec2::new(300.0, 300.0),
                    state: Box::<tonarack::core::data_model::GlobalSettings>::default(),
                    metadata: NodeMetadata::default(),
                    group_id: None,
                },
            );
        }

        // Spawn GraphEditorWorld
        app.world_mut().spawn((
            tonarack::ui::editor::GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
            bevy::ui::UiTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ));

        // Manually spawn the camera so reconcile_cables can find it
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

        for _ in 0..6 {
            app.update();
        }

        let graph = app.world().resource::<AudioGraph>();
        println!("Graph wires: {:?}", graph.wires);

        // Check for Cable3d entity
        let mut cable_query = app
            .world_mut()
            .query::<(&Cable3d, &bevy::prelude::Mesh2d)>();
        let cables: Vec<_> = cable_query.iter(app.world()).collect();

        assert!(!cables.is_empty(), "Cable should spawn");

        // Check RenderLayers
        let mut layer_query = app.world_mut().query::<(&Cable3d, &RenderLayers)>();
        let layers: Vec<_> = layer_query.iter(app.world()).collect();
        assert!(!layers.is_empty(), "Cable should have RenderLayers");
        assert_eq!(
            layers[0].1,
            &RenderLayers::layer(2),
            "Cable should be on layer 2"
        );

        // Check Camera setup
        let mut cam_query = app.world_mut().query::<(&CableCamera, &RenderLayers)>();
        let _cams: Vec<_> = cam_query.iter(app.world()).collect();
        // Camera might not spawn in this test setup unless we run spawn_graph_editor logic,
        // but Cables3dPlugin setups screen space camera if it exists.

        // Camera setup is handled by Cables3dPlugin if editor.rs logic runs,
        // but since we spawned it manually above, we can just check it.

        app.update();
        app.update(); // setup_screen_space_camera runs

        let mut cam_query = app
            .world_mut()
            .query::<(&CableCamera, &RenderLayers, &Camera)>();
        let _cams: Vec<_> = cam_query.iter(app.world()).collect();
    }
}
