use bevy::{
    prelude::*, render::mesh::skinning::SkinnedMeshInverseBindposes, window::WindowResolution,
};
use vut::{
    Widget,
    builder::{Column, Row, Viewport as VutViewport},
    style::HasModifier,
};

#[test]
fn test_viewport_sync() {
    let mut app = App::new();

    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.add_plugins(TransformPlugin);
    app.add_plugins(bevy::camera::CameraPlugin);
    app.add_plugins(bevy::window::WindowPlugin {
        primary_window: Some(Window {
            resolution: WindowResolution::new(1024, 768).with_scale_factor_override(2.0),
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
    app.init_asset::<SkinnedMeshInverseBindposes>();
    app.init_resource::<bevy::prelude::ManualTextureViews>();

    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::picking::DefaultPickingPlugins);
    app.init_resource::<Assets<Image>>();
    app.init_resource::<Assets<Font>>();

    app.add_plugins(vut::VutPlugin);

    let camera_entity = app
        .world_mut()
        .spawn((
            Camera2d,
            Camera {
                order: 1,
                ..default()
            },
        ))
        .id();

    app.world_mut()
        .spawn((Camera2d, Camera::default(), bevy::ui::IsDefaultUiCamera));

    let env = vut::environment::VutEnvironment::default();

    let root = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(1024.0),
                height: Val::Px(768.0),
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
        ))
        .id();

    app.world_mut().commands().entity(root).with_children(|p| {
        Column::new()
            .width(Val::Px(400.0))
            .height(Val::Px(400.0))
            .margin(UiRect::all(Val::Px(50.0)))
            .children(
                Row::new()
                    .width(Val::Percent(100.0))
                    .height(Val::Px(200.0))
                    .margin(UiRect::top(Val::Px(20.0)))
                    .children(
                        VutViewport::new(camera_entity)
                            .width(Val::Px(100.0))
                            .height(Val::Px(100.0)),
                    ),
            )
            .spawn(p, &env);
    });

    app.update();
    app.update();
    app.update();

    let computed_node = app
        .world_mut()
        .query_filtered::<&bevy::ui::ComputedNode, With<vut::viewport::SyncCameraViewport>>()
        .single(app.world())
        .unwrap();

    // Effective UI layout scale applied by Bevy's `UiPlugin` (`1.0 / inverse_scale_factor`).
    let eff_scale = 1.0 / computed_node.inverse_scale_factor();
    // Column has 50 dp all-around margin; inner Row adds 20 dp top margin => (50, 70) dp origin,
    // 100 x 100 dp viewport — verified directly in physical framebuffer pixels (never (0, 0) from
    // an unpopulated 3D `GlobalTransform` and never double-multiplied by `window.scale_factor()`).
    let expected_pos = UVec2::new(
        (50.0 * eff_scale).round() as u32,
        (70.0 * eff_scale).round() as u32,
    );
    let expected_size = UVec2::new(
        (100.0 * eff_scale).round() as u32,
        (100.0 * eff_scale).round() as u32,
    );
    assert_eq!(computed_node.size().round().as_uvec2(), expected_size);

    let camera = app.world().get::<Camera>(camera_entity).unwrap();
    let viewport = camera.viewport.as_ref().unwrap();

    assert_eq!(viewport.physical_position, expected_pos);
    assert_eq!(viewport.physical_size, expected_size);
}
