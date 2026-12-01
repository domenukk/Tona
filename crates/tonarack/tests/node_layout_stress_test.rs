#[cfg(test)]
mod tests {
    use bevy::{prelude::*, ui::UiScale};
    use tonarack::{
        audio::graph::NodeId,
        ui::{
            layout_jobs::update_node_port_locations,
            view_map::NodeViewMap,
            widgets::{
                node::{NodePortLocations, spawn_node_shell},
                ports::{SpawnPortParams, spawn_port},
            },
        },
    };
    use uuid::Uuid;

    #[test]
    fn test_node_layout_stress() {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::transform::TransformPlugin);
        app.add_plugins(bevy::input::InputPlugin);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.add_plugins(bevy::window::WindowPlugin::default());

        app.init_asset::<Shader>();
        app.init_asset::<Image>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<ColorMaterial>>();
        app.init_resource::<Assets<TextureAtlasLayout>>();
        app.init_asset::<Font>();

        app.init_resource::<UiScale>();
        app.init_resource::<NodeViewMap>();
        app.init_resource::<tonarack::core::state::TonaRackState>();

        app.add_plugins(bevy::text::TextPlugin);
        app.add_plugins(bevy::picking::DefaultPickingPlugins);
        app.add_plugins(bevy::ui::UiPlugin);

        app.add_systems(
            PostUpdate,
            (
                update_node_port_locations.after(bevy::ui::UiSystems::Layout),
                tonarack::ui::editor::sync_world_transform_from_style
                    .after(bevy::ui::UiSystems::Layout),
            ),
        );

        // Spawn Window and Camera
        app.world_mut().spawn((
            Node {
                position_type: PositionType::Absolute,
                ..default()
            },
            tonarack::ui::editor::ManualLayoutSync,
            Name::new("OutputWrapper"),
        ));
        app.world_mut().spawn((
            Window {
                resolution: bevy::window::WindowResolution::new(1920, 1080),
                ..default()
            },
            bevy::window::PrimaryWindow,
        ));
        app.world_mut().spawn((
            Camera2d,
            Camera::default(),
            Projection::Orthographic(OrthographicProjection::default_2d()),
            Transform::default(),
            GlobalTransform::default(),
            bevy::ui::IsDefaultUiCamera,
        ));

        let node_id = NodeId(Uuid::new_v4());
        let pos = Vec2::new(100.0, 100.0);

        let node_entity;
        let num_ports = 50;

        {
            use bevy::ecs::system::SystemState;
            let mut system_state: SystemState<(Commands, Res<AssetServer>)> =
                SystemState::new(app.world_mut());
            let (mut commands, asset_server) = system_state.get_mut(app.world_mut()).unwrap();

            let ui_ids = spawn_node_shell(&mut commands, &asset_server, "Stress Node", pos);
            node_entity = ui_ids.root;

            commands
                .entity(node_entity)
                .insert((node_id, NodePortLocations::default()));

            // Spawn many inputs
            for i in 0..num_ports {
                spawn_port(
                    &mut commands,
                    SpawnPortParams {
                        asset_server: &asset_server,
                        parent: ui_ids.inputs,
                        pin_id: &format!("in_{i}"),
                        data_type: tonarack::audio::graph::DataType::Audio,
                        is_input: true,
                        is_required: false,
                        documentation: "testing input",
                        node_id,
                    },
                );
            }

            // Spawn many outputs
            for i in 0..num_ports {
                spawn_port(
                    &mut commands,
                    SpawnPortParams {
                        asset_server: &asset_server,
                        parent: ui_ids.outputs,
                        pin_id: &format!("out_{i}"),
                        data_type: tonarack::audio::graph::DataType::Audio,
                        is_input: false,
                        is_required: false,
                        documentation: "testing output",
                        node_id,
                    },
                );
            }

            system_state.apply(app.world_mut());
        }

        app.world_mut()
            .resource_mut::<NodeViewMap>()
            .node_entities
            .insert(node_id, node_entity);

        // Run frames
        for _ in 0..10 {
            app.update();
            app.update();
        }

        // Assertions
        let node_layout = app.world().get::<ComputedNode>(node_entity).unwrap();
        let node_size = node_layout.size();

        println!("Node Size: {node_size:?}");

        // With column wrapping enabled (MAX_PORT_COLUMN_HEIGHT = 420px), 50 ports wrap
        // into multiple horizontal columns, capping height (~454px) instead of exceeding 1000px.
        assert!(
            node_size.y <= 500.0 && node_size.y >= 400.0,
            "Node height should be bounded by MAX_PORT_COLUMN_HEIGHT! Size: {node_size:?}"
        );

        // Check that port text doesn't leak out (we assume if container is wide enough, it doesn't).
        // Let's check container sizes.
        let mut q_containers = app.world_mut().query::<(
            &ComputedNode,
            Option<&tonarack::ui::widgets::node::NodeInputContainer>,
            Option<&tonarack::ui::widgets::node::NodeOutputContainer>,
        )>();
        for (comp_node, is_in, is_out) in q_containers.iter(app.world()) {
            if is_in.is_some() || is_out.is_some() {
                println!("Container Size: {:?}", comp_node.size());
                // Container width should be at least 32 (min_width) but if ports are there, it might be wider.
                // But it should NOT be 0 or very small.
                assert!(
                    comp_node.size().x >= 24.0,
                    "Container width too small! Size: {:?}",
                    comp_node.size()
                );
                assert!(
                    comp_node.size().y <= 500.0 && comp_node.size().y >= 400.0,
                    "Container height should be bounded by MAX_PORT_COLUMN_HEIGHT! Size: {:?}",
                    comp_node.size()
                );
            }
        }
    }
}
