use bevy::{
    ecs::system::RunSystemOnce,
    math::Affine2,
    prelude::*,
    ui::{ComputedNode, UiGlobalTransform},
    window::PrimaryWindow,
};
use vut::{SyncCameraViewport, VutPlugin};

const WINDOW_PHYSICAL_EXTENT_PX: u32 = 1_000;
const HIDPI_SCALE_FACTOR: f32 = 2.0;
const INVERSE_HIDPI_SCALE_FACTOR: f32 = 1.0 / HIDPI_SCALE_FACTOR;
const LOGICAL_NODE_SIDE_PX: f32 = 50.0;
const LOGICAL_CENTER_X_PX: f32 = 200.0;
const LOGICAL_CENTER_Y_PX: f32 = 300.0;
const PHYSICAL_NODE_SIDE_PX: f32 = LOGICAL_NODE_SIDE_PX * HIDPI_SCALE_FACTOR;
const PHYSICAL_CENTER_X_PX: f32 = LOGICAL_CENTER_X_PX * HIDPI_SCALE_FACTOR;
const PHYSICAL_CENTER_Y_PX: f32 = LOGICAL_CENTER_Y_PX * HIDPI_SCALE_FACTOR;
const EXPECTED_VIEWPORT_X_PX: u32 = 350;
const EXPECTED_VIEWPORT_Y_PX: u32 = 550;
const EXPECTED_VIEWPORT_SIDE_PX: u32 = 100;

#[test]
fn test_viewport_sync() {
    let mut app = App::new();

    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::render::camera::CameraPlugin);
    app.add_plugins(VutPlugin);

    app.world_mut().spawn((
        bevy::window::Window {
            resolution: bevy::window::WindowResolution::new(
                WINDOW_PHYSICAL_EXTENT_PX,
                WINDOW_PHYSICAL_EXTENT_PX,
            )
            .with_scale_factor_override(HIDPI_SCALE_FACTOR),
            ..default()
        },
        PrimaryWindow,
    ));

    let camera_id = app.world_mut().spawn(Camera::default()).id();
    let zero_camera_id = app.world_mut().spawn(Camera::default()).id();
    let physical_center = Vec2::new(PHYSICAL_CENTER_X_PX, PHYSICAL_CENTER_Y_PX);

    // Zero-size unlaid-out nodes must be skipped so wgpu never receives a 0x0 viewport.
    app.world_mut().spawn((
        Node::default(),
        ComputedNode::default(),
        UiGlobalTransform::from(Affine2::from_translation(physical_center)),
        SyncCameraViewport {
            target_cameras: vec![zero_camera_id],
        },
    ));

    // Laid-out 50x50 logical node centered at (200, 300) logical under scale_factor = 2.0:
    // Bevy 0.20 stores physical pixel size (100x100) and center (400, 600) in ComputedNode / UiGlobalTransform.
    app.world_mut().spawn((
        Node {
            width: Val::Px(LOGICAL_NODE_SIDE_PX),
            height: Val::Px(LOGICAL_NODE_SIDE_PX),
            ..default()
        },
        ComputedNode {
            size: Vec2::new(PHYSICAL_NODE_SIDE_PX, PHYSICAL_NODE_SIDE_PX),
            inverse_scale_factor: INVERSE_HIDPI_SCALE_FACTOR,
            ..default()
        },
        UiGlobalTransform::from(Affine2::from_translation(physical_center)),
        SyncCameraViewport {
            target_cameras: vec![camera_id],
        },
    ));

    app.world_mut()
        .run_system_once(vut::viewport::sync_camera_viewports)
        .expect("sync_camera_viewports system should execute");

    assert!(
        app.world()
            .get::<Camera>(zero_camera_id)
            .expect("zero_camera_id should exist")
            .viewport
            .is_none(),
        "Zero-size UI node must not install a 0x0 camera viewport"
    );

    let cam = app
        .world()
        .get::<Camera>(camera_id)
        .expect("camera_id should exist");
    let Some(vp) = &cam.viewport else {
        panic!("Viewport was not synced!");
    };
    assert_eq!(vp.physical_position.x, EXPECTED_VIEWPORT_X_PX);
    assert_eq!(vp.physical_position.y, EXPECTED_VIEWPORT_Y_PX);
    assert_eq!(vp.physical_size.x, EXPECTED_VIEWPORT_SIDE_PX);
    assert_eq!(vp.physical_size.y, EXPECTED_VIEWPORT_SIDE_PX);
}
