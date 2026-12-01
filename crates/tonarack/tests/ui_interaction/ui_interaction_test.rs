use bevy::{
    camera::{ComputedCameraValues, RenderTargetInfo, Viewport},
    input::mouse::{MouseButtonInput, MouseMotion},
    prelude::*,
    render::mesh::skinning::SkinnedMeshInverseBindposes,
    window::{CursorMoved, PrimaryWindow, WindowResolution},
};
use tonarack::ui::{editor::GraphEditorWorld, widgets::node::spawn_node_shell};
use vut::Interaction;

#[test]
fn test_ui_node_dragging() {
    let mut app = App::new();

    // Minimal headless plugins
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();
    app.add_plugins(TransformPlugin);
    app.add_plugins(bevy::camera::CameraPlugin);

    app.insert_resource(bevy::picking::hover::HoverMap::default());
    app.insert_resource(bevy::picking::pointer::PointerMap::default());
    app.insert_resource(bevy::prelude::PointerState::default());
    // app.insert_resource(bevy::picking::pointer::PointerLocation::default()); // Removed unless needed

    // app.init_resource::<PointerState>(); // if prelude has it.

    app.add_plugins(bevy::text::TextPlugin);
    app.init_resource::<bevy::prelude::GizmoConfigStore>();
    app.add_systems(Update, |mut q: Query<&mut ViewVisibility>| {
        for mut v in &mut q {
            v.set(Box::new(ViewVisibility::default())).unwrap();
        }
    });

    app.init_resource::<Time>();
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<Font>();
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<SkinnedMeshInverseBindposes>();
    app.init_resource::<bevy::prelude::ManualTextureViews>();
    app.init_resource::<bevy::prelude::ManualTextureViews>();

    // Register necessary events
    app.add_message::<bevy::window::WindowEvent>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseButtonInput>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<bevy::window::CursorMoved>();
    app.add_message::<bevy::picking::pointer::PointerInput>(); // Required by viewport_picking
    app.add_message::<bevy::picking::backend::PointerHits>(); // Required by ui_picking
    app.add_message::<tonarack::audio::persistence::SaveGraphEvent>();
    app.add_message::<tonarack::audio::persistence::LoadGraphEvent>();
    app.add_message::<tonarack::core::events::AppEvent>();
    app.add_message::<bevy::input::gestures::PinchGesture>();

    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.init_resource::<tonarack::ui::widgets::widget_interactions::WidgetInputDelta>();
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<tonarack::core::module::ModuleRegistry>();
    app.add_systems(Update, tonarack::ui::interaction::handle_interactions);
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);

    // Setup: Spawn a node
    app.world_mut().spawn((
        GraphEditorWorld,
        Node::default(),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));
    app.update();

    // Spawn Primary Window for Picking
    app.world_mut().spawn((
        Window {
            title: "Test Window".into(),
            resolution: WindowResolution::new(800, 600),
            ..default()
        },
        PrimaryWindow,
    ));
    let projection = bevy::math::proj::orthographic(0.0, 800.0, 0.0, 600.0, 0.0, 1000.0);
    app.world_mut().spawn((
        Camera2d,
        Camera {
            viewport: Some(Viewport {
                physical_position: UVec2::ZERO,
                physical_size: UVec2::new(800, 600),
                ..default()
            }),
            computed: ComputedCameraValues {
                clip_from_view: projection,
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(800, 600),
                    ..default()
                }),
                ..default()
            },
            ..default()
        },
        GlobalTransform::default(),
        Transform::from_xyz(0.0, 0.0, 500.0),
        tonarack::ui::editor::GraphCamera,
    ));

    app.update();

    let world = app.world_mut();
    let world_entity = world
        .query_filtered::<Entity, With<GraphEditorWorld>>()
        .single(world)
        .unwrap();
    let asset_server = app.world().resource::<AssetServer>().clone();
    let mut commands = app.world_mut().commands();

    let node_ui = spawn_node_shell(
        &mut commands,
        &asset_server,
        "Test Node",
        Vec2::new(100.0, 100.0),
    );
    let node_entity = node_ui.root;
    // Add ComputedNode manually for test since layout system might not run in headless minimal setup properly without full ui schedule
    commands.entity(world_entity).add_child(node_entity);
    commands
        .entity(node_entity)
        .insert(tonarack::audio::graph::NodeId::default());

    app.update(); // Flush commands

    // 1. Simulate finding the header
    // The header is a child of the node. We need to find it.
    let mut header_entity = Entity::PLACEHOLDER;
    {
        let world = app.world_mut();
        let mut query = world.query::<(Entity, &Children)>();
        for (e, children) in query.iter(world) {
            if e == node_entity {
                for child in children {
                    if world
                        .get::<tonarack::ui::widgets::node::NodeHeader>(*child)
                        .is_some()
                    {
                        header_entity = *child;
                        break;
                    }
                }
            }
        }
    }

    assert!(
        header_entity != Entity::PLACEHOLDER,
        "Node Header not found"
    );

    let window_entity = app
        .world_mut()
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(app.world_mut())
        .unwrap();

    app.world_mut().write_message(CursorMoved {
        window: window_entity,
        position: Vec2::new(150.0, 112.0), // 100+50, 100+12
        delta: None,
    });
    // We need to set initial cursor position for update_drag_pos to not jump from 0,0
    if let Some(mut window) = app.world_mut().get_mut::<Window>(window_entity) {
        window.set_cursor_position(Some(Vec2::new(150.0, 112.0)));
    }
    app.update(); // Update Picking / Drag Pos initialization

    // Press Left Button
    // Manually update Input resource to ensure immediate consistency
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: bevy::input::ButtonState::Pressed,
        window: window_entity,
    });

    // Manually force Interaction::Pressed to test drag logic without full Picking simulation
    if let Some(mut interaction) = app.world_mut().get_mut::<Interaction>(header_entity) {
        *interaction = Interaction::Pressed;
    }
    app.update(); // Update Interaction

    // Verify Pressed PRE-UPDATE
    assert_eq!(
        *app.world().get::<Interaction>(header_entity).unwrap(),
        Interaction::Pressed,
        "Interaction should be set manually"
    );

    app.update(); // Update Interaction

    // Verify Pressed POST-UPDATE
    let current_interaction = *app.world().get::<Interaction>(header_entity).unwrap();
    println!("DEBUG: Interaction after update: {current_interaction:?}");
    // assert_eq!(current_interaction, Interaction::Pressed, "Interaction reset by UiPlugin?");
    if current_interaction != Interaction::Pressed {
        // Re-force it if reset (for testing logic without full picking)
        *app.world_mut()
            .get_mut::<Interaction>(header_entity)
            .unwrap() = Interaction::Pressed;
    }

    // 3. Move Mouse
    // We must update Window cursor position for update_drag_pos to work with new logic
    if let Some(mut window) = app.world_mut().get_mut::<Window>(window_entity) {
        window.set_cursor_position(Some(Vec2::new(200.0, 132.0))); // 150+50, 112+20
    }
    app.world_mut().write_message(MouseMotion {
        delta: Vec2::new(50.0, 20.0),
    });

    // Force Interaction::Pressed continuously during update to fight UiPlugin checks
    app.add_systems(
        Update,
        (move |mut q: Query<&mut Interaction>| {
            if let Ok(mut i) = q.get_mut(header_entity) {
                *i = Interaction::Pressed;
                println!("DEBUG: Forced Interaction::Pressed on header_entity");
            } else {
                println!("DEBUG: Could not find header_entity to force Interaction");
            }
        })
        .before(tonarack::ui::interaction::handle_interactions),
    );

    // Run update
    app.update();

    // Run update again to ensure events propagate?
    app.update();

    // 4. Verify Position
    let node_style = app.world().get::<Node>(node_entity).unwrap();
    let left = if let Val::Px(v) = node_style.left {
        v
    } else {
        0.0
    };
    let top = if let Val::Px(v) = node_style.top {
        v
    } else {
        0.0
    };

    // Initial was 100, 100. Delta 50, 20. Should be 150, 120.
    println!("Node position: left={left:?}, top={top:?}");
    assert_eq!(left, 150.0, "Node left position incorrect after drag");
    assert_eq!(top, 120.0, "Node top position incorrect after drag");
}

