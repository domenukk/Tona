use bevy::prelude::*;
use tonarack::ui::{
    interaction::{InteractionMode, InteractionState, handle_interactions},
    widgets::{Selected, node::NodeHeader},
};
use vut::Interaction;

#[test]
fn test_node_selection_logic() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.add_plugins(TransformPlugin);

    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<bevy::input::touch::Touches>();
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<InteractionState>();

    app.add_systems(Update, handle_interactions);
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);

    // Register necessary events
    app.add_message::<bevy::window::WindowEvent>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseButtonInput>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::gestures::PinchGesture>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<tonarack::audio::persistence::SaveGraphEvent>();
    app.add_message::<tonarack::audio::persistence::LoadGraphEvent>();

    // Mock GraphEditorWorld
    app.world_mut()
        .spawn(tonarack::ui::editor::GraphEditorWorld);

    // Mock Window (Entity only)
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(800, 600),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));
    app.world_mut().spawn((Camera2d, Camera::default()));

    // Spawn Node 1 (Parent -> Header)
    let node1 = app
        .world_mut()
        .spawn((
            Node::default(),
            Interaction::None,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id();

    let header1 = app
        .world_mut()
        .spawn((
            Node::default(),
            Interaction::None,
            NodeHeader,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .set_parent_in_place(node1)
        .id();

    // Spawn Node 2
    let node2 = app
        .world_mut()
        .spawn((
            Node::default(),
            Interaction::None,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id();

    let header2 = app
        .world_mut()
        .spawn((
            Node::default(),
            Interaction::None,
            NodeHeader,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .set_parent_in_place(node2)
        .id();

    app.update();

    // 1. Click Node 1 Header (Selects Node 1)
    // Mock Interaction::Pressed on Header
    *app.world_mut().get_mut::<Interaction>(header1).unwrap() = Interaction::Pressed;
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);

    app.update();

    assert!(
        app.world().get::<Selected>(node1).is_some(),
        "Node 1 should be selected"
    );
    assert!(
        app.world().get::<Selected>(node2).is_none(),
        "Node 2 should NOT be selected"
    );

    // Verify Mode
    let state = app.world().resource::<InteractionState>();
    match state.mode {
        InteractionMode::DraggingNode(e) => assert_eq!(e, node1),
        _ => panic!("Should be dragging node 1"),
    }

    // Reset inputs
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    // Reset interactions (Picking usually does this, we do manually)
    *app.world_mut().get_mut::<Interaction>(header1).unwrap() = Interaction::None;
    // End drag
    app.update(); // handle_interaction sees release -> Idle

    // 2. Click Node 2 Header (Should select Node 2, deselect Node 1)
    *app.world_mut().get_mut::<Interaction>(header2).unwrap() = Interaction::Pressed;
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();

    assert!(
        app.world().get::<Selected>(node1).is_none(),
        "Node 1 should be deselected"
    );
    assert!(
        app.world().get::<Selected>(node2).is_some(),
        "Node 2 should be selected"
    );

    // 3. Shift + Click Node 1 (Should keep Node 2, select Node 1)
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::ShiftLeft);
    // Reset click
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    *app.world_mut().get_mut::<Interaction>(header2).unwrap() = Interaction::None;
    app.update(); // Idle

    // Press Node 1
    *app.world_mut().get_mut::<Interaction>(header1).unwrap() = Interaction::Pressed;
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();

    assert!(
        app.world().get::<Selected>(node1).is_some(),
        "Node 1 should be selected (Shift)"
    );
    assert!(
        app.world().get::<Selected>(node2).is_some(),
        "Node 2 should stay selected (Shift)"
    );
}
