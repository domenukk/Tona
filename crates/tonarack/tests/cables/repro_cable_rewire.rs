use std::collections::HashMap;

use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioGraph, NodeId},
    core::state::TonaRackState,
    ui::{
        editor::{GraphCamera, GraphEditorPlugin, GraphEditorWorld},
        interaction::{InteractionMode, InteractionState},
        widgets::{cables_3d::Cables3dPlugin, node::NodePortLocations, ports::Port},
    },
};
use vut::Interaction;

// Common setup helper
fn setup_app() -> (App, NodeId, NodeId, NodeId, Entity, Entity, Entity) {
    let mut app = App::new();

    // 1. Add AssetPlugin FIRST to allow early asset init
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::render::camera::CameraPlugin); // Fix missing camera system

    // 2. Init Assets (Critical for UiPlugin to find them)
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<Image>();
    app.init_asset::<bevy::text::Font>();

    // 3. Add DefaultPlugins (providing Hierarchy, Input, Window, etc)
    // Disable plugins we added manually or don't need
    app.add_plugins(
        DefaultPlugins
            .set(bevy::window::WindowPlugin {
                primary_window: Some(Window {
                    resolution: bevy::window::WindowResolution::new(800, 600),
                    ..default()
                }),
                ..default()
            })
            .disable::<bevy::asset::AssetPlugin>() // Added manually above
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::log::LogPlugin>()
            .disable::<bevy::pbr::PbrPlugin>()
            .disable::<bevy::render::RenderPlugin>()
            .disable::<bevy::ui::UiPlugin>()
            .disable::<bevy::text::TextPlugin>(),
    );

    // 4. Init Resources
    app.init_resource::<bevy::ui::UiScale>();
    app.init_resource::<tonarack::ui::view_map::NodeViewMap>();
    app.init_resource::<bevy::prelude::ButtonInput<MouseButton>>();
    app.init_resource::<bevy::prelude::ButtonInput<KeyCode>>();
    app.init_resource::<bevy::prelude::Touches>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<bevy::picking::pointer::PointerInput>();
    app.add_message::<bevy::picking::backend::PointerHits>();
    app.add_message::<bevy::input::gestures::PinchGesture>(); // Fix missing message

    app.init_resource::<bevy::prelude::ManualTextureViews>();

    // 5. Add UI/Text Plugins (Now they should find assets)
    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::ui::UiPlugin);

    // Tona Plugins
    app.add_plugins(tonarack::ui::theme::ThemePlugin);
    app.add_plugins(tonarack::ui::view_map::ViewMapPlugin);

    // Core Plugins
    app.add_plugins(GraphEditorPlugin);
    app.add_plugins(Cables3dPlugin);
    app.add_plugins(tonarack::ui::interaction::GraphInteractionPlugin);

    // Init Resources
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();

    // Explicitly spawn GraphCamera
    app.world_mut().spawn((
        Camera2d,
        Camera {
            order: 0,
            is_active: true,
            ..default()
        },
        Projection::Orthographic(OrthographicProjection {
            scale: 1.0,
            viewport_origin: Vec2::new(0.0, 1.0), // Top-Left Origin
            near: -1000.0,
            far: 1000.0,
            ..OrthographicProjection::default_2d()
        }),
        Transform::default(),
        GlobalTransform::default(),
        bevy::camera::visibility::VisibleEntities::default(),
        bevy::camera::primitives::Frustum::default(),
        tonarack::ui::editor::GraphCamera,
    ));

    // Add Layout Jobs (Missing in previous setup)

    let source_node = NodeId::default();
    let target_node = NodeId::default();
    let alt_source_node = NodeId::default();

    // Spawn Editor World
    app.update();
    let world_entity = app
        .world_mut()
        .query_filtered::<Entity, With<GraphEditorWorld>>()
        .single(app.world())
        .unwrap();
    // Ensure World has Transform for propagation
    app.world_mut().entity_mut(world_entity).insert((
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));

    let mut inputs = HashMap::new();
    inputs.insert("in".to_string(), Vec2::new(0.0, 0.0));
    let mut outputs = HashMap::new();
    outputs.insert("out".to_string(), Vec2::new(0.0, 0.0));

    // Get AssetServer first to avoiding conflicting borrows
    let asset_server = app.world().resource::<AssetServer>().clone();

    // Use CommandQueue to apply spawn_node_shell commands immediately
    let mut command_queue = bevy::ecs::world::CommandQueue::default();
    let mut commands = Commands::new(&mut command_queue, app.world());

    // Spawn Source Node (N1)
    let n1_ents = tonarack::ui::widgets::node::spawn_node_shell(
        &mut commands,
        &asset_server,
        "Source",
        Vec2::new(100.0, 100.0),
    );

    // Spawn Target Node (N2)
    let n2_ents = tonarack::ui::widgets::node::spawn_node_shell(
        &mut commands,
        &asset_server,
        "Target",
        Vec2::new(300.0, 100.0),
    );

    // Spawn Alt Source Node (N3)
    let n3_ents = tonarack::ui::widgets::node::spawn_node_shell(
        &mut commands,
        &asset_server,
        "Alt Source",
        Vec2::new(100.0, 250.0),
    );

    // Apply commands to create entities immediately
    command_queue.apply(app.world_mut());

    let n1 = n1_ents.root;
    app.world_mut().entity_mut(n1).insert(source_node);
    app.world_mut()
        .entity_mut(n1)
        .set_parent_in_place(world_entity);

    app.world_mut().entity_mut(n1).insert(NodePortLocations {
        inputs: inputs.clone(),
        outputs: outputs.clone(),
    });

    // Spawn Port Out (Child of Outputs container)
    // Spawn Port Out Wrapper
    let wrapper_out = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(20.0),
                height: Val::Px(24.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .set_parent_in_place(n1_ents.outputs)
        .id();

    // Spawn Port Out (Child of Wrapper)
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
            GlobalZIndex(20),
            Transform::default(),
            GlobalTransform::default(),
            Node {
                width: Val::Px(12.0),
                height: Val::Px(12.0),
                ..default()
            },
        ))
        .set_parent_in_place(wrapper_out)
        .id();

    // Configure Target Node (N2)
    let n2 = n2_ents.root;
    app.world_mut().entity_mut(n2).insert(target_node);
    app.world_mut()
        .entity_mut(n2)
        .set_parent_in_place(world_entity);

    app.world_mut().entity_mut(n2).insert(NodePortLocations {
        inputs: inputs.clone(),
        outputs: outputs.clone(),
    });

    // Target In Port
    // Target In Port Wrapper
    let wrapper_in = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(20.0),
                height: Val::Px(24.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .set_parent_in_place(n2_ents.inputs)
        .id();

    // Target In Port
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
            GlobalZIndex(20),
            Transform::default(),
            GlobalTransform::default(),
            Node {
                width: Val::Px(12.0),
                height: Val::Px(12.0),
                ..default()
            },
        ))
        .set_parent_in_place(wrapper_in)
        .id();

    // Configure Alt Source Node (N3)
    let n3 = n3_ents.root;
    app.world_mut().entity_mut(n3).insert(alt_source_node);
    app.world_mut()
        .entity_mut(n3)
        .set_parent_in_place(world_entity);

    app.world_mut().entity_mut(n3).insert(NodePortLocations {
        inputs: inputs.clone(),
        outputs: outputs.clone(),
    });

    // Alt Source Out Port
    // Alt Source Out Port Wrapper
    let wrapper_alt_out = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(20.0),
                height: Val::Px(24.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .set_parent_in_place(n3_ents.outputs)
        .id();

    // Alt Source Out Port
    let port_alt_out = app
        .world_mut()
        .spawn((
            Port {
                node_id: alt_source_node,
                pin_id: "out".to_string(),
                is_input: false,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
            Interaction::default(),
            GlobalZIndex(20),
            Transform::default(),
            GlobalTransform::default(),
            Node {
                width: Val::Px(12.0),
                height: Val::Px(12.0),
                ..default()
            },
        ))
        .set_parent_in_place(wrapper_alt_out)
        .id();

    // Force Layout/Transform Update multiple times to settle UI
    app.update();
    app.update();
    app.update();

    // 1. Initial Update (Layout + Transform Prop)
    app.update();
    app.update(); // Double update to ensure stabilization

    (
        app,
        source_node,
        target_node,
        alt_source_node,
        port_out,
        port_in,
        port_alt_out,
    )
}

#[test]
fn test_rewire_connection() {
    let (mut app, source_node, target_node, alt_source_node, _port_out, port_in, port_alt_out) =
        setup_app();

    // Helper to send click events
    let send_click = |app: &mut App, btn: MouseButton, state: bevy::input::ButtonState| {
        let window = app
            .world_mut()
            .query_filtered::<Entity, With<Window>>()
            .iter(app.world())
            .next()
            .unwrap();
        app.world_mut()
            .write_message(bevy::input::mouse::MouseButtonInput {
                button: btn,
                state,
                window,
            });
    };

    // 0. Pre-connect Source -> Target
    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.add_wire(tonarack::audio::graph::Wire {
            source_node,
            source_pin: "out".to_string(),
            target_node,
            target_pin: "in".to_string(),
        });
    }
    app.update();

    let port_screen_pos = |app: &App, port_entity: Entity| -> Vec2 {
        let ugt = app
            .world()
            .get::<bevy::ui::UiGlobalTransform>(port_entity)
            .expect("port UiGlobalTransform");
        ugt.as_daffine2().translation.as_vec2()
    };

    // 1. Click Connected Input Port (Target)
    let port_in_screen = port_screen_pos(&app, port_in);
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        window.set_cursor_position(Some(port_in_screen));
    }
    app.update();

    // Simulate Hover & Click
    // We rely on Natural Picking now.
    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Pressed,
    );
    // Force Interaction::Pressed on Port (Bypass UI System latency/setup issues in test)
    if let Some(mut interaction) = app.world_mut().get_mut::<Interaction>(port_in) {
        *interaction = Interaction::Pressed;
    }
    app.update();

    // Verify Wire Removed
    {
        let graph = app.world().resource::<AudioGraph>();
        assert!(
            graph.wires.is_empty(),
            "Wire should be removed when clicking target port"
        );
    }

    // Verify Dragging State (Dragging FROM Target)
    {
        let state = app.world().resource::<InteractionState>();
        match &state.mode {
            InteractionMode::DraggingWire {
                source_node: n,
                source_pin: p,
                ..
            } => {
                assert_eq!(*n, source_node);
                assert_eq!(p, "out");
            }
            _ => panic!("Should be dragging from target port, got {:?}", state.mode),
        }
    }

    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Released,
    );
    app.update();

    // 1.5. Drop the old wire (Click empty space)
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        window.set_cursor_position(Some(Vec2::new(0.0, 0.0)));
    }
    app.update();

    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Pressed,
    );
    app.update();
    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Released,
    );
    app.update();

    // Verify Idle (Dropped Wire)
    {
        let state = app.world().resource::<InteractionState>();
        assert_eq!(
            state.mode,
            InteractionMode::Idle,
            "Should be Idle after dropping wire"
        );
    }

    // 2. Connect Alt Source -> Target
    // 2.1 Start Drag from Alt Source
    let port_alt_out_screen = port_screen_pos(&app, port_alt_out);
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        window.set_cursor_position(Some(port_alt_out_screen));
    }
    app.update();

    // Click to Start Drag
    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Pressed,
    );
    // Force Interaction::Pressed on Port (Alt Source)
    if let Some(mut interaction) = app.world_mut().get_mut::<Interaction>(port_alt_out) {
        *interaction = Interaction::Pressed;
    }
    app.update();
    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Released,
    );
    app.update();

    // Verify Dragging from Alt Source
    {
        let state = app.world().resource::<InteractionState>();
        match &state.mode {
            InteractionMode::DraggingWire { source_node: n, .. }
            | InteractionMode::WiringPending { source_node: n, .. } => {
                assert_eq!(*n, alt_source_node);
            }
            _ => panic!("Should be dragging from alt source, got {:?}", state.mode),
        }
    }

    // 2.2 Click Target Input to Connect
    let port_in_screen = port_screen_pos(&app, port_in);
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        window.set_cursor_position(Some(port_in_screen));
    }
    app.update();

    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Pressed,
    );
    // Force Interaction::Pressed on Port (Target Input)
    if let Some(mut interaction) = app.world_mut().get_mut::<Interaction>(port_in) {
        *interaction = Interaction::Pressed;
    }
    app.update();
    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Released,
    );
    app.update();

    // Verify Re-connection
    {
        let graph = app.world().resource::<AudioGraph>();
        assert!(!graph.wires.is_empty(), "New wire should be created");
        let wire = &graph.wires[0];
        assert_eq!(wire.source_node, alt_source_node);
        assert_eq!(wire.target_node, target_node);
    }
}
#[test]
fn test_rewire_output_reconnect() {
    let (mut app, source_node, target_node, _, port_out, _, _) = setup_app();

    // Remove Port component from alt_source_node to prevent overlapping click at (0,0) due to uninitialized layout
    let mut alt_port_entities = vec![];
    for (entity, port) in app
        .world_mut()
        .query::<(Entity, &tonarack::ui::widgets::ports::Port)>()
        .iter(app.world())
    {
        if port.node_id != source_node && port.node_id != target_node {
            alt_port_entities.push(entity);
        }
    }
    for e in alt_port_entities {
        app.world_mut()
            .entity_mut(e)
            .remove::<tonarack::ui::widgets::ports::Port>();
    }

    // Helper to send click events
    let send_click = |app: &mut App, btn: MouseButton, state: bevy::input::ButtonState| {
        let window = app
            .world_mut()
            .query_filtered::<Entity, With<Window>>()
            .iter(app.world())
            .next()
            .unwrap();
        app.world_mut()
            .write_message(bevy::input::mouse::MouseButtonInput {
                button: btn,
                state,
                window,
            });
    };

    // 0. Pre-connect Source -> Target
    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.add_wire(tonarack::audio::graph::Wire {
            source_node,
            source_pin: "out".to_string(),
            target_node,
            target_pin: "in".to_string(),
        });
    }
    app.update();

    // Dynamically calculate the screen position of the Source Output Port.
    // This avoids brittle hardcoded coordinates and ensures the test adapts to layout changes.

    // We can just query the port's GlobalTransform!
    app.update(); // ensure transforms

    let port_gt = *app.world().get::<GlobalTransform>(port_out).unwrap();
    let port_pos = port_gt.translation();

    // Get Camera to project World -> Screen
    let camera_entity = app
        .world_mut()
        .query_filtered::<Entity, With<GraphCamera>>()
        .single(app.world())
        .unwrap();
    let camera = app.world().get::<Camera>(camera_entity).unwrap();
    let camera_gt = app.world().get::<GlobalTransform>(camera_entity).unwrap();

    let port_screen = camera.world_to_viewport(camera_gt, port_pos).unwrap();
    println!("Output Port World Pos: {port_pos:?}");
    println!("Output Port Screen Pos: {port_screen:?}");

    // 1. Click Output Port (Detach)
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        window.set_cursor_position(Some(port_screen));
    }
    app.update();

    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Pressed,
    );
    // Force Interaction::Pressed on Port (Bypass UI System latency/setup issues in test)
    if let Some(mut interaction) = app.world_mut().get_mut::<Interaction>(port_out) {
        *interaction = Interaction::Pressed;
    }
    app.update();

    // Verify Wire Removed
    {
        let graph = app.world().resource::<AudioGraph>();
        assert!(
            graph.wires.is_empty(),
            "Wire should be removed when clicking source port"
        );
    }

    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Released,
    );
    app.update();

    // 2. Click Output Port AGAIN (Reconnect)
    // Cursor still there.
    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Pressed,
    );
    app.update();
    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Released,
    );
    app.update();

    // Verify Reconnected
    {
        let graph = app.world().resource::<AudioGraph>();
        assert!(
            !graph.wires.is_empty(),
            "Wire should be reconnected after clicking output again"
        );
        let wire = &graph.wires[0];
        assert_eq!(wire.source_node, source_node);
        assert_eq!(wire.target_node, target_node);
    }
}

