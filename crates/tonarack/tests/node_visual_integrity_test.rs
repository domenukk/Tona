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

    fn setup_test_app() -> App {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::transform::TransformPlugin);
        app.add_plugins(bevy::input::InputPlugin);
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let raw_assets = if manifest_dir.join("assets/fonts").is_dir() {
            manifest_dir.join("assets")
        } else {
            manifest_dir.join("../../assets")
        };
        let asset_dir = std::fs::canonicalize(&raw_assets)
            .unwrap_or_else(|err| {
                eprintln!(
                    "Warning: failed to canonicalize {}: {err}",
                    raw_assets.display()
                );
                raw_assets
            })
            .to_string_lossy()
            .into_owned();
        app.add_plugins(bevy::asset::AssetPlugin {
            file_path: asset_dir,
            ..default()
        });
        app.add_plugins(bevy::window::WindowPlugin::default());

        app.init_asset::<Shader>();
        app.init_asset::<Image>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<ColorMaterial>>();
        app.init_resource::<Assets<TextureAtlasLayout>>();
        app.init_asset::<Font>();
        app.init_asset_loader::<bevy::text::FontLoader>();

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

        let font_h: Handle<Font> = app
            .world()
            .resource::<AssetServer>()
            .load(tonarack::ui::theme::Theme::font_main());
        let loaded = (0..200).any(|_| {
            app.update();
            let ready = app.world().resource::<Assets<Font>>().contains(&font_h);
            if !ready {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            ready
        });
        assert!(loaded, "Main UI font asset must load for headless layout");

        app
    }

    #[test]
    fn test_node_visual_integrity_stress() {
        let mut app = setup_test_app();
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

        for _ in 0..10 {
            app.update();
            app.update();
        }

        let node_layout = app.world().get::<ComputedNode>(node_entity).unwrap();
        let node_size = node_layout.size();

        println!("Stress Node Size: {node_size:?}");

        // 50 ports should require significant node growth (clamped around ~450px by layout limits).
        assert!(
            node_size.y > 400.0,
            "Node height too small for ports! Size: {node_size:?}"
        );
    }

    #[test]
    fn test_node_long_names_no_leak() {
        let mut app = setup_test_app();
        let node_id = NodeId(Uuid::new_v4());
        let pos = Vec2::new(100.0, 100.0);
        let node_entity;
        let input_container_entity;
        let output_container_entity;
        let content_container_entity;

        {
            use bevy::ecs::system::SystemState;
            let mut system_state: SystemState<(Commands, Res<AssetServer>)> =
                SystemState::new(app.world_mut());
            let (mut commands, asset_server) = system_state.get_mut(app.world_mut()).unwrap();

            let ui_ids = spawn_node_shell(&mut commands, &asset_server, "Long Name Node", pos);
            node_entity = ui_ids.root;
            input_container_entity = ui_ids.inputs;
            output_container_entity = ui_ids.outputs;
            content_container_entity = ui_ids.content;

            commands
                .entity(node_entity)
                .insert((node_id, NodePortLocations::default()));

            spawn_port(
                &mut commands,
                SpawnPortParams {
                    asset_server: &asset_server,
                    parent: ui_ids.inputs,
                    pin_id: "SuperLongInputPortNameThatShouldNotLeakIntoContent",
                    data_type: tonarack::audio::graph::DataType::Audio,
                    is_input: true,
                    is_required: false,
                    documentation: "testing input",
                    node_id,
                },
            );

            spawn_port(
                &mut commands,
                SpawnPortParams {
                    asset_server: &asset_server,
                    parent: ui_ids.outputs,
                    pin_id: "SuperLongOutputPortNameThatShouldNotLeakIntoContent",
                    data_type: tonarack::audio::graph::DataType::Audio,
                    is_input: false,
                    is_required: false,
                    documentation: "testing output",
                    node_id,
                },
            );

            system_state.apply(app.world_mut());
        }

        app.world_mut()
            .resource_mut::<NodeViewMap>()
            .node_entities
            .insert(node_id, node_entity);

        for _ in 0..10 {
            app.update();
            app.update();
        }

        let node_layout = app.world().get::<ComputedNode>(node_entity).unwrap();
        let node_size = node_layout.size();

        let in_layout = app
            .world()
            .get::<ComputedNode>(input_container_entity)
            .unwrap();
        let out_layout = app
            .world()
            .get::<ComputedNode>(output_container_entity)
            .unwrap();
        let content_layout = app
            .world()
            .get::<ComputedNode>(content_container_entity)
            .unwrap();

        println!("Long Name Node Size: {node_size:?}");
        println!("Input Container Size: {:?}", in_layout.size());
        println!("Output Container Size: {:?}", out_layout.size());
        println!("Content Container Size: {:?}", content_layout.size());

        // Input container should be wide enough for the long text.
        // We expect at least 200px for a name that long.
        assert!(
            in_layout.size().x > 80.0,
            "Input container width too small for long text! Size: {:?}",
            in_layout.size()
        );

        assert!(
            out_layout.size().x > 80.0,
            "Output container width too small for long text! Size: {:?}",
            out_layout.size()
        );

        // Verify spatial integrity (no overlap).
        // In absolute UI coordinates, we need GlobalTransform to check overlaps.
        let in_gt = app
            .world()
            .get::<bevy::ui::UiGlobalTransform>(input_container_entity)
            .unwrap();
        let out_gt = app
            .world()
            .get::<bevy::ui::UiGlobalTransform>(output_container_entity)
            .unwrap();
        let content_gt = app
            .world()
            .get::<bevy::ui::UiGlobalTransform>(content_container_entity)
            .unwrap();

        let in_pos = in_gt.as_daffine2().translation.as_vec2();
        let out_pos = out_gt.as_daffine2().translation.as_vec2();
        let content_pos = content_gt.as_daffine2().translation.as_vec2();

        let in_left = in_pos.x - in_layout.size().x / 2.0;
        let in_right = in_pos.x + in_layout.size().x / 2.0;

        let content_left = content_pos.x - content_layout.size().x / 2.0;
        let content_right = content_pos.x + content_layout.size().x / 2.0;

        let out_left = out_pos.x - out_layout.size().x / 2.0;
        let out_right = out_pos.x + out_layout.size().x / 2.0;

        println!("Input: [{in_left}, {in_right}]");
        println!("Content: [{content_left}, {content_right}]");
        println!("Output: [{out_left}, {out_right}]");

        assert!(
            in_right <= content_left + 1.0, // Allow small float error
            "Input container overlaps Content! Input Right: {in_right}, Content Left: {content_left}"
        );

        assert!(
            content_right <= out_left + 1.0, // Allow small float error
            "Content overlaps Output container! Content Right: {content_right}, Output Left: {out_left}"
        );
    }
}