#[test]
fn test_ui_node_repulsion() {
    let mut app = App::new();
    // ... similar setup ...
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(TransformPlugin);
    app.add_plugins(bevy::picking::DefaultPickingPlugins);
    // app.init_resource::<HoverMap>(); // Removed
    app.add_plugins(bevy::text::TextPlugin);
    app.init_resource::<bevy::prelude::GizmoConfigStore>();
    app.add_systems(Update, |mut q: Query<&mut ViewVisibility>| {
        for mut v in &mut q {
            v.set(Box::new(ViewVisibility::default())).unwrap();
        }
    });
    app.add_plugins(tonarack::ui::physics::PhysicsPlugin);
    app.init_asset::<Shader>();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.init_resource::<tonarack::ui::widgets::widget_interactions::WidgetInputDelta>();
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.add_systems(Update, tonarack::ui::interaction::handle_interactions);
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);

    // Minimal event setup
    app.add_message::<bevy::window::WindowEvent>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseButtonInput>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<tonarack::audio::persistence::SaveGraphEvent>();
    app.add_message::<tonarack::audio::persistence::LoadGraphEvent>();

    // Spawn GraphEditorWorld manually
    app.world_mut().spawn((
        GraphEditorWorld,
        Node::default(),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));
    app.update();

    // Spawn Primary Window for Picking
    app.world_mut().spawn((
        Window {
            title: "Test Window".into(),
            resolution: WindowResolution::new(800, 600),
            ..default()
        },
        PrimaryWindow,
    ));
    let projection = bevy::math::proj::orthographic(0.0, 800.0, 0.0, 600.0, 0.0, 1000.0);
    app.world_mut().spawn((
        Camera2d,
        Camera {
            viewport: Some(Viewport {
                physical_position: UVec2::ZERO,
                physical_size: UVec2::new(800, 600),
                ..default()
            }),
            computed: ComputedCameraValues {
                clip_from_view: projection,
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(800, 600),
                    ..default()
                }),
                old_viewport_size: Some(UVec2::new(800, 600)),
                ..default()
            },
            ..default()
        },
        GlobalTransform::default(),
        Transform::from_xyz(0.0, 0.0, 500.0),
        tonarack::ui::editor::GraphCamera,
    ));
    app.update();

    let world = app.world_mut();
    let mut query = world.query_filtered::<Entity, With<GraphEditorWorld>>();
    let world_entity = query.single(world).unwrap();
    let asset_server = app.world().resource::<AssetServer>().clone();
    let mut commands = app.world_mut().commands();

    // Spawn two overlapping nodes
    let node1 = spawn_node_shell(
        &mut commands,
        &asset_server,
        "Node 1",
        Vec2::new(100.0, 100.0),
    )
    .root;
    let node2 = spawn_node_shell(
        &mut commands,
        &asset_server,
        "Node 2",
        Vec2::new(110.0, 110.0),
    )
    .root; // Very overlapping
    commands.entity(world_entity).add_child(node1);
    commands.entity(world_entity).add_child(node2);
    commands
        .entity(node1)
        .insert(tonarack::audio::graph::NodeId::default());
    commands
        .entity(node2)
        .insert(tonarack::audio::graph::NodeId::default());
    commands
        .entity(node1)
        .insert(tonarack::ui::physics::NodePhysics {
            target_position: Vec2::new(100.0, 100.0),
            current_position: Vec2::new(100.0, 100.0),
            ..default()
        });
    commands
        .entity(node2)
        .insert(tonarack::ui::physics::NodePhysics {
            target_position: Vec2::new(110.0, 110.0),
            current_position: Vec2::new(110.0, 110.0),
            ..default()
        });

    app.update();

    // Run multiple frames to allow repulsion to kick in
    // Run multiple frames to allow repulsion to kick in
    for _ in 0..10 {
        std::thread::sleep(std::time::Duration::from_millis(16));
        app.update();
    }

    let node1_style = app.world().get::<Node>(node1).unwrap();
    let node2_style = app.world().get::<Node>(node2).unwrap();

    let p1 = Vec2::new(
        if let Val::Px(v) = node1_style.left {
            v
        } else {
            0.0
        },
        if let Val::Px(v) = node1_style.top {
            v
        } else {
            0.0
        },
    );
    let p2 = Vec2::new(
        if let Val::Px(v) = node2_style.left {
            v
        } else {
            0.0
        },
        if let Val::Px(v) = node2_style.top {
            v
        } else {
            0.0
        },
    );

    let initial_dist = Vec2::new(100.0, 100.0).distance(Vec2::new(110.0, 110.0));
    let new_dist = p1.distance(p2);

    assert!(
        new_dist > initial_dist,
        "Nodes should have moved apart. Init dist: {initial_dist}, New dist: {new_dist}"
    );
}
#[test]
fn test_ui_knob_interaction() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.init_resource::<Time>();
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.add_message::<tonarack::core::events::AppEvent>();
    app.add_plugins(tonarack::ui::widgets::knob::KnobPlugin);

    app.update();

    let node_id = tonarack::audio::graph::NodeId::default();
    let shell = app
        .world_mut()
        .spawn((
            Node::default(),
            tonarack::audio::graph::PendingProcessor(Box::new(
                tonarack::modules::oscillator::OscillatorNode::default(),
            )),
            tonarack::audio::graph::NodeSettings::default(),
            node_id,
        ))
        .id();

    let container = app
        .world_mut()
        .spawn((Node::default(),))
        .set_parent_in_place(shell)
        .id();

    let spawned_knob = {
        let mut commands = app.world_mut().commands();
        tonarack::ui::widgets::knob::spawn_knob(
            &mut commands,
            container,
            "Test",
            "test",
            (0.0, 1.0),
            (0.5, 0.5),
        )
    };
    assert_ne!(spawned_knob, Entity::PLACEHOLDER);

    app.update();

    let pointer_target = bevy::camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
        .normalize(Some(Entity::PLACEHOLDER))
        .expect("normalize primary window target");
    let pointer_loc = bevy::picking::pointer::Location {
        target: pointer_target,
        position: Vec2::new(100.0, 100.0),
    };

    // 1. Trigger PointerDragStart on the encoder/knob entity
    {
        let loc = pointer_loc.clone();
        let mut commands = app.world_mut().commands();
        commands
            .entity(spawned_knob)
            .trigger(move |entity| bevy::prelude::PointerDragStart {
                entity,
                pointer: bevy::picking::events::Pointer::new(
                    bevy::picking::pointer::PointerId::Mouse,
                    loc,
                ),
                button: bevy::picking::pointer::PointerButton::Primary,
                hit: bevy::picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
            });
    }
    app.update();
    assert!(
        app.world()
            .get::<vut::widgets::UserManipulating>(spawned_knob)
            .is_some(),
        "PointerDragStart must attach UserManipulating to knob"
    );

    // 2. Drag down (+Y screen delta decreases value from 0.5)
    {
        let loc = pointer_loc;
        let delta = Vec2::new(0.0, 22.0);
        let mut commands = app.world_mut().commands();
        commands
            .entity(spawned_knob)
            .trigger(move |entity| bevy::prelude::PointerDrag {
                entity,
                pointer: bevy::picking::events::Pointer::new(
                    bevy::picking::pointer::PointerId::Mouse,
                    loc,
                ),
                button: bevy::picking::pointer::PointerButton::Primary,
                distance: delta.abs(),
                delta,
            });
    }
    app.update();

    // 3. Verify Knob value decreased and emitted AppEvent::ParameterChange
    let knob = app
        .world()
        .get::<tonarack::ui::widgets::controls::Knob>(spawned_knob)
        .unwrap();
    assert!(
        knob.value < 0.45 && knob.value >= 0.0,
        "Knob value should decrease below 0.45 on +22px downward drag, got {}",
        knob.value
    );

    let events = app
        .world()
        .resource::<Messages<tonarack::core::events::AppEvent>>();
    let mut cursor = events.get_cursor();
    let emitted = cursor.read(events).any(|ev| {
        matches!(
            ev,
            tonarack::core::events::AppEvent::ParameterChange {
                node_id: id,
                param_name,
                value,
            } if *id == node_id.0 && param_name == "test" && (*value - knob.value).abs() < 1e-5
        )
    });
    assert!(
        emitted,
        "Dragging knob must emit AppEvent::ParameterChange for parent node"
    );
}

