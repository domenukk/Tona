use bevy::{input::touch::TouchPhase, prelude::*};
use tonarack::ui::{
    editor::{GraphCamera, GraphEditorWorld},
    interaction::{InteractionState, handle_interactions},
};

#[test]
fn test_pinch_zoom() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.add_plugins(bevy::input::InputPlugin); // Needed for Touch processing

    // Register Resources/Events
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<InteractionState>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::mouse::MouseMotion>();

    // Add System
    app.add_systems(Update, handle_interactions);

    // Spawn GraphCamera
    app.world_mut().spawn((
        Camera::default(),
        Projection::Orthographic(OrthographicProjection::default_2d()),
        GraphCamera,
        Transform::default(),
        GlobalTransform::default(),
    ));

    // Spawn Editor World (Keep for completeness)
    app.world_mut().spawn((
        Node::default(),
        GraphEditorWorld,
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
    ));

    app.update();

    let get_world_scale = |app: &mut App| {
        let world_entity = app
            .world_mut()
            .query_filtered::<Entity, With<GraphEditorWorld>>()
            .single(app.world())
            .unwrap();
        app.world().get::<Transform>(world_entity).unwrap().scale.x
    };

    // Check initial scale
    assert!((get_world_scale(&mut app) - 1.0).abs() < 0.001);

    // Frame 1: Two fingers Start
    // Pos 0: (0,0), Pos 1: (100,0). Dist = 100.
    app.world_mut()
        .write_message(bevy::input::touch::TouchInput {
            phase: TouchPhase::Started,
            position: Vec2::new(0.0, 0.0),
            force: None,
            id: 1,
            window: Entity::PLACEHOLDER,
        });
    app.world_mut()
        .write_message(bevy::input::touch::TouchInput {
            phase: TouchPhase::Started,
            position: Vec2::new(100.0, 0.0),
            force: None,
            id: 2,
            window: Entity::PLACEHOLDER,
        });

    app.update(); // Process TouchInput -> Touches AND run handle_interactions (init frame)

    // Scale shouldn't change yet, just tracking init
    assert!((get_world_scale(&mut app) - 1.0).abs() < 0.001);

    // Frame 2: Move fingers apart (Dist: 100 -> 120). Diff = +20.
    app.world_mut()
        .write_message(bevy::input::touch::TouchInput {
            phase: TouchPhase::Moved,
            position: Vec2::new(-10.0, 0.0),
            force: None,
            id: 1,
            window: Entity::PLACEHOLDER,
        });
    app.world_mut()
        .write_message(bevy::input::touch::TouchInput {
            phase: TouchPhase::Moved,
            position: Vec2::new(110.0, 0.0),
            force: None,
            id: 2,
            window: Entity::PLACEHOLDER,
        });

    app.update();

    // Scale should DECREASE (Zoom In for Orthographic Camera)
    // Check InteractionState Zoom Level
    let state = app.world().resource::<InteractionState>();
    let zoom = state.zoom_level;

    // Pinch Out -> Increase Zoom Level
    assert!(
        zoom > 1.0,
        "Pinch out should increase zoom level (> 1.0). Actual: {zoom}"
    );
}

// Removing duplicate test logic (test_touch_pinch_execution) since test_pinch_zoom now covers it properly.
