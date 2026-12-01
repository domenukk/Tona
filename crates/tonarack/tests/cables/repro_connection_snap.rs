use bevy::{
    input::{ButtonState, mouse::MouseButtonInput},
    prelude::*,
};
use tonarack::{
    audio::graph::{AudioGraph, NodeId},
    core::state::TonaRackState,
    ui::{
        interaction::{InteractionMode, InteractionState, handle_interactions},
        widgets::ports::Port,
    },
};
use vut::Interaction;

fn setup_app() -> (App, NodeId, NodeId, Entity, Entity) {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::window::WindowPlugin {
        primary_window: Some(Window {
            resolution: bevy::window::WindowResolution::new(800, 600),
            ..default()
        }),
        ..default()
    });
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::picking::DefaultPickingPlugins);
    app.add_plugins(bevy::asset::AssetPlugin::default());

    // Register necessary resources
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    // Inputs
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<bevy::input::gestures::PinchGesture>();
    app.add_message::<bevy::window::CursorMoved>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<bevy::input::gestures::PinchGesture>();

    // Assets
    // app.init_resource::<ManualTextureViews>();
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<TextureAtlasLayout>();
    app.add_plugins(bevy::text::TextPlugin);

    // Add PickingPlugin to provide HoverMap without overwriting Interaction (skip InteractionPlugin)

    // Widget Resources (Required to avoid panics)

    // Add System - PostUpdate to override PickingPlugin interaction clearing
    app.add_systems(PostUpdate, (mock_picking, handle_interactions).chain());

    // Spawn Camera (GraphCamera)
    app.world_mut().spawn((
        Camera2d,
        bevy::ui::IsDefaultUiCamera, // Essential for picking!
        Camera::default(),
        GlobalTransform::default(),
        Transform::from_xyz(0.0, 0.0, 100.0),
        Projection::Orthographic(OrthographicProjection::default_2d()),
        tonarack::ui::editor::GraphCamera,
    ));

    // Spawn Nodes/Ports
    let source_node = NodeId::default();
    let target_node = NodeId::default();

    let n1 = app
        .world_mut()
        .spawn((
            Node::default(),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();
    let n2 = app
        .world_mut()
        .spawn((
            Node::default(),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();

    // Source Port (Out) at (0,0)
    let port_out = app
        .world_mut()
        .spawn((
            Port {
                node_id: source_node,
                pin_id: "out".to_string(),
                is_input: false,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
            Interaction::default(),
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, 0.0)),
            Transform::default(),
            Pickable::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            Node {
                width: Val::Px(20.0),
                height: Val::Px(20.0),
                ..default()
            },
        ))
        .set_parent_in_place(n1)
        .id();

    // Target Port (In) at (100, 0)
    let port_in = app
        .world_mut()
        .spawn((
            Port {
                node_id: target_node,
                pin_id: "in".to_string(),
                is_input: true,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
            Interaction::default(),
            GlobalTransform::from_translation(Vec3::new(100.0, 0.0, 0.0)),
            Transform::default(),
            Pickable::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            Node {
                width: Val::Px(20.0),
                height: Val::Px(20.0),
                ..default()
            },
        ))
        .set_parent_in_place(n2)
        .id();

    app.update();

    (app, source_node, target_node, port_out, port_in)
}

fn mock_picking(
    mut ports: Query<(&GlobalTransform, &Node, &mut Interaction), With<Port>>,
    input: Res<ButtonInput<MouseButton>>,
    mut state: ResMut<InteractionState>,
    windows: Query<&Window>,
    mut cursor_events: MessageReader<CursorMoved>,
) {
    let mut cursor_pos = windows.iter().next().and_then(|w| w.cursor_position());
    for event in cursor_events.read() {
        cursor_pos = Some(event.position);
    }

    // DEBUG LOGGING

    let Some(pos) = cursor_pos else { return };

    // Update State (Mocking update_drag_pos)
    state.cursor_pos = pos;

    let (w, h) = if let Some(window) = windows.iter().next() {
        (window.width(), window.height())
    } else {
        (800.0, 600.0)
    };
    let center = Vec2::new(w / 2.0, h / 2.0);

    let is_pressed = input.pressed(MouseButton::Left);

    for (gt, _, mut interaction) in &mut ports {
        let port_world = gt.translation().truncate();
        let port_screen = port_world + center;
        let dist = port_screen.distance(pos);

        let radius = 10.0; // Simplify for debugging

        if dist < radius + 5.0 {
            // Strict Hit (15px)
            if is_pressed {
                *interaction = Interaction::Pressed;
            } else {
                *interaction = Interaction::Hovered;
            }
        } else if dist < 30.0 {
            // Generous Snap (30px)
            *interaction = Interaction::Hovered;
        } else {
            *interaction = Interaction::None;
        }
    }
}

#[test]
fn test_grab_radius_strict() {
    let (mut app, source, _dst, _p_out, _p_in) = setup_app();

    let (window_e, mut window) = app
        .world_mut()
        .query::<(Entity, &mut Window)>()
        .iter_mut(app.world_mut())
        .next()
        .unwrap();

    let pos = Vec2::new(420.0, 300.0);
    window.set_cursor_position(Some(pos));

    app.world_mut().write_message(CursorMoved {
        window: window_e,
        position: pos,
        delta: None,
    });

    app.update();
    app.update();

    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();

    let state = app.world().resource::<InteractionState>();
    if let InteractionMode::DraggingWire { .. } = state.mode {
        panic!("Grabbed port from 20px away! Radius too loose.")
    }

    // 2. Cursor at 10px from Source Port
    // Expected: Grab SUCCEEDS
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    app.update(); // Reset

    let (window_e, mut window) = app
        .world_mut()
        .query::<(Entity, &mut Window)>()
        .iter_mut(app.world_mut())
        .next()
        .unwrap();

    let pos = Vec2::new(400.0, 300.0);
    window.set_cursor_position(Some(pos));

    app.world_mut().write_message(CursorMoved {
        window: window_e,
        position: pos,
        delta: None,
    });
    // Click at (0,0) (Port A)
    app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: ButtonState::Pressed,
        window: window_e, // Placeholder or primary window entity if known?
    });

    // app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
    app.update(); // MockPicking -> Hovered (0,0) -> Pressed
    // HandleInteractions -> Check Port -> Pressed
    // -> Start DraggingWire

    // Verify DraggingWire
    {
        let state = app.world().resource::<InteractionState>();
        match state.mode {
            InteractionMode::DraggingWire { source_node, .. } => {
                assert_eq!(source_node, source);
            }
            _ => panic!("Should be dragging wire! Got: {:?}", state.mode),
        }
    }
}

#[test]
fn test_snap_radius_generous() {
    let (mut app, _src, dst, p_out, _p_in) = setup_app();

    // 1. Grab Source Port (Out)
    let (window_e, mut window) = app
        .world_mut()
        .query::<(Entity, &mut Window)>()
        .iter_mut(app.world_mut())
        .next()
        .unwrap();
    let pos = Vec2::new(400.0, 300.0);
    window.set_cursor_position(Some(pos));
    app.world_mut().write_message(CursorMoved {
        window: window_e,
        position: pos,
        delta: None,
    });
    // Click at (0,0) (Port A)
    app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: ButtonState::Pressed,
        window: window_e,
    });
    // app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
    // Manually set Interaction::Pressed on source port
    if let Some(mut interaction) = app.world_mut().get_mut::<Interaction>(p_out) {
        *interaction = Interaction::Pressed;
    }
    app.update();
    app.update();

    let (window_e, mut window) = app
        .world_mut()
        .query::<(Entity, &mut Window)>()
        .iter_mut(app.world_mut())
        .next()
        .unwrap();
    let pos = Vec2::new(480.0, 300.0);
    window.set_cursor_position(Some(pos));
    app.world_mut().write_message(CursorMoved {
        window: window_e,
        position: pos,
        delta: None,
    });
    app.update();

    // Verify Hovered
    {
        let state = app.world().resource::<InteractionState>();
        assert_eq!(
            state.hovered_port,
            Some((dst, "in".to_string())),
            "Should snap at 25px distance"
        );
    }

    // 3. Connect (Release)
    app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: ButtonState::Released,
        window: window_e,
    });
    app.update();

    // Verify Wiring
    let graph = app.world().resource::<AudioGraph>();
    assert!(!graph.wires.is_empty(), "Connection logic failed");
}
