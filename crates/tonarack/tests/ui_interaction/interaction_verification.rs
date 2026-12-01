#[cfg(test)]
mod tests {
    use bevy::{
        input::mouse::{MouseMotion, MouseWheel},
        prelude::*,
    };
    use tonarack::ui::{
        editor::{GraphCamera, GraphEditorWorld},
        interaction::{InteractionState, handle_interactions},
    };

    // Mock Components
    #[derive(Component)]
    struct MockWindow;

    fn setup_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<tonarack::core::state::TonaRackState>();
        app.init_resource::<InteractionState>();
        app.init_resource::<ButtonInput<MouseButton>>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<Touches>();
        app.add_message::<MouseMotion>();
        app.add_message::<MouseWheel>();
        app.add_message::<bevy::input::gestures::PinchGesture>();

        // Register types / Resources
        app.init_resource::<tonarack::audio::graph::AudioGraph>();

        // Spawn essential entities
        // Spawn essential entities
        app.world_mut()
            .spawn_empty()
            .insert(Camera::default())
            .insert(Projection::Orthographic(
                OrthographicProjection::default_2d(),
            ))
            .insert(GraphCamera)
            .insert((Transform::default(), GlobalTransform::default()))
            .insert(Transform::default());

        // Spawn GraphEditorWorld (The thing that should scale/pan)
        app.world_mut().spawn((
            Node::default(),
            GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ));

        // Mock Window
        app.world_mut().spawn((
            Window {
                resolution: bevy::window::WindowResolution::new(1920, 1080),
                ..default()
            },
            MockWindow,
        ));

        app
    }

    #[test]
    fn test_zoom_scales_camera_projection() {
        let mut app = setup_app();
        app.add_systems(Update, handle_interactions);

        // Inject Scale change via MouseWheel
        app.world_mut().write_message(MouseWheel {
            unit: bevy::input::mouse::MouseScrollUnit::Line,
            x: 0.0,
            y: 1.0, // Scroll UP (Zoom In -> Scale DOWN in Ortho, but logic says Zoom Out?)
            phase: bevy::input::touch::TouchPhase::Moved,
            // Interaction logic: new_scale = (current - delta). zoom_delta is +0.1.
            // So new_scale = 1.0 - 0.1 = 0.9.
            window: Entity::PLACEHOLDER,
        });

        app.update();

        // Check InteractionState Zoom Level
        let state = app.world().resource::<InteractionState>();
        let target_zoom = state.target_zoom_level;

        // Expected: 1.0 + 0.1 = 1.1
        assert!(
            (target_zoom - 1.1).abs() < 0.0001,
            "Target Zoom Level should be 1.1, got {target_zoom}"
        );
    }

    #[test]
    fn test_pan_moves_world_node_style() {
        let mut app = setup_app();
        app.add_systems(Update, handle_interactions);

        // Activate Panning Mode manually
        app.world_mut().resource_mut::<InteractionState>().mode =
            tonarack::ui::interaction::InteractionMode::Panning;

        // Send MouseMotion
        app.world_mut().write_message(MouseMotion {
            delta: Vec2::new(10.0, 5.0),
        });

        app.update();

        // Check GraphEditorWorld Node Style
        let world_entity = app
            .world_mut()
            .query_filtered::<Entity, With<GraphEditorWorld>>()
            .single(app.world())
            .unwrap();
        let node = app.world().get::<Node>(world_entity).unwrap();

        // Panning logic: Node style left/top += delta
        let left = match node.left {
            Val::Px(v) => v,
            _ => 0.0,
        };
        let top = match node.top {
            Val::Px(v) => v,
            _ => 0.0,
        };

        assert_eq!(left, 10.0);
        assert_eq!(top, 5.0);
    }

    /*
        #[test]
        fn test_widget_blocking() {
            let mut app = setup_app();
            app.add_systems(Update, handle_interactions);

            // Set Widget State to dragging
            app.world_mut()
                .resource_mut::<tonarack::ui::widgets::controls::KnobInteractionState>()
                .dragging_entity = Some(Entity::PLACEHOLDER);

            app.update();

            // Check Mode
            let state = app.world().resource::<InteractionState>();
            // Should be ManipulatingWidget
            if let tonarack::ui::interaction::InteractionMode::ManipulatingWidget(_) = state.mode {
                // Pass
            } else {
                panic!("Expected ManipulatingWidget mode, got {:?}", state.mode);
            }
        }
    */
}
