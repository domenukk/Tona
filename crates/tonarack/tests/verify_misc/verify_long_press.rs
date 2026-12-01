use bevy::{
    input::mouse::MouseButtonInput,
    prelude::*,
    window::{PrimaryWindow, WindowResolution},
};
use tonarack::{
    core::state::TonaRackState,
    ui::{
        context_menu::ContextMenuState,
        interaction::{InteractionMode, InteractionState, handle_interactions},
    },
};
use vut::Interaction;

#[test]
fn test_background_long_press_opens_menu() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();
    app.add_plugins(bevy::text::TextPlugin);
    app.init_resource::<bevy::prelude::GizmoConfigStore>();
    app.init_asset::<Shader>();
    app.init_asset::<Image>();
    app.init_asset::<Font>();

    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::gestures::PinchGesture>();
    app.add_message::<bevy::input::mouse::MouseButtonInput>();

    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    app.init_resource::<InteractionState>();

    app.insert_resource(ContextMenuState::default());
    app.add_systems(Update, handle_interactions);

    // Spawn Window
    let window_entity = app
        .world_mut()
        .spawn((
            Window {
                resolution: WindowResolution::new(800, 600),
                ..default()
            },
            PrimaryWindow,
        ))
        .id();

    // Spawn GraphEditorWorld (Simulating Panning)
    let graph_editor_entity = app
        .world_mut()
        .spawn((
            Node {
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                ..default()
            },
            tonarack::ui::editor::GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id();
    assert!(
        app.world()
            .get::<tonarack::ui::editor::GraphEditorWorld>(graph_editor_entity)
            .is_some(),
        "GraphEditorWorld entity should exist"
    );

    app.update(); // Flush transforms

    // Spawn a pressed canvas so check_pan_start detects the left-click.
    let _canvas_entity = app
        .world_mut()
        .spawn((
            Node::default(),
            tonarack::ui::editor::GraphEditorCanvas,
            Interaction::Pressed,
        ))
        .id();

    app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: bevy::input::ButtonState::Pressed,
        window: window_entity,
    });

    app.world_mut().spawn((
        Interaction::Pressed,
        tonarack::ui::editor::GraphEditorCanvas,
    ));

    if let Some(mut window) = app.world_mut().get_mut::<Window>(window_entity) {
        window.set_cursor_position(Some(Vec2::new(400.0, 300.0)));
    }

    app.update(); // Starts Pan

    // Verify mode is Panning
    {
        let state = app.world().resource::<InteractionState>();
        assert_eq!(state.mode, InteractionMode::Panning);
    }

    // Simulate hold with multiple updates to advance time
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(16));
        app.update();
    }

    // Verify Context Menu opened
    let state = app.world().resource::<ContextMenuState>();
    assert!(
        state.is_open,
        "Context Menu should be open after long press"
    );

    if state.context == tonarack::ui::context_menu::MenuContext::Global {
        // ok
    } else {
        panic!("Should be Global Menu context");
    }
}
