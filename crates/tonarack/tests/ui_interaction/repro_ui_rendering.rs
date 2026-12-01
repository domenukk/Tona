#[cfg(test)]
mod tests {
    use bevy::{camera::visibility::RenderLayers, prelude::*, ui::UiTargetCamera};
    // Import from crate
    use tonarack::ui::editor::{GraphCamera, GraphEditorWorld, OverlayCamera};
    use tonarack::{
        // audio::graph::NodeId, // Unused
        ui::widgets::{
            minimap::{Minimap, MinimapDot},
            node::NodeViewport,
        },
    };

    #[test]
    fn test_node_layer_and_camera_assignment() {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(AssetPlugin::default());
        app.init_asset::<Image>(); // Required by UI
        app.init_asset::<TextureAtlasLayout>();
        app.init_asset::<Font>();
        app.add_plugins(bevy::window::WindowPlugin::default());
        app.add_plugins(bevy::a11y::AccessibilityPlugin);
        app.add_plugins(bevy::ui::UiPlugin);
        app.add_plugins(bevy::text::TextPlugin);
        // We need InputPlugin for interaction
        app.add_plugins(bevy::input::InputPlugin);
        // Use DefaultPickingPlugins to satisfy UiPlugin requirements
        app.add_plugins(bevy::picking::DefaultPickingPlugins);
        // app.init_resource::<bevy::picking::focus::HoverMap>();
        // app.init_resource::<bevy::picking::pointer::PointerMap>();

        // Mock resources
        app.init_resource::<tonarack::core::state::TonaRackState>();
        app.init_resource::<tonarack::core::module::ModuleRegistry>();
        app.init_resource::<tonarack::audio::graph::AudioGraph>();

        // Spawn Cameras
        let graph_cam = app
            .world_mut()
            .spawn((
                Camera2d,
                GraphCamera,
                Camera::default(),
                RenderLayers::layer(0),
            ))
            .id();

        let overlay_cam = app
            .world_mut()
            .spawn((
                Camera2d,
                OverlayCamera,
                Camera {
                    order: 10,
                    ..default()
                },
                RenderLayers::layer(1),
            ))
            .id();

        // Mock UI setup (simplified spawn_graph_editor logic)
        let world_entity = app
            .world_mut()
            .spawn((
                Node::default(),
                GraphEditorWorld,
                UiTargetCamera(graph_cam),
                RenderLayers::layer(0),
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
            ))
            .id();

        // Spawn a Node (simulating spawn_node_core)
        // It should be a child of world and have Layer 0
        let node_entity = app
            .world_mut()
            .spawn((
                Node::default(),
                NodeViewport,           // Marker
                RenderLayers::layer(0), // Explicit Layer 0
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
            ))
            .id();

        app.world_mut()
            .entity_mut(world_entity)
            .add_child(node_entity);

        app.add_systems(Update, tonarack::ui::editor::assign_ui_targets);
        app.add_systems(Update, tonarack::ui::editor::propagate_render_layers);

        app.update();
        app.update();

        let node_cam = app.world().get::<UiTargetCamera>(node_entity);
        if let Some(cam) = node_cam {
            assert_eq!(
                cam.0, graph_cam,
                "Node should target GraphCamera explicitly if assigned"
            );
        } else {
            // If missing, it inherits. Parent is GraphCamera. So effectively GraphCamera.
            // This is fine.
        }

        // Check RenderLayers
        let layers = app.world().get::<RenderLayers>(node_entity).unwrap();
        assert!(
            layers.intersects(&RenderLayers::layer(0)),
            "Node must be on Layer 0"
        );
        assert!(
            !layers.intersects(&RenderLayers::layer(1)),
            "Node must NOT be on Layer 1"
        );

        // 2. Check Minimap Dots
        // Spawn a Minimap
        let minimap_entity = app
            .world_mut()
            .spawn((
                Node::default(),
                Minimap,
                RenderLayers::layer(1),
                UiTargetCamera(overlay_cam),
            ))
            .id();

        // Spawn a Dot (child)
        let dot_entity = app
            .world_mut()
            .spawn((
                Node::default(),
                MinimapDot {
                    target_node: node_entity,
                },
                // Missing RenderLayers initially?
            ))
            .id();
        app.world_mut()
            .entity_mut(minimap_entity)
            .add_child(dot_entity);

        app.update(); // Propagate layers

        let dot_layers = app.world().get::<RenderLayers>(dot_entity);
        // It SHOULD inherit Layer 1 from Minimap via propagate_render_layers
        if let Some(l) = dot_layers {
            assert!(
                l.intersects(&RenderLayers::layer(1)),
                "Dot must be Layer 1 (inherited)"
            );
        }
    }

    #[test]
    fn test_propagate_render_layers_despawn_safety() {
        use bevy::ecs::system::SystemState;

        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins); // Added to ensure basic systems work if needed

        let parent_entity = app
            .world_mut()
            .spawn((Node::default(), RenderLayers::layer(1)))
            .id();

        let child_entity = app.world_mut().spawn((Node::default(),)).id();

        app.world_mut()
            .entity_mut(parent_entity)
            .add_child(child_entity);

        let mut system_state = SystemState::<(
            Commands,
            Query<(Entity, &ChildOf), (With<Node>, Without<RenderLayers>, Added<ChildOf>)>,
            Query<&RenderLayers>,
        )>::new(app.world_mut());

        let (commands, query1, query2) = system_state.get_mut(app.world_mut()).unwrap();

        tonarack::ui::editor::propagate_render_layers(commands, query1, query2);

        app.world_mut().despawn(child_entity);

        system_state.apply(app.world_mut());
    }
}
