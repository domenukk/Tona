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
                ports::{Port, SpawnPortParams, spawn_port},
            },
        },
    };
    use uuid::Uuid;

    #[test]
    fn test_visual_vs_logical_alignment() {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::transform::TransformPlugin);
        app.add_plugins(bevy::input::InputPlugin); // Required for UI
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

        // We also need our system

        app.add_systems(
            PostUpdate,
            (
                update_node_port_locations,
                tonarack::ui::editor::sync_world_transform_from_style,
            )
                .chain()
                .before(bevy::transform::TransformSystems::Propagate),
        );

        // Spawn Window and Camera for UI Layout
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
            // We need to ensure UI camera is active
        ));

        // Setup Scene
        let node_id = NodeId(Uuid::new_v4());
        let pos = Vec2::new(100.0, 100.0);

        let _font: Handle<Font> = app
            .world_mut()
            .resource::<AssetServer>()
            .load("fonts/FiraMono-Medium.ttf");

        let node_entity;
        let mut input_port_entity = Entity::PLACEHOLDER;

        // Custom setup closure
        {
            // Use SystemState to get Commands and AssetServer safely
            use bevy::ecs::system::SystemState;
            let mut system_state: SystemState<(Commands, Res<AssetServer>)> =
                SystemState::new(app.world_mut());
            let (mut commands, asset_server) = system_state.get_mut(app.world_mut()).unwrap();

            let ui_ids = spawn_node_shell(&mut commands, &asset_server, "Test Node", pos);
            node_entity = ui_ids.root;

            // Add NodeId and NodePortLocations to root
            commands
                .entity(node_entity)
                .insert((node_id, NodePortLocations::default()));

            spawn_port(
                &mut commands,
                SpawnPortParams {
                    asset_server: &asset_server,
                    parent: ui_ids.inputs,
                    pin_id: "in_1",
                    data_type: tonarack::audio::graph::DataType::Audio,
                    is_input: true,
                    is_required: false,
                    documentation: "testing input",
                    node_id,
                },
            );

            // Apply commands
            system_state.apply(app.world_mut());
        }

        // Map it
        app.world_mut()
            .resource_mut::<NodeViewMap>()
            .node_entities
            .insert(node_id, node_entity);

        // Run Frames for Layout
        // UI Layout can take a couple frames to propagate (Parent -> Child -> Computed).
        for _ in 0..10 {
            // Run update loop TWICE to ensure Layout consumes the Style changes from update_node_port_locations
            app.update();
            app.update();
        }

        // Only one input port exists; find it by querying for Port component.
        let mut q = app.world_mut().query::<(Entity, &Port)>();
        for (e, p) in q.iter(app.world()) {
            if p.pin_id == "in_1" {
                input_port_entity = e;
                break;
            }
        }

        assert!(
            input_port_entity != Entity::PLACEHOLDER,
            "Port entity not found!"
        );

        // Check Results
        let port_location_logical = {
            let locs = app.world().get::<NodePortLocations>(node_entity).unwrap();
            locs.inputs.get("in_1").copied().unwrap()
        };

        let node_global_transform = *app
            .world()
            .get::<bevy::ui::UiGlobalTransform>(node_entity)
            .unwrap();
        let mut exact_circle_entity = input_port_entity;
        let mut stack = vec![input_port_entity];
        while let Some(current) = stack.pop() {
            if app
                .world()
                .get::<tonarack::ui::widgets::ports::PortCircle>(current)
                .is_some()
            {
                exact_circle_entity = current;
                break;
            }
            if let Some(children) = app.world().get::<Children>(current) {
                for &child in children {
                    stack.push(child);
                }
            }
        }

        let port_global_transform = *app
            .world()
            .get::<bevy::ui::UiGlobalTransform>(exact_circle_entity)
            .unwrap();

        // Fetch ComputedNode to get size
        let node_layout = app.world().get::<ComputedNode>(node_entity).unwrap();
        let node_size = node_layout.size();

        let node_pos = node_global_transform.as_daffine2().translation.as_vec2();
        let port_pos = port_global_transform.as_daffine2().translation.as_vec2();

        // GlobalTransform is Center-based Y-Up (standard Bevy 2D).
        // UI Layout logic (Logical Offset) is Top-Left Y-Down (standard UI).

        // Calculate Top-Left of Node in World Space
        let node_top_left = Vec2::new(
            node_pos.x - node_size.x / 2.0,
            node_pos.y - node_size.y / 2.0,
        );

        // Calculate Port Offset relative to Top-Left
        let visual_offset = Vec2::new(port_pos.x - node_top_left.x, port_pos.y - node_top_left.y);

        println!("Logical Offset (NodePortLocations): {port_location_logical:?}");
        println!("Visual Offset (Calculated from GT): {visual_offset:?}");

        // Analyze Mismatch
        let diff = visual_offset - port_location_logical;
        println!("Discrepancy: {diff:?}");

        assert!(
            diff.length() < 2.0, // Allow small float error
            "Mismatch between Visual and Logical Port Position! Diff: {diff}"
        );
    }
}
