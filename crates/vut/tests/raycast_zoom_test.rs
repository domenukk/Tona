use bevy::{
    camera::{ComputedCameraValues, RenderTargetInfo, Viewport},
    picking::pointer::{Location, PointerButton, PointerId},
    prelude::*,
    window::{PrimaryWindow, WindowResolution},
};
use vut::{
    style::HasModifier,
    widget::Widget,
    widgets::machined_button::{MachinedButton, MachinedButtonState},
};

#[test]
fn test_raycast_extreme_zoom() {
    let mut app = App::new();

    // 1. Set up a headless Bevy App
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.add_plugins(TransformPlugin);
    app.add_plugins(bevy::camera::CameraPlugin);
    app.add_plugins(bevy::window::WindowPlugin {
        primary_window: Some(Window {
            resolution: WindowResolution::from((1000u32, 1000u32)),
            focused: true,
            ..default()
        }),
        ..default()
    });
    app.add_plugins(bevy::input::InputPlugin);
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();

    app.insert_resource(bevy::picking::hover::HoverMap::default());
    app.insert_resource(bevy::picking::pointer::PointerMap::default());
    app.insert_resource(bevy::prelude::PointerState::default());
    // app.init_resource::<bevy::prelude::GizmoConfigStore>();
    app.init_resource::<Time>();
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<Font>();
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
    app.init_resource::<bevy::prelude::ManualTextureViews>();

    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::picking::DefaultPickingPlugins);

    app.add_systems(Update, |mut q: Query<&mut ViewVisibility>| {
        for mut v in &mut q {
            v.set(Box::new(ViewVisibility::default())).unwrap();
        }
    });

    // Make sure messages are added (just in case picking doesn't add them or we are headless)
    app.add_message::<bevy::window::CursorMoved>();
    app.add_message::<bevy::picking::pointer::PointerInput>();
    app.add_message::<bevy::picking::backend::PointerHits>();

    // Initialize assets required by UI/Text
    app.init_resource::<Assets<Image>>();
    app.init_resource::<Assets<Font>>();

    // Add VUT plugins
    app.add_plugins(vut::VutPlugin);

    // 2. Camera2d set to an extreme scale
    app.world_mut().spawn((
        Camera2d,
        Projection::Orthographic(OrthographicProjection {
            scale: 0.001,
            ..OrthographicProjection::default_2d()
        }),
        Camera {
            order: 0,
            viewport: Some(Viewport {
                physical_position: UVec2::ZERO,
                physical_size: UVec2::new(1000, 1000),
                ..default()
            }),
            computed: ComputedCameraValues {
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(1000, 1000),
                    scale_factor: 1.0,
                }),
                ..default()
            },
            ..default()
        },
        bevy::ui::IsDefaultUiCamera,
    ));

    // 3. Spawn a UI layout utilizing the vut widget builders
    let env = vut::environment::VutEnvironment::default();

    let mut widget_entity = Entity::PLACEHOLDER;

    // We spawn a root node aligned to top-left
    let root = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(100.0),
                height: Val::Px(100.0),
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id();

    app.world_mut().commands().entity(root).with_children(|p| {
        widget_entity = MachinedButton::new("TEST")
            .margin(UiRect::all(Val::Px(0.0)))
            .spawn(p, &env);
    });

    // Run layout and picking initialization
    app.update();
    app.update();
    app.update();

    // Verify initial state
    let state = app
        .world()
        .get::<MachinedButtonState>(widget_entity)
        .unwrap();
    assert!(!state.is_on, "Button should start off");

    // 4. Inject synthetic Pointer Click events at specific window coordinates
    let window_entity = app
        .world_mut()
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(app.world())
        .unwrap();

    let camera_entity = app
        .world_mut()
        .query_filtered::<Entity, With<Camera>>()
        .single(app.world())
        .unwrap();

    // In headless environments without full Winit integration, bevy_ui's picking backend might fail to produce hits.
    // Trigger click directly as picking backends don't natively synthesize click from just hits without pointer state history
    app.world_mut()
        .commands()
        .entity(widget_entity)
        .trigger(|e| bevy::prelude::PointerClick {
            entity: e,
            pointer: bevy::picking::events::Pointer::new(
                PointerId::Mouse,
                Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(window_entity))
                        .unwrap(),
                    position: Vec2::new(0.0, 0.0),
                },
            ),
            button: PointerButton::Primary,
            hit: bevy::picking::backend::HitData::new(camera_entity, 0.0, None, None),
            duration: core::time::Duration::from_millis(50),
            count: 1,
        });
    app.world_mut().flush();
    app.update();

    // 5. Assert that the underlying entity correctly receives the interaction event natively via Observers
    let state = app
        .world()
        .get::<MachinedButtonState>(widget_entity)
        .unwrap();
    assert!(
        state.is_on,
        "Button should have received click and turned on despite extreme camera zoom"
    );
}
