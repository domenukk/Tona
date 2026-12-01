use bevy::{
    camera::{ComputedCameraValues, RenderTargetInfo, Viewport},
    input::touch::{TouchInput, TouchPhase},
    prelude::*,
    window::{PrimaryWindow, WindowResolution},
};
use tonarack::ui::{editor::GraphEditorWorld, widgets::node::spawn_node_shell};
use vut::Interaction;

#[test]
fn test_touch_node_dragging() {
    let mut app = App::new();

    // Minimal headless plugins
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();
    app.add_plugins(TransformPlugin);
    app.add_plugins(bevy::camera::CameraPlugin);

    app.add_plugins(bevy::text::TextPlugin);
    app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
    app.init_resource::<bevy::prelude::GizmoConfigStore>();
    app.add_systems(Update, |mut q: Query<&mut ViewVisibility>| {
        for mut v in &mut q {
            v.set(Box::new(ViewVisibility::default())).unwrap(); // Force visibility for checks
        }
    });

    app.init_resource::<Time>();
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<Font>();
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_resource::<bevy::prelude::ManualTextureViews>();

    // Register necessary events
    app.add_message::<bevy::window::WindowEvent>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseButtonInput>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<bevy::window::CursorMoved>();
    app.add_message::<bevy::picking::pointer::PointerInput>();
    app.add_message::<bevy::picking::backend::PointerHits>();
    app.add_message::<tonarack::audio::persistence::SaveGraphEvent>();
    app.add_message::<tonarack::audio::persistence::LoadGraphEvent>();
    app.add_message::<tonarack::core::events::AppEvent>();
    app.add_message::<bevy::input::gestures::PinchGesture>();

    // Add Tona Plugins
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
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

    // Spawn Primary Window
    _ = app
        .world_mut()
        .spawn((
            Window {
                title: "Test Window".into(),
                resolution: WindowResolution::new(800, 600),
                ..default()
            },
            PrimaryWindow,
        ))
        .id();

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
    commands.entity(world_entity).add_child(node_entity);
    commands
        .entity(node_entity)
        .insert(tonarack::audio::graph::NodeId::default());

    app.update(); // Flush commands

    // Find Header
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

    // 1. Force Interaction::Pressed on Header (simulate Bevy's internal UI picking finding a touch)
    if let Some(mut interaction) = app.world_mut().get_mut::<Interaction>(header_entity) {
        *interaction = Interaction::Pressed;
    }

    // 2. Simulate Touch Start
    // Touch at (150, 110) hitting the header
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(150.0, 110.0),
        force: None,
        id: 1,
        window: Entity::PLACEHOLDER,
    });

    // InputPlugin isn't fully loaded yet; ensure the Touches resource exists
    // so handle_interactions can read touch state.
    {
        app.world_mut().resource_mut::<Touches>();
    }

    app.add_plugins(bevy::input::InputPlugin);

    app.update(); // Process TouchInput -> Touches

    // 3. Verify Mode is DraggingNode
    // This should FAIL if `handle_interactions` only checks MouseButton
    let state = app
        .world()
        .resource::<tonarack::ui::interaction::InteractionState>();
    if let tonarack::ui::interaction::InteractionMode::DraggingNode(_) = state.mode {
        // Success
    } else {
        panic!(
            "Should have entered DraggingNode mode with Touch! Current mode: {:?}",
            state.mode
        );
    }
}
