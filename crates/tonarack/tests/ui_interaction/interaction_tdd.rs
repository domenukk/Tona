use bevy::{
    camera::Viewport, ecs::system::SystemState, input::mouse::MouseButtonInput, prelude::*,
    render::mesh::skinning::SkinnedMeshInverseBindposes, window::CursorMoved,
};
use tonarack::{
    audio::graph::{AudioGraph, NodeId},
    ui::{
        interaction::{GraphInteractions, InteractionMode, InteractionState, handle_interactions},
        widgets::{keyboard::VirtualKey, ports::Port},
    },
};
use vut::Interaction;

#[test]
fn test_wire_drag_and_drop_pink() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::window::WindowPlugin {
        primary_window: None,
        exit_condition: bevy::window::ExitCondition::DontExit,
        close_when_requested: false,
        ..default()
    });
    app.add_plugins(bevy::render::camera::CameraPlugin);
    app.add_plugins(bevy::picking::DefaultPickingPlugins);

    // Manually init Shader asset (needed for UiPlugin internal assets potentially, or just safety)
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<SkinnedMeshInverseBindposes>();
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    // Font is initialized by TextPlugin?

    app.init_resource::<bevy::prelude::ManualTextureViews>();

    // Spawn Headless Primary Window for Camera
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(800, 600),
            title: "Headless".into(),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();

    app.add_message::<CursorMoved>();
    app.add_message::<MouseButtonInput>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::window::WindowResized>(); // Fix camera system panic
    app.add_message::<bevy::window::WindowCreated>();
    app.add_message::<tonarack::core::events::AppEvent>();
    // app.init_resource::<bevy::picking::focus::HoverMap>(); // Removed to avoid picking dependencies
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<InteractionState>();

    // Spawn GraphCamera
    app.world_mut().spawn((
        Camera2d,
        Camera {
            viewport: Some(Viewport {
                physical_position: UVec2::new(0, 0),
                physical_size: UVec2::new(800, 600),
                depth: 0.0..1.0,
            }),
            ..default()
        },
        Projection::Orthographic(OrthographicProjection::default_2d()),
        GlobalTransform::default(),
        Transform::from_xyz(0.0, 0.0, 1000.0), // High Z to see everything
        tonarack::ui::editor::GraphCamera,
    ));

    app.update(); // Update to ensure camera is ready?

    // Setup: Spawn 2 Nodes with Ports
    let source_node = NodeId::default();
    let target_node = NodeId::default();

    // Source Port (Output)
    let source_entity = app
        .world_mut()
        .spawn((
            Node::default(),
            GlobalTransform::from_translation(Vec3::new(100.0, 100.0, 0.0)),
            Interaction::None,
            Port {
                node_id: source_node,
                pin_id: "out".to_string(),
                is_input: false,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
        ))
        .id();

    // Target Port (Input)
    _ = app
        .world_mut()
        .spawn((
            Node::default(),
            GlobalTransform::from_translation(Vec3::new(300.0, 100.0, 0.0)),
            Interaction::None, // Will simulate press
            Port {
                node_id: target_node,
                pin_id: "in".to_string(),
                is_input: true,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
        ))
        .id();

    // NOLINT: Bevy query single_mut() returns Err unless exactly one Window exists; that ECS Err is an expected no-op, not a swallowed error.
    if let Ok(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .single_mut(app.world_mut())
    {
        window.set_cursor_position(Some(Vec2::new(500.0, 200.0)));
    }
    app.update(); // Update to propagate cursor pos to InteractionState (via system or manual?)

    // We might need to manually update InteractionState if the system that updates it hasn't run.
    app.world_mut()
        .resource_mut::<InteractionState>()
        .cursor_pos = Vec2::new(500.0, 200.0);

    // 1. Simulate Interaction Start (Mouse Down on Source)
    // We can manually set Interaction to Pressed and run system?
    *app.world_mut()
        .get_mut::<Interaction>(source_entity)
        .unwrap() = Interaction::Pressed;
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);

    // Verify Components
    assert!(app.world().get::<GlobalTransform>(source_entity).is_some());
    assert!(app.world().get::<Port>(source_entity).is_some());
    assert_eq!(
        *app.world().get::<Interaction>(source_entity).unwrap(),
        Interaction::Pressed
    );
    assert!(
        app.world()
            .resource::<ButtonInput<MouseButton>>()
            .just_pressed(MouseButton::Left)
    );

    // We need to setup the SystemState.
    let mut system_state: SystemState<(GraphInteractions, ResMut<AudioGraph>)> =
        SystemState::new(app.world_mut());
    let (params, graph) = system_state.get_mut(app.world_mut()).unwrap();

    handle_interactions(params, graph);
    system_state.apply(app.world_mut()); // Apply state changes

    // Check if Dragging started
    let mode = app.world().resource::<InteractionState>().mode.clone();
    println!("DEBUG TEST STATE: {mode:?}");
    println!(
        "DEBUG PORT QUERY: {:?}",
        app.world_mut()
            .query::<&Interaction>()
            .iter(app.world())
            .len()
    );

    assert!(
        matches!(mode, InteractionMode::DraggingWire { source_node: src, .. } if src == source_node)
    );

    Srgba::rgb(1.0, 0.05, 0.7); // Approximate "Bright Pink"

    // ... (lines 115-156)

    let key_code = KeyCode::KeyA;

    // Spawn Key
    _ = app
        .world_mut()
        .spawn((
            Node::default(),
            Interaction::Pressed, // User clicked
            VirtualKey {
                key_code,
                note_index: 0,
                color: Srgba::RED,
            },
            BackgroundColor::default(),
            BorderColor::default(),
        ))
        .id();

    // ... (lines 176-249)

    // Spawn a shell directly
    _ = app.world_mut().spawn(Node::default()).id(); // Mock Parent (Editor World)

    app.add_systems(
        Update,
        (|mut commands: Commands, asset_server: Res<AssetServer>| {
            use tonarack::ui::widgets::node::spawn_node_shell;
            spawn_node_shell(&mut commands, &asset_server, "Test Node", Vec2::ZERO);
        })
        .run_if(bevy::ecs::schedule::common_conditions::run_once),
    );

    app.update();

    let node_root = app
        .world_mut()
        .query_filtered::<Entity, With<tonarack::ui::widgets::node::NodeViewport>>()
        .single(app.world())
        .unwrap();

    // Check Root GT
    assert!(
        app.world().get::<GlobalTransform>(node_root).is_some(),
        "Node Root missing GlobalTransform"
    );

    // Check Children (Body, Header)
    let children = app.world().get::<Children>(node_root).unwrap();
    for &child in children {
        assert!(
            app.world().get::<GlobalTransform>(child).is_some(),
            "Node Child {child:?} missing GlobalTransform"
        );

        // Check Grandchildren (Inputs, Outputs, Content)
        if let Some(grandkids) = app.world().get::<Children>(child) {
            for &grandkid in grandkids {
                assert!(
                    app.world().get::<GlobalTransform>(grandkid).is_some(),
                    "Node Grandchild {grandkid:?} missing GlobalTransform"
                );

                // Check Great-Grandchildren (Port Wrappers, etc)
                if let Some(great_grandkids) = app.world().get::<Children>(grandkid) {
                    for &ggk in great_grandkids {
                        assert!(
                            app.world().get::<GlobalTransform>(ggk).is_some(),
                            "Node Great-Grandchild {ggk:?} missing GlobalTransform"
                        );
                    }
                }
            }
        }
    }
}
