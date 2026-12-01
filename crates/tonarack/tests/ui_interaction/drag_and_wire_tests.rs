//! Tests for node drag-and-drop, wire click detection, pan start logic,
//! and physics positioning after the coordinate-system fixes.

#[cfg(test)]
mod tests {
    use bevy::{
        input::mouse::{MouseMotion, MouseWheel},
        prelude::*,
    };
    use tonarack::ui::{
        editor::{GraphCamera, GraphEditorWorld},
        interaction::{InteractionMode, InteractionState, handle_interactions},
        physics::NodePhysics,
    };
    use vut::Interaction;

    fn setup_test_app() -> App {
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
        app.init_resource::<tonarack::audio::graph::AudioGraph>();

        // Spawn camera
        app.world_mut().spawn((
            Camera::default(),
            Projection::Orthographic(OrthographicProjection::default_2d()),
            GraphCamera,
            Transform::default(),
            GlobalTransform::default(),
        ));

        // Spawn GraphEditorWorld
        app.world_mut().spawn((
            Node::default(),
            GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ));

        // Spawn window
        app.world_mut().spawn(Window {
            resolution: bevy::window::WindowResolution::new(1920, 1080),
            ..default()
        });

        app
    }

    // ── Pan start logic tests ───────────────────────────────────────────

    #[test]
    fn test_pan_does_not_start_on_left_click_without_canvas_pressed() {
        let mut app = setup_test_app();
        app.add_systems(Update, handle_interactions);

        // Left click without canvas Interaction::Pressed should not start panning.
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear_just_pressed(MouseButton::Left);

        let state = app.world().resource::<InteractionState>();
        assert_eq!(
            state.mode,
            InteractionMode::Idle,
            "Should stay Idle when canvas is not pressed"
        );
    }

    #[test]
    fn test_pan_starts_on_middle_click() {
        let mut app = setup_test_app();
        app.add_systems(Update, handle_interactions);

        // Middle click should start panning.
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Middle);
        app.update();

