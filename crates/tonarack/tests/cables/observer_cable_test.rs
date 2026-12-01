//! Tests for observer-based cable management.
//!
//! Verifies that `WireConnected` and `WireDisconnected` messages correctly
//! spawn and despawn `Cable3d` entities via the message-driven cable system.

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use tonarack::{
        audio::graph::{AudioGraph, NodeId, Wire, WireConnected, WireDisconnected},
        ui::{
            view_map::NodeViewMap,
            widgets::{
                cables_3d::{Cable3d, on_wire_connected, on_wire_disconnected, reconcile_cables},
                ports::Port,
            },
        },
    };
    use uuid::Uuid;

    /// Sets up a minimal headless app with the message-driven cable systems.
    fn make_test_app() -> App {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(TransformPlugin);
        app.add_plugins(bevy::window::WindowPlugin {
            primary_window: None,
            ..default()
        });
        app.add_plugins(bevy::input::InputPlugin);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.add_plugins(bevy::a11y::AccessibilityPlugin);
        app.add_plugins(bevy::text::TextPlugin);
        app.add_plugins(bevy::render::camera::CameraPlugin);
        app.add_plugins(bevy::picking::DefaultPickingPlugins);
        app.add_plugins(bevy::ui::UiPlugin);

        app.init_asset::<Mesh>();
        app.init_asset::<StandardMaterial>();
        app.init_asset::<ColorMaterial>();
        app.init_asset::<Image>();
        app.init_asset::<TextureAtlasLayout>();
        app.init_asset::<Font>();

        app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
        app.init_resource::<NodeViewMap>();
        app.init_resource::<tonarack::ui::widgets::cables_3d::PortVisualMap>();
        app.init_resource::<tonarack::core::state::TonaRackState>();
        app.init_resource::<UiScale>();
        app.init_resource::<ClearColor>();
        app.init_resource::<bevy::render::texture::ManualTextureViews>();
        app.add_message::<bevy::picking::backend::PointerHits>();
        app.register_type::<Cable3d>();

        app.add_systems(
            Update,
            (
                on_wire_connected,
                on_wire_disconnected,
                ApplyDeferred,
                reconcile_cables,
            )
                .chain(),
        );

        app
    }

    /// Spawns the minimal required graph editor + camera entities.
    fn spawn_editor_and_camera(app: &mut App) {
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
    }

    /// Creates two node IDs and basic port entities needed for cable spawning.
    fn spawn_test_nodes(app: &mut App) -> (NodeId, NodeId) {
        let n1 = NodeId(Uuid::new_v4());
        let n2 = NodeId(Uuid::new_v4());

        let port1 = app
            .world_mut()
            .spawn((
                Port {
                    node_id: n1,
                    pin_id: "out".to_string(),
                    data_type: tonarack::audio::graph::DataType::Audio,
                    is_input: false,
                },
                Transform::default(),
                GlobalTransform::default(),
                bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(
                    Vec2::new(50.0, 50.0),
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
                    Vec2::new(50.0, 50.0),
                )),
            ))
            .id();
        app.world_mut().entity_mut(port1).add_child(circle1);

        let port2 = app
            .world_mut()
            .spawn((
                Port {
                    node_id: n2,
                    pin_id: "in".to_string(),
                    data_type: tonarack::audio::graph::DataType::Audio,
                    is_input: true,
                },
                Transform::default(),
                GlobalTransform::default(),
                bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(
                    Vec2::new(200.0, 200.0),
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
                    Vec2::new(200.0, 200.0),
                )),
            ))
            .id();
        app.world_mut().entity_mut(port2).add_child(circle2);

        (n1, n2)
    }

    #[test]
    fn test_wire_connected_message_spawns_cable() {
        let mut app = make_test_app();
        spawn_editor_and_camera(&mut app);
        let (n1, n2) = spawn_test_nodes(&mut app);

        // Send WireConnected message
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

        // Run a few frames to process the message
        app.update();
        app.update();

        // Verify Cable3d was spawned
        let mut cable_query = app.world_mut().query::<&Cable3d>();
        let cables: Vec<_> = cable_query.iter(app.world()).collect();
        assert_eq!(cables.len(), 1, "Expected exactly one Cable3d entity");

        let cable = cables[0];
        assert_eq!(cable.source_node, Some(n1));
        assert_eq!(cable.source_pin.as_deref(), Some("out"));
        assert_eq!(cable.target_node, Some(n2));
        assert_eq!(cable.target_pin.as_deref(), Some("in"));
        assert!(!cable.is_drag, "Cable should not be a drag cable");
    }

    #[test]
    fn test_wire_disconnected_message_despawns_cable() {
        let mut app = make_test_app();
        spawn_editor_and_camera(&mut app);
        let (n1, n2) = spawn_test_nodes(&mut app);

        // First, connect a wire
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
        app.world_mut().write_message(WireConnected(wire.clone()));

        app.update();
        app.update();

        // Verify cable exists
        let count = app
            .world_mut()
            .query::<&Cable3d>()
            .iter(app.world())
            .count();
        assert_eq!(count, 1, "Cable should exist after WireConnected");

        // Now disconnect: remove from AudioGraph and send WireDisconnected
        app.world_mut()
            .resource_mut::<AudioGraph>()
            .remove_wire(n1, "out", n2, "in");
        app.world_mut().write_message(WireDisconnected(wire));

        app.update();
        app.update();

        // Verify cable was despawned
        let count = app
            .world_mut()
            .query::<&Cable3d>()
            .iter(app.world())
            .count();
        assert_eq!(count, 0, "Cable should be despawned after WireDisconnected");
    }

    #[test]
    fn test_duplicate_wire_connected_message_does_not_spawn_duplicate() {
        let mut app = make_test_app();
        spawn_editor_and_camera(&mut app);
        let (n1, n2) = spawn_test_nodes(&mut app);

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

        // Send the same WireConnected message twice
        app.world_mut().write_message(WireConnected(wire.clone()));
        app.world_mut().write_message(WireConnected(wire));

        app.update();
        app.update();

        // Should still only have one Cable3d (deduplication guard)
        let count = app
            .world_mut()
            .query::<&Cable3d>()
            .iter(app.world())
            .count();
        assert_eq!(
            count, 1,
            "Duplicate WireConnected messages should not spawn duplicate cables"
        );
    }

    #[test]
    fn test_reconcile_catches_wire_added_without_message() {
        let mut app = make_test_app();
        spawn_editor_and_camera(&mut app);
        let (n1, n2) = spawn_test_nodes(&mut app);

        // Add wire to AudioGraph without sending WireConnected message
        // (simulates preset loading / test setup)
        app.world_mut()
            .resource_mut::<AudioGraph>()
            .wires
            .push(Wire {
                source_node: n1,
                source_pin: "out".to_string(),
                target_node: n2,
                target_pin: "in".to_string(),
            });

        // Run frames — reconcile_cables should catch the missing Cable3d
        app.update();
        app.update();

        let count = app
            .world_mut()
            .query::<&Cable3d>()
            .iter(app.world())
            .count();
        assert_eq!(
            count, 1,
            "reconcile_cables should spawn Cable3d for wires added without messages"
        );
    }

    #[test]
    fn test_reconcile_despawns_stale_cable() {
        let mut app = make_test_app();
        spawn_editor_and_camera(&mut app);
        let (n1, n2) = spawn_test_nodes(&mut app);

        // Add wire and spawn cable normally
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

        assert_eq!(
            app.world_mut()
                .query::<&Cable3d>()
                .iter(app.world())
                .count(),
            1
        );

        // Remove wire from AudioGraph without sending WireDisconnected
        // (simulates a bulk clear or external reset)
        app.world_mut()
            .resource_mut::<AudioGraph>()
            .remove_wire(n1, "out", n2, "in");

        app.update();
        app.update();

        let count = app
            .world_mut()
            .query::<&Cable3d>()
            .iter(app.world())
            .count();
        assert_eq!(
            count, 0,
            "reconcile_cables should despawn Cable3d for removed wires"
        );
    }
}
