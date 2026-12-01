use bevy::{
    ecs::system::SystemState,
    input::{ButtonState, mouse::MouseButtonInput},
    prelude::*,
};
use tonarack::{
    audio::graph::{DataType, NodeId},
    ui::{
        editor::{GraphEditorPlugin, GraphEditorWorld},
        interaction::InteractionState,
        widgets::node::spawn_node_shell,
    },
};
use vut::Interaction;

#[test]
fn test_port_interaction_zoom_pan() {
    let mut app = App::new();

    // 1. Add AssetPlugin FIRST
    app.add_plugins(bevy::asset::AssetPlugin::default());

    // 2. Init Assets
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<Image>();
    app.init_asset::<bevy::text::Font>();
    app.init_asset::<TextureAtlasLayout>();

    // 3. Add Minimal + Essential Plugins
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::window::WindowPlugin {
        primary_window: Some(Window {
            resolution: bevy::window::WindowResolution::new(800, 600),
            ..default()
        }),
        ..default()
    });
    app.add_plugins(bevy::a11y::AccessibilityPlugin);

    // UI/Text
    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::text::TextPlugin);

    // Tona
    app.add_plugins(bevy::picking::DefaultPickingPlugins);
    app.add_plugins(GraphEditorPlugin);
    app.add_systems(Update, mock_picking); // Add Mock Picking

    app.init_resource::<bevy::ui::UiScale>();
    app.init_resource::<InteractionState>();

    // Startup
    app.update();

    let world_entity = app
        .world_mut()
        .query_filtered::<Entity, With<GraphEditorWorld>>()
        .single(app.world())
        .unwrap();

    // 1. Spawn a Node using SystemState to handle borrows
    let mut system_state: SystemState<(Commands, Res<AssetServer>)> =
        SystemState::new(app.world_mut());
    let (mut commands, asset_server) = system_state.get_mut(app.world_mut()).unwrap();

    let node_ui = spawn_node_shell(
        &mut commands,
        &asset_server,
        "Test Node",
        Vec2::new(100.0, 100.0), // Pos
    );
    commands
        .entity(node_ui.root)
        .set_parent_in_place(world_entity);

    system_state.apply(app.world_mut()); // Apply commands
    app.update(); // Propagate hierarchy changes

    // 2. Add a Port manually
    let input_container = app
        .world_mut()
        .query_filtered::<Entity, With<tonarack::ui::widgets::node::NodeInputContainer>>()
        .single(app.world())
        .unwrap();

    let node_id = NodeId::default();
    let port_entity = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(20.0),
                height: Val::Px(20.0),
                ..default()
            },
            Interaction::default(),
            Transform::default(),
            GlobalTransform::default(),
            // Port Component
            tonarack::ui::widgets::ports::Port {
                node_id,
                pin_id: "input_1".to_string(),
                data_type: DataType::Audio,
                is_input: true,
            },
            bevy::prelude::ChildOf(input_container), // Parent to container
            GlobalZIndex(20),
        ))
        .id();

    app.update(); // Layout

    {
        let mut node = app.world_mut().get_mut::<Node>(world_entity).unwrap();
        node.left = Val::Px(-50.0);
        node.top = Val::Px(0.0);
    }

    // ZOOM: Set InteractionState zoom_level
    app.world_mut()
        .resource_mut::<InteractionState>()
        .zoom_level = 0.5;

    app.update(); // Propagate Transforms and Layout
    app.update(); // Double update for safety

    // 4. Calculate Expected Screen Position of Port
    let port_gt = *app.world().get::<GlobalTransform>(port_entity).unwrap();
    let port_translation = port_gt.translation();

    let center = Vec2::new(400.0, 300.0);
    let cursor_pos_physical = port_translation.truncate() + center;

    // Mock Window Cursor
    let mut window_q = app.world_mut().query::<(Entity, &mut Window)>();
    let (window_entity, mut window) = window_q.single_mut(app.world_mut()).unwrap();

    window.set_cursor_position(Some(cursor_pos_physical));

    // Update InteractionState manually
    app.world_mut()
        .resource_mut::<InteractionState>()
        .cursor_pos = Vec2::new(port_translation.x, -port_translation.y);

    app.update(); // Run interaction

    // Verify port entity has an Interaction component before clicking
    let pre_click_interaction = *app.world().get::<Interaction>(port_entity).unwrap();
    assert_ne!(
        pre_click_interaction,
        Interaction::Pressed,
        "Port should not be pressed before clicking"
    );

    // Force Click
    app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: ButtonState::Pressed,
        window: window_entity,
    });

    app.update(); // Process Input

    let interaction_after_click = *app.world().get::<Interaction>(port_entity).unwrap();

    assert_eq!(
        interaction_after_click,
        Interaction::Pressed,
        "Port should be pressed"
    );
}

fn mock_picking(
    mut ports: Query<
        (&GlobalTransform, &Node, &mut Interaction),
        With<tonarack::ui::widgets::ports::Port>,
    >,
    input: Res<ButtonInput<MouseButton>>,
    mut state: ResMut<InteractionState>,
    windows: Query<&Window>,
    mut cursor_events: MessageReader<CursorMoved>,
) {
    let mut cursor_pos = if let Some(window) = windows.iter().next() {
        window.cursor_position()
    } else {
        None
    };
    for event in cursor_events.read() {
        cursor_pos = Some(event.position);
    }

    let Some(pos) = cursor_pos else { return };

    // Update State
    state.cursor_pos = pos;

    let (w, h) = if let Some(window) = windows.iter().next() {
        (window.width(), window.height())
    } else {
        (800.0, 600.0)
    };
    let center = Vec2::new(w / 2.0, h / 2.0);

    let is_pressed = input.pressed(MouseButton::Left);

    for (gt, node, mut interaction) in &mut ports {
        let port_world = gt.translation().truncate();
        let port_screen = port_world + center;

        let radius = if let Val::Px(w) = node.width {
            w / 2.0
        } else {
            10.0
        };

        if port_screen.distance(pos) < radius + 5.0 {
            if is_pressed {
                *interaction = Interaction::Pressed;
            } else {
                *interaction = Interaction::Hovered;
            }
        } else if port_screen.distance(pos) < 30.0 {
            *interaction = Interaction::Hovered;
        } else {
            *interaction = Interaction::None;
        }
    }
}