        let state = app.world().resource::<InteractionState>();
        assert_eq!(
            state.mode,
            InteractionMode::Panning,
            "Middle click should start panning"
        );
    }

    // ── Screen-space drag delta tests ───────────────────────────────────

    #[test]
    fn test_drag_last_screen_pos_initialized_on_click() {
        let mut app = setup_test_app();
        app.add_systems(Update, handle_interactions);

        // Set cursor position before the click frame
        app.world_mut()
            .resource_mut::<InteractionState>()
            .cursor_pos = Vec2::new(500.0, 300.0);

        // Spawn a node viewport entity that can be clicked
        let node_entity = spawn_draggable_node(&mut app, Vec2::new(100.0, 100.0));

        // Simulate a node click by setting mode directly (since we can't
        // inject Interaction::Pressed on the node entity in unit tests)
        {
            let mut state = app.world_mut().resource_mut::<InteractionState>();
            state.mode = InteractionMode::DraggingNode(node_entity);
            state.dragging_node = Some(node_entity);
            state.drag_last_screen_pos = Vec2::new(500.0, 300.0);
            state.cursor_pos = Vec2::new(500.0, 300.0);
        }

        // Simulate mouse motion — the cursor moves 10px right, 5px down
        let new_cursor = Vec2::new(510.0, 305.0);
        app.world_mut()
            .resource_mut::<InteractionState>()
            .cursor_pos = new_cursor;
        app.world_mut().write_message(MouseMotion {
            delta: Vec2::new(10.0, 5.0),
        });

        app.update();

        // After one frame of dragging, the physics position should have
        // moved by delta / zoom = (10, 5) / 1.0 = (10, 5)
        let phys = app.world().get::<NodePhysics>(node_entity).unwrap();
        assert!(
            (phys.current_position.x - 110.0).abs() < 1.0,
            "Node X should move ~10px from 100 to ~110, got {}",
            phys.current_position.x
        );
        assert!(
            (phys.current_position.y - 105.0).abs() < 1.0,
            "Node Y should move ~5px from 100 to ~105, got {}",
            phys.current_position.y
        );
    }

    #[test]
    fn test_drag_delta_scaled_by_zoom() {
        let mut app = setup_test_app();
        app.add_systems(Update, handle_interactions);

        let node_entity = spawn_draggable_node(&mut app, Vec2::new(200.0, 200.0));

        // Set zoom to 2.0 (zoomed in)
        {
            let mut state = app.world_mut().resource_mut::<InteractionState>();
            state.zoom_level = 2.0;
            state.target_zoom_level = 2.0;
            state.mode = InteractionMode::DraggingNode(node_entity);
            state.dragging_node = Some(node_entity);
            state.drag_last_screen_pos = Vec2::new(400.0, 400.0);
            state.cursor_pos = Vec2::new(400.0, 400.0);
        }

        // Move 20px in screen space
        app.world_mut()
            .resource_mut::<InteractionState>()
            .cursor_pos = Vec2::new(420.0, 400.0);
        app.world_mut().write_message(MouseMotion {
            delta: Vec2::new(20.0, 0.0),
        });

        app.update();

        // At zoom 2.0, 20 screen pixels = 10 UI pixels
        let phys = app.world().get::<NodePhysics>(node_entity).unwrap();
        let expected_x = 210.0; // 200 + 20/2.0
        assert!(
            (phys.current_position.x - expected_x).abs() < 1.0,
            "At zoom 2.0, 20 screen px should be 10 UI px. Expected {expected_x}, got {}",
            phys.current_position.x
        );
    }

    // ── Physics stability tests ─────────────────────────────────────────

    #[test]
    fn test_physics_target_does_not_drift() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
        app.add_plugins(tonarack::ui::physics::PhysicsPlugin);
        app.init_resource::<tonarack::core::state::TonaRackState>();

        // Prime time
        app.update();

        let entity = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(500.0, 300.0),
                    current_position: Vec2::new(400.0, 300.0),
                    velocity: Vec2::ZERO,
                    mass: 1.0,
                    stiffness: 5.0,
                    damping: 8.0,
                    radius: 40.0,
                },
                Node::default(),
            ))
            .id();

        // Record target before simulation
        let target_before = app
            .world()
            .get::<NodePhysics>(entity)
            .unwrap()
            .target_position;

        // Run 100 frames
        for _ in 0..100 {
            app.update();
        }

        let phys = app.world().get::<NodePhysics>(entity).unwrap();
        assert_eq!(
            phys.target_position, target_before,
            "Target position should NOT drift over time (was {:?}, now {:?})",
            target_before, phys.target_position
        );
    }

    #[test]
    fn test_physics_node_settles_at_target() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
        app.add_plugins(tonarack::ui::physics::PhysicsPlugin);
        app.init_resource::<tonarack::core::state::TonaRackState>();

        // Prime time
        app.update();

        let target = Vec2::new(300.0, 200.0);
        let entity = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: target,
                    current_position: Vec2::ZERO, // Start far from target
                    velocity: Vec2::ZERO,
                    mass: 1.0,
                    stiffness: 50.0, // Strong spring for quick convergence
                    damping: 10.0,
                    radius: 40.0,
                },
                Node::default(),
            ))
            .id();

        // Run 200 frames (~3.2 seconds at 60fps)
        for _ in 0..200 {
            app.update();
        }

        let phys = app.world().get::<NodePhysics>(entity).unwrap();
        let distance = phys.current_position.distance(target);
        assert!(
            distance < 5.0,
            "Node should settle near target ({target:?}), but is at {:?} (distance {distance})",
            phys.current_position
        );
    }

    // ── Wire click detection tests ──────────────────────────────────────

    #[test]
    fn test_wire_click_point_to_segment_distance() {
        // Test the geometric logic independent of the ECS
        let p1 = Vec3::new(0.0, 0.0, 0.0);
        let p2 = Vec3::new(100.0, 0.0, 0.0);
        let point_on_segment = Vec3::new(50.0, 5.0, 0.0); // 5 units from segment
        let point_far = Vec3::new(50.0, 50.0, 0.0); // 50 units from segment

        let dist_close = point_to_segment_distance_sq(point_on_segment, p1, p2);
        let dist_far = point_to_segment_distance_sq(point_far, p1, p2);

        assert!(
            dist_close < 144.0,
            "Point 5 units from segment should be within click radius (12^2=144), got {dist_close}"
        );
        assert!(
            dist_far > 144.0,
            "Point 50 units from segment should be outside click radius, got {dist_far}"
        );
    }

    /// Computes the squared distance from a point to a line segment.
    fn point_to_segment_distance_sq(point: Vec3, seg_start: Vec3, seg_end: Vec3) -> f32 {
        let segment_vec = seg_end - seg_start;
        let point_vec = point - seg_start;
        let segment_len_sq = segment_vec.length_squared();

        let t = if segment_len_sq == 0.0 {
            0.0
        } else {
            (point_vec.dot(segment_vec) / segment_len_sq).clamp(0.0, 1.0)
        };

        let closest = seg_start + segment_vec * t;
        closest.distance_squared(point)
    }

    // ── Helper ──────────────────────────────────────────────────────────

    fn spawn_draggable_node(app: &mut App, pos: Vec2) -> Entity {
        app.world_mut()
            .spawn((
                NodePhysics {
                    target_position: pos,
                    current_position: pos,
                    velocity: Vec2::ZERO,
                    mass: 1.0,
                    stiffness: 5.0,
                    damping: 8.0,
                    radius: 40.0,
                },
                Node {
                    position_type: bevy::ui::PositionType::Absolute,
                    left: Val::Px(pos.x),
                    top: Val::Px(pos.y),
                    width: Val::Px(200.0),
                    height: Val::Px(100.0),
                    ..default()
                },
                tonarack::ui::widgets::node::NodeViewport,
                tonarack::audio::graph::NodeId::new(),
                Interaction::None,
                GlobalTransform::default(),
                ViewVisibility::default(),
            ))
            .id()
    }
}
