use bevy::{
    camera::Viewport,
    input::{ButtonState, InputPlugin, mouse::MouseButtonInput},
    prelude::*,
};
use tonarack::{
    audio::graph::{DataType, NodeId},
    ui::{
        editor::GraphCamera,
        interaction::{InteractionMode, InteractionState, handle_interactions},
        widgets::ports::Port,
    },
};
use vut::Interaction;

#[test]
fn test_cable_grab_interaction() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins((
        MinimalPlugins,
        bevy::log::LogPlugin::default(),
        WindowPlugin {
            primary_window: None,
            exit_condition: bevy::window::ExitCondition::DontExit,
            close_when_requested: false,
            ..default()
        },
        AssetPlugin::default(),
        TransformPlugin,
        InputPlugin,
        bevy::render::camera::CameraPlugin,
    ));

    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_asset::<Image>();
    app.init_resource::<bevy::render::texture::ManualTextureViews>(); // Fix failure
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<ButtonInput<MouseButton>>();

    // Add missing widget states

    app.add_systems(Update, handle_interactions);

    // Spawn Window (800x600)
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(800, 600),
            title: "Test Window".to_string(),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));

    // Spawn Camera (2D, centered, default target)
    app.world_mut().spawn((
        Camera2d,
        Camera {
            order: 0,
            is_active: true,
            viewport: Some(Viewport {
                physical_position: UVec2::new(0, 0),
                physical_size: UVec2::new(800, 600),
                depth: 0.0..1.0,
            }),
            ..default()
        },
        Projection::Orthographic(OrthographicProjection::default_2d()),
        GlobalTransform::default(),
        Transform::from_xyz(0.0, 0.0, 500.0),
        GraphCamera,
    ));

    // Spawn Port at (0,0) World -> (400,300) Screen
    let port_entity = app
        .world_mut()
        .spawn((
            Port {
                node_id: NodeId::default(),
                pin_id: "in".to_string(),
                data_type: DataType::Audio,
                is_input: true,
            },
            Interaction::None, // Will simulate Pressed
            Transform::from_translation(Vec3::ZERO),
            GlobalTransform::default(),
            Visibility::Visible,
            InheritedVisibility::VISIBLE,
            ViewVisibility::default(),
        ))
        .id();

    // Propagate transforms
    app.update();

    // Moves cursor to (400, 300) - exact center
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        window.set_cursor_position(Some(Vec2::new(400.0, 300.0)));
    } else {
        panic!("No window found!");
    }

    // We need to know the window entity?
    let window_entity = app
        .world_mut()
        .query_filtered::<Entity, With<Window>>()
        .iter(app.world())
        .next()
        .unwrap();

    app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: ButtonState::Pressed,
        window: window_entity,
    });

    // Also set Cursor Position again to be sure (Input updates might reset it or not?)
    // No, set_cursor_position is persistent on Window.

    // Manually set InteractionState cursor pos because we don't have the update_cursor_pos system running
    app.world_mut()
        .resource_mut::<InteractionState>()
        .cursor_pos = Vec2::new(400.0, 300.0);

    // Simulate Interaction::Pressed on Port
    *app.world_mut().get_mut::<Interaction>(port_entity).unwrap() = Interaction::Pressed;

    app.update(); // InputPlugin processes Event -> Updates ButtonInput -> handle_interactions runs

    // Verify State is DraggingWire
    let state = app.world().resource::<InteractionState>();
    match &state.mode {
        InteractionMode::DraggingWire { source_entity, .. } => {
            assert_eq!(
                *source_entity, port_entity,
                "Should be dragging from the port"
            );
        }
        _ => panic!("Expected DraggingWire, got {:?}", state.mode),
    }
}