#[test]
fn test_rewire_unplug_and_replug_across_zoom_scales() {
    for &scale in &[0.65_f32, 1.30_f32] {
        let (mut app, source_node, target_node, _alt_source_node, port_out, port_in, _port_alt_out) =
            setup_app();

        // Apply non-1.0 zoom scale to both UiScale and GraphCamera orthographic projection
        app.insert_resource(bevy::ui::UiScale(scale));
        let camera_entity = app
            .world_mut()
            .query_filtered::<Entity, With<GraphCamera>>()
            .single(app.world())
            .unwrap();
        if let Some(mut proj) = app.world_mut().get_mut::<Projection>(camera_entity)
            && let Projection::Orthographic(ortho) = &mut *proj
        {
            ortho.scale = 1.0 / scale;
        }

        // Remove Port from alt_source_node so it doesn't overlap in minimal layout
        let mut alt_port_entities = vec![];
        for (entity, port) in app
            .world_mut()
            .query::<(Entity, &tonarack::ui::widgets::ports::Port)>()
            .iter(app.world())
        {
            if port.node_id != source_node && port.node_id != target_node {
                alt_port_entities.push(entity);
            }
        }
        for e in alt_port_entities {
            app.world_mut()
                .entity_mut(e)
                .remove::<tonarack::ui::widgets::ports::Port>();
        }

        // Pre-connect Source -> Target
        app.world_mut()
            .resource_mut::<AudioGraph>()
            .add_wire(tonarack::audio::graph::Wire {
                source_node,
                source_pin: "out".to_string(),
                target_node,
                target_pin: "in".to_string(),
            });
        app.update();
        app.update();

        let send_click = |app: &mut App, btn: MouseButton, state: bevy::input::ButtonState| {
            let window = app
                .world_mut()
                .query_filtered::<Entity, With<Window>>()
                .iter(app.world())
                .next()
                .unwrap();
            app.world_mut()
                .write_message(bevy::input::mouse::MouseButtonInput {
                    button: btn,
                    state,
                    window,
                });
        };

        let port_screen_pos = |app: &mut App, port_entity: Entity| -> Vec2 {
            if let Some(ui_gt) = app.world().get::<bevy::ui::UiGlobalTransform>(port_entity) {
                let phys = ui_gt.as_daffine2().translation.as_vec2();
                if phys.length_squared() > 0.0 {
                    return phys;
                }
            }
            let gt = *app.world().get::<GlobalTransform>(port_entity).unwrap();
            let cam = app.world().get::<Camera>(camera_entity).unwrap();
            let cam_gt = app.world().get::<GlobalTransform>(camera_entity).unwrap();
            cam.world_to_viewport(cam_gt, gt.translation()).unwrap()
        };

        let in_screen = port_screen_pos(&mut app, port_in);
        let out_screen = port_screen_pos(&mut app, port_out);

        // 1. Click on Target Input Port at zoom `scale` to unplug cable (without forcing Interaction::Pressed)
        if let Some(mut window) = app
            .world_mut()
            .query::<&mut Window>()
            .iter_mut(app.world_mut())
            .next()
        {
            window.set_cursor_position(Some(in_screen));
        }
        app.update();

        send_click(
            &mut app,
            MouseButton::Left,
            bevy::input::ButtonState::Pressed,
        );
        app.update();

        assert!(
            app.world().resource::<AudioGraph>().wires.is_empty(),
            "Cable should unplug when clicking input port at zoom scale {scale}"
        );

        // 2. Drag to Target Input Port and release to replug
        let drag_pos = out_screen.lerp(in_screen, 0.5);
        if let Some(mut window) = app
            .world_mut()
            .query::<&mut Window>()
            .iter_mut(app.world_mut())
            .next()
        {
            window.set_cursor_position(Some(drag_pos));
        }
        app.update();

        if let Some(mut window) = app
            .world_mut()
            .query::<&mut Window>()
            .iter_mut(app.world_mut())
            .next()
        {
            window.set_cursor_position(Some(in_screen));
        }
        app.update();

        send_click(
            &mut app,
            MouseButton::Left,
            bevy::input::ButtonState::Released,
        );
        app.update();

        let graph = app.world().resource::<AudioGraph>();
        assert_eq!(
            graph.wires.len(),
            1,
            "Cable should replug cleanly when released over input port at zoom scale {scale}"
        );
        assert_eq!(graph.wires[0].source_node, source_node);
        assert_eq!(graph.wires[0].target_node, target_node);
    }
}