#[test]
fn test_wire_placement_interaction() {
    let mut app = App::new();
    // Minimal Setup
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();
    app.add_plugins(TransformPlugin);
    app.add_plugins(bevy::window::WindowPlugin {
        primary_window: Some(Window {
            resolution: WindowResolution::new(800, 600),
            ..default()
        }),
        ..default()
    });
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();
    app.add_plugins(bevy::text::TextPlugin);
    app.init_resource::<bevy::prelude::GizmoConfigStore>();
    app.init_asset::<Shader>();

    app.init_resource::<Time>();

    // Tona Resources
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.init_resource::<tonarack::ui::widgets::widget_interactions::WidgetInputDelta>();
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.add_systems(Update, tonarack::ui::interaction::handle_interactions);
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);

    // Messages
    app.add_message::<tonarack::core::events::AppEvent>();
    app.add_message::<bevy::window::WindowEvent>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseButtonInput>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<tonarack::audio::persistence::SaveGraphEvent>();
    app.add_message::<tonarack::audio::persistence::LoadGraphEvent>();
    app.add_message::<bevy::input::gestures::PinchGesture>();

    // Window & Camera
    app.world_mut().spawn((
        GraphEditorWorld,
        Node::default(),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));
    app.update();
    // Manual Window Spawn Removed (Handled by WindowPlugin)
    let mut window_query = app
        .world_mut()
        .query_filtered::<Entity, With<PrimaryWindow>>();
    let window_entity = window_query.single(app.world()).unwrap();
    let projection = bevy::math::proj::orthographic(0.0, 800.0, 0.0, 600.0, 0.0, 1000.0);
    app.world_mut().spawn((
        Camera2d,
        Camera {
            viewport: Some(Viewport {
                physical_position: UVec2::ZERO,
                physical_size: UVec2::new(800, 600),
                ..default()
            }),
            computed: ComputedCameraValues {
                clip_from_view: projection,
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(800, 600),
                    ..default()
                }),
                old_viewport_size: Some(UVec2::new(800, 600)),
                ..default()
            },
            ..default()
        },
        tonarack::ui::editor::GraphCamera,
        Transform::default(),
        GlobalTransform::default(),
        Projection::Orthographic(OrthographicProjection::default_2d()),
    ));
    app.update();

    // Spawn 2 Nodes
    drop(app.world().resource::<AssetServer>().clone());
    let mut commands = app.world_mut().commands();

    let port_src_entity = commands
        .spawn((
            tonarack::ui::widgets::ports::Port {
                node_id: tonarack::audio::graph::NodeId(uuid::Uuid::new_v4()),
                pin_id: "Out".to_string(),
                is_input: false,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
            Interaction::default(),
            GlobalTransform::from_translation(Vec3::new(150.0, 300.0, 0.0)),
            Transform::from_translation(Vec3::new(150.0, 300.0, 0.0)),
            Node {
                width: Val::Px(20.0),
                height: Val::Px(20.0),
                ..default()
            },
            ComputedNode {
                size: Vec2::new(20.0, 20.0),
                ..default()
            },
        ))
        .id();

    _ = commands
        .spawn((
            tonarack::ui::widgets::ports::Port {
                node_id: tonarack::audio::graph::NodeId(uuid::Uuid::new_v4()),
                pin_id: "In".to_string(),
                is_input: true,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
            Interaction::default(),
            GlobalTransform::from_translation(Vec3::new(400.0, 300.0, 0.0)),
            Transform::from_translation(Vec3::new(400.0, 300.0, 0.0)),
            Node::default(),
            ComputedNode {
                size: Vec2::new(20.0, 20.0),
                ..default()
            },
        ))
        .id();

    app.update();

    // 1. Drag from Src
    // Update Port Interaction to Pressed
    *app.world_mut()
        .get_mut::<Interaction>(port_src_entity)
        .unwrap() = Interaction::Pressed;
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    // Dynamic calculation of screen coordinates to match camera projection
    let cursor_screen_pos = {
        let (camera, camera_gt) = app
            .world_mut()
            .query_filtered::<(&Camera, &GlobalTransform), With<tonarack::ui::editor::GraphCamera>>(
            )
            .single(app.world())
            .unwrap();
        let port_gt = app.world().get::<GlobalTransform>(port_src_entity).unwrap();
        let Ok(pos) = camera.world_to_viewport(camera_gt, port_gt.translation()) else {
            panic!("Could not project port position to screen");
        };
        println!("DEBUG: Calculated Source Port Screen Pos: {pos:?}");
        pos
    };

    // 1. Force Start Drag (Cursor at Src, Button Pressed)
    app.world_mut().entity_mut(window_entity).insert(Window {
        resolution: bevy::window::WindowResolution::new(800, 600),
        title: "Test Window".into(),
        // cursor_position is private/internal, so we assume default() is None.
        ..default()
    });

    // Force Input Resource
    {
        let mut input = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        input.reset_all();
        input.press(MouseButton::Left);
    }

    // Force Cursor State (Since Window::cursor_position() is None)
    app.world_mut()
        .resource_mut::<tonarack::ui::interaction::InteractionState>()
        .cursor_pos = cursor_screen_pos;

    // Force Port Interaction
    if let Some(mut interaction) = app.world_mut().get_mut::<Interaction>(port_src_entity) {
        *interaction = Interaction::Pressed;
    }

    app.update();

    let state = app
        .world()
        .resource::<tonarack::ui::interaction::InteractionState>();
    match state.mode {
        tonarack::ui::interaction::InteractionMode::DraggingWire { .. } => {}
        _ => panic!("Should be dragging wire, got {:?}", state.mode),
    }

    // 2. Move Mouse to Dst (400, 300)
    // Update Window to be safe (still None)
    app.world_mut().entity_mut(window_entity).insert(Window {
        resolution: bevy::window::WindowResolution::new(800, 600),
        title: "Test Window".into(),
        ..default()
    });

    // Update Cursor State manually
    let target_cursor_pos = Vec2::new(400.0, 300.0);
    app.world_mut()
        .resource_mut::<tonarack::ui::interaction::InteractionState>()
        .cursor_pos = target_cursor_pos;

    // Update Input (Release for Click? Or Drag Release?)
    // If we want to connect, we must RELEASE.
    {
        let mut input = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        input.release(MouseButton::Left);
    }

    app.update();

    // 3. Release
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    app.update();

    // 4. Verify Wire in AudioGraph
    let graph = app.world().resource::<tonarack::audio::graph::AudioGraph>();

    assert!(!graph.wires.is_empty(), "Wire should be created");
}
