#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use tonarack::{
        audio::graph::{AudioGraph, NodeId, Wire, WireConnected},
        ui::{
            view_map::NodeViewMap,
            widgets::{
                cables_3d::{Cable3d, on_wire_connected},
                ports::Port,
            },
        },
    };
    use uuid::Uuid;

    #[test]
    fn test_cable_visibility_coordinates() {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(TransformPlugin);
        app.add_plugins(bevy::window::WindowPlugin {
            primary_window: None, // Headless
            ..default()
        });
        app.add_plugins(bevy::input::InputPlugin);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.add_plugins(bevy::a11y::AccessibilityPlugin);
        app.add_plugins(bevy::text::TextPlugin);
        app.add_plugins(bevy::render::camera::CameraPlugin);
        app.add_plugins(bevy::picking::DefaultPickingPlugins);
        app.add_plugins(bevy::ui::UiPlugin);

        // Setup missing headless assets
        app.init_asset::<Mesh>();
        app.init_asset::<StandardMaterial>();
        app.init_asset::<ColorMaterial>();
        app.init_asset::<Image>();
        app.init_asset::<TextureAtlasLayout>();
        app.init_asset::<Font>();

        // Removed unnecessary visual/render plugins to prevent extract_resource panics
        app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
        app.init_resource::<NodeViewMap>();
        app.init_resource::<tonarack::ui::widgets::cables_3d::PortVisualMap>();
        app.init_resource::<tonarack::core::state::TonaRackState>();
        app.init_resource::<UiScale>();
        app.init_resource::<ClearColor>();
        app.init_resource::<bevy::render::texture::ManualTextureViews>();
        app.add_message::<bevy::picking::backend::PointerHits>();

        // Register types
        app.register_type::<Cable3d>();

        // Add Systems
        app.add_systems(
            Update,
            (
                tonarack::ui::view_map::update_node_view_map, // Crucial for populating NodeViewMap
                on_wire_connected,
                tonarack::ui::widgets::cables_3d::update_cable_physics_screen_space,
            )
                .chain(),
        );

        // Setup Nodes
        let n1 = NodeId(Uuid::new_v4());
        let n2 = NodeId(Uuid::new_v4());

        // Spawn Node 1 (Source)
        let mut locations1 = tonarack::ui::widgets::node::NodePortLocations::default();
        locations1
            .outputs
            .insert("out".to_string(), Vec2::new(50.0, 50.0)); // Local offset

        let node1_entity = app
            .world_mut()
            .spawn((
                Node::default(),
                Transform::from_xyz(100.0, 100.0, 0.0),
                locations1,
                n1, // Component
                tonarack::audio::graph::NodeDefinitionComponent(
                    audio_engine::graph::NodeDefinition {
                        name: "Dummy".into(),
                        inputs: vec![],
                        outputs: vec![audio_engine::graph::PortDefinition::new(
                            "out",
                            vec![audio_engine::graph::DataType::Audio],
                            audio_engine::graph::PortType::Optional,
                            "Dummy output",
                        )],
                    },
                ),
                GlobalTransform::default(),
                bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(
                    Vec2::new(100.0, 100.0),
                )),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
                ComputedNode {
                    size: Vec2::new(200.0, 200.0),
                    ..default()
                },
            ))
            .id();
        // Insert into TonaRackState for Priority 2 fallback
        app.world_mut()
            .resource_mut::<tonarack::core::state::TonaRackState>()
            .nodes
            .insert(
                n1.0,
                tonarack::core::state::NodeData {
                    name: None,
                    state: Box::new(tonarack::core::data_model::SynthState::default()), // Dummy state
                    position: Vec2::new(100.0, 100.0), // Need UI-style offsets (positive Y down)
                    metadata: tonarack::core::state::NodeMetadata::new(),
                    group_id: None,
                },
            );

        // Spawn Port 1
        let port1 = app
            .world_mut()
            .spawn((
                Port {
                    node_id: n1,
                    pin_id: "out".to_string(),
                    data_type: tonarack::audio::graph::DataType::Audio,
                    is_input: false,
                },
                Transform::from_xyz(50.0, 50.0, 0.0),
                GlobalTransform::default(),
                bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(
                    Vec2::new(150.0, 150.0),
                )),
                ComputedNode {
                    size: Vec2::new(24.0, 24.0),
                    ..default()
                },
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .id();
        let circle1 = app
            .world_mut()
            .spawn((
                tonarack::ui::widgets::ports::PortCircle,
                Transform::default(),
                GlobalTransform::default(),
                bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(
                    Vec2::new(150.0, 150.0),
                )),
            ))
            .id();
        app.world_mut().entity_mut(port1).add_child(circle1);
        app.world_mut().entity_mut(node1_entity).add_child(port1);

        // Spawn Node 2 (Target)
        let mut locations2 = tonarack::ui::widgets::node::NodePortLocations::default();
        locations2
            .inputs
            .insert("in".to_string(), Vec2::new(0.0, 50.0));

        let node2_entity = app
            .world_mut()
            .spawn((
                Node::default(),
                Transform::from_xyz(400.0, 400.0, 0.0),
                locations2,
                n2,
                tonarack::audio::graph::NodeDefinitionComponent(
                    audio_engine::graph::NodeDefinition {
                        name: "Dummy".into(),
                        inputs: vec![audio_engine::graph::PortDefinition::new(
                            "in",
                            vec![audio_engine::graph::DataType::Audio],
                            audio_engine::graph::PortType::Optional,
                            "Dummy input",
                        )],
                        outputs: vec![],
                    },
                ),
                GlobalTransform::default(),
                bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(
                    Vec2::new(400.0, 400.0),
                )),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
                ComputedNode {
                    size: Vec2::new(200.0, 200.0),
                    ..default()
                },
            ))
            .id();

        app.world_mut()
            .resource_mut::<tonarack::core::state::TonaRackState>()
            .nodes
            .insert(
                n2.0,
                tonarack::core::state::NodeData {
                    name: None,
                    state: Box::new(tonarack::core::data_model::SynthState::default()), // Dummy state
                    position: Vec2::new(400.0, 400.0),
                    metadata: tonarack::core::state::NodeMetadata::new(),
                    group_id: None,
                },
            );

        // Spawn Port 2
        let port2 = app
            .world_mut()
            .spawn((
                Port {
                    node_id: n2,
                    pin_id: "in".to_string(),
                    data_type: tonarack::audio::graph::DataType::Audio,
                    is_input: true,
                },
                Transform::from_xyz(0.0, 50.0, 0.0),
                GlobalTransform::default(),
                bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(
                    Vec2::new(400.0, 450.0),
                )),
                ComputedNode {
                    size: Vec2::new(24.0, 24.0),
                    ..default()
                },
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .id();
        let circle2 = app
            .world_mut()
            .spawn((
                tonarack::ui::widgets::ports::PortCircle,
                Transform::default(),
                GlobalTransform::default(),
                bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(
                    Vec2::new(400.0, 450.0),
                )),
            ))
            .id();
        app.world_mut().entity_mut(port2).add_child(circle2);
        app.world_mut().entity_mut(node2_entity).add_child(port2);

        // Spawn GraphEditorWorld (Required for syncing)
        app.world_mut().spawn((
            tonarack::ui::editor::GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
            bevy::ui::UiTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ));

        app.world_mut().spawn((
            Camera2d,
            Camera {
                order: 0,
                is_active: true,
                viewport: Some(bevy::camera::Viewport {
                    physical_position: UVec2::ZERO,
                    physical_size: UVec2::new(800, 600),
                    depth: 0.0..1.0,
                }),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            tonarack::ui::editor::CableCamera,
            bevy::camera::visibility::RenderLayers::layer(1),
        ));

        // Add Wire to AudioGraph state and send WireConnected message
        let wire = Wire {
            source_node: n1,
            source_pin: "out".to_string(),
            target_node: n2,
            target_pin: "in".to_string(),
        };
        app.world_mut()
            .resource_mut::<AudioGraph>()
            .wires
            .push(wire.clone());
        app.world_mut().write_message(WireConnected(wire));

        app.update();
        app.update();
        app.update(); // Just in case of deferrals

        // Debug output
        println!("{:#?}", app.world().resource::<NodeViewMap>());

        // Query Cable
        let mut cable_query = app.world_mut().query::<&Cable3d>();
        let cable = cable_query.single(app.world()).unwrap();

        let start_pos = cable.segments[0];
        let end_pos = cable.segments.last().unwrap();

        println!("Cable Start: {start_pos:?}, End: {end_pos:?}");

        // Tolerance
        let tolerance = 1.0;
        assert!(
            (start_pos.x - (150.0)).abs() < tolerance,
            "Start X mismatch: found {}, expected 150.0",
            start_pos.x
        );
        assert!(
            (start_pos.y - 150.0).abs() < tolerance,
            "Start Y mismatch: found {}, expected 150.0",
            start_pos.y
        );

        assert!(
            (end_pos.x - 400.0).abs() < tolerance,
            "End X mismatch: found {}, expected 400.0",
            end_pos.x
        );
        assert!(
            (end_pos.y - 450.0).abs() < tolerance,
            "End Y mismatch: found {}, expected 450.0",
            end_pos.y
        );
    }
}
