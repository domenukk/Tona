use bevy::{
    camera::{primitives::Frustum, visibility::VisibleEntities},
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    ecs::system::SystemParam,
    prelude::*,
    render::camera::CameraRenderGraph,
};
use vut::Interaction;

#[derive(Component, Debug)]
/// Marker for the top-level editor viewport (clipped).
pub struct GraphEditorCanvas; // The Viewport (Clipped)

#[derive(Component, Debug)]
/// Marker for the workbench drafting-mat background camera (`order: -10`, `layer(3)`).
pub struct BackgroundCamera;

#[derive(Component, Debug)]
/// Marker for the dedicated camera rendering the graph world (`order: 0`, `layer(0)`).
pub struct GraphCamera;

#[derive(Component, Debug)]
/// Marker for the scrollable/zoomable world content container.
pub struct GraphEditorWorld; // The Content (Panned via UI Layout)

#[derive(Component, Debug, Default)]
/// Marker for the trash zone area.
pub struct TrashZone;

#[derive(Component, Debug)]
/// Marker for the spatial parent that handles Zoom Scaling.
pub struct GraphScaler; // The Scaling Parent (SpatialBundle)

#[derive(Resource, Debug, Clone, Copy)]
/// Resource holding the Entity ID of the `GraphEditorWorld`.
pub struct GraphWorldEntity(pub Entity);

#[derive(Component, Debug)]
/// Marker for the overlay camera (HUD).
pub struct OverlayCamera;

#[derive(Component, Debug)]
/// Marker for the 3D camera rendering the cables.
pub struct CableCamera;

/// Render order for the workbench drafting-mat background camera.
pub const BACKGROUND_CAMERA_ORDER: isize = -10;
/// Resting render order for `CableCamera` (behind `GraphCamera` `0`, above `BackgroundCamera` `-10`).
pub const CABLE_CAMERA_BACKGROUND_ORDER: isize = -5;
/// Render order for `GraphCamera` (module faceplates on `layer(0)`).
pub const GRAPH_CAMERA_ORDER: isize = 0;
/// Active patching render order for `CableCamera` (above `GraphCamera` `0`, below `OverlayCamera` `30`).
pub const CABLE_CAMERA_FOREGROUND_ORDER: isize = 20;
/// Render order for `OverlayCamera` (HUD on `layer(1)`).
pub const OVERLAY_CAMERA_ORDER: isize = 30;
/// Orthographic camera near clip plane.
const EDITOR_CAMERA_NEAR: f32 = -2000.0;
/// Orthographic camera far clip plane.
const EDITOR_CAMERA_FAR: f32 = 2000.0;
/// Default editor camera Z position.
const EDITOR_CAMERA_Z: f32 = 500.0;

type ExistingEditorCameras<'w, 's> = (
    Query<'w, 's, Entity, With<BackgroundCamera>>,
    Query<'w, 's, Entity, With<GraphCamera>>,
    Query<'w, 's, Entity, With<CableCamera>>,
    Query<'w, 's, Entity, With<OverlayCamera>>,
);

/// Spawns the graph editor infrastructure.
pub fn spawn_graph_editor(
    mut commands: Commands,
    canvas_query: Query<Entity, With<GraphEditorCanvas>>,
    (bg_cam_query, graph_cam_query, cable_cam_query, overlay_cam_query): ExistingEditorCameras,
    world_query: Query<Entity, With<GraphEditorWorld>>,
    scaler_query: Query<Entity, With<GraphScaler>>,
) {
    spawn_background_camera(&mut commands, bg_cam_query);
    let graph_camera = spawn_graph_camera(&mut commands, graph_cam_query);
    let overlay_camera = spawn_overlay_camera(&mut commands, overlay_cam_query);

    spawn_cable_camera(&mut commands, cable_cam_query);

    spawn_editor_canvas(
        &mut commands,
        canvas_query,
        overlay_camera,
        graph_camera,
        world_query,
        scaler_query,
    );
}

fn spawn_background_camera(commands: &mut Commands, query: Query<Entity, With<BackgroundCamera>>) {
    if query.iter().next().is_some() {
        return;
    }
    commands.spawn((
        Camera2d,
        BackgroundCamera,
        Camera {
            order: BACKGROUND_CAMERA_ORDER,
            is_active: true,
            clear_color: ClearColorConfig::Custom(crate::ui::theme::Theme::WORKBENCH_MAT),
            ..default()
        },
        Projection::Orthographic(OrthographicProjection {
            viewport_origin: Vec2::new(0.0, 1.0),
            scale: 1.0,
            near: EDITOR_CAMERA_NEAR,
            far: EDITOR_CAMERA_FAR,
            ..OrthographicProjection::default_2d()
        }),
        Transform::from_xyz(0.0, 0.0, EDITOR_CAMERA_Z),
        GlobalTransform::default(),
        CameraRenderGraph::new(bevy::core_pipeline::schedule::Core2d),
        Msaa::Off,
        Tonemapping::None,
        DebandDither::default(),
        bevy::camera::visibility::RenderLayers::layer(
            crate::ui::theme::Theme::WORKBENCH_RENDER_LAYER,
        ),
        VisibleEntities::default(),
        Frustum::default(),
    ));
}

fn spawn_graph_camera(commands: &mut Commands, query: Query<Entity, With<GraphCamera>>) -> Entity {
    if let Some(e) = query.iter().next() {
        info!("GraphCamera already exists: {:?}", e);
        e
    } else {
        let e = commands
            .spawn((
                Camera2d,
                GraphCamera,
                bevy::ui::IsDefaultUiCamera,
                Camera {
                    order: GRAPH_CAMERA_ORDER,
                    is_active: true,
                    clear_color: ClearColorConfig::None,
                    ..default()
                },
                Projection::Orthographic(OrthographicProjection {
                    viewport_origin: Vec2::new(0.0, 1.0),
                    near: EDITOR_CAMERA_NEAR,
                    far: EDITOR_CAMERA_FAR,
                    ..OrthographicProjection::default_2d()
                }),
                Transform::from_xyz(0.0, 0.0, EDITOR_CAMERA_Z),
                GlobalTransform::default(),
                CameraRenderGraph::new(bevy::core_pipeline::schedule::Core2d),
                Msaa::Off,
                Tonemapping::None,
                DebandDither::default(),
                bevy::camera::visibility::RenderLayers::layer(0),
                VisibleEntities::default(),
                Frustum::default(),
            ))
            .id();
        info!("Spawned GraphCamera: {:?}", e);
        e
    }
}

fn spawn_overlay_camera(
    commands: &mut Commands,
    query: Query<Entity, With<OverlayCamera>>,
) -> Entity {
    if let Some(e) = query.iter().next() {
        e
    } else {
        commands
            .spawn((
                Camera2d,
                OverlayCamera,
                Camera {
                    order: OVERLAY_CAMERA_ORDER,
                    is_active: true,
                    clear_color: ClearColorConfig::None,
                    ..default()
                },
                Projection::Orthographic(OrthographicProjection {
                    viewport_origin: Vec2::new(0.5, 0.5),
                    near: EDITOR_CAMERA_NEAR,
                    far: EDITOR_CAMERA_FAR,
                    ..OrthographicProjection::default_2d()
                }),
                Transform::default(),
                GlobalTransform::default(),
                CameraRenderGraph::new(bevy::core_pipeline::schedule::Core2d),
                Msaa::Off,
                Tonemapping::None,
                DebandDither::default(),
                bevy::camera::visibility::RenderLayers::layer(1),
                VisibleEntities::default(),
                Frustum::default(),
            ))
            .id()
    }
}

fn spawn_cable_camera(commands: &mut Commands, query: Query<Entity, With<CableCamera>>) {
    if query.iter().next().is_some() {
        return;
    }
    commands.spawn((
        Camera2d,
        CableCamera,
        Camera {
            order: CABLE_CAMERA_BACKGROUND_ORDER,
            is_active: true,
            clear_color: ClearColorConfig::None,
            ..default()
        },
        Projection::Orthographic(OrthographicProjection {
            viewport_origin: Vec2::new(0.0, 1.0),
            scale: 1.0,
            near: EDITOR_CAMERA_NEAR,
            far: EDITOR_CAMERA_FAR,
            ..OrthographicProjection::default_2d()
        }),
        Transform::from_xyz(0.0, 0.0, EDITOR_CAMERA_Z),
        GlobalTransform::default(),
        CameraRenderGraph::new(bevy::core_pipeline::schedule::Core2d),
        Msaa::Off,
        Tonemapping::None,
        DebandDither::default(),
        bevy::camera::visibility::RenderLayers::layer(2),
        VisibleEntities::default(),
        Frustum::default(),
    ));
}

// spawn_editor_world integrated into canvas spawn

fn spawn_editor_canvas(
    commands: &mut Commands,
    query: Query<Entity, With<GraphEditorCanvas>>,
    overlay_camera: Entity,
    graph_camera: Entity,
    world_query: Query<Entity, With<GraphEditorWorld>>,
    scaler_query: Query<Entity, With<GraphScaler>>,
) {
    // If canvas exists, assume setup is done (simplified for test)
    if !query.is_empty() {
        return;
    }

    spawn_canvas_node(commands, overlay_camera);

    let scaler_id = spawn_or_get_scaler(commands, scaler_query, graph_camera);
    let world_id = spawn_or_get_world(commands, world_query, graph_camera);

    // Parent World to Scaler
    // This ensures World (UI Node) inherits Scale from Scaler (Spatial).
    commands.entity(scaler_id).add_child(world_id);
    commands.insert_resource(GraphWorldEntity(world_id));
}

fn spawn_canvas_node(commands: &mut Commands, overlay_camera: Entity) {
    commands.spawn((
        Name::new("GraphEditorCanvas"),
        Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
        GraphEditorCanvas,
        Interaction::None,
        UiTargetCamera(overlay_camera),
        // Canvas and Children (HUD) on Layer 1
        bevy::camera::visibility::RenderLayers::layer(1),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
    ));
}

fn spawn_or_get_scaler(
    commands: &mut Commands,
    scaler_query: Query<Entity, With<GraphScaler>>,
    graph_camera: Entity,
) -> Entity {
    if let Some(e) = scaler_query.iter().next() {
        return e;
    }
    commands
        .spawn((
            Name::new("GraphScaler"),
            Node {
                width: Val::Px(0.0),
                height: Val::Px(0.0),
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                position_type: bevy::ui::PositionType::Absolute,
                ..default()
            },
            UiTransform::default(),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            GraphScaler,
            bevy::camera::visibility::RenderLayers::from_layers(&[0, 2]),
            UiTargetCamera(graph_camera),
        ))
        .id()
}

const GRAPH_WORLD_EXTENT_PX: f32 = 100_000.0;

fn spawn_or_get_world(
    commands: &mut Commands,
    world_query: Query<Entity, With<GraphEditorWorld>>,
    graph_camera: Entity,
) -> Entity {
    if let Some(e) = world_query.iter().next() {
        return e;
    }
    commands
        .spawn((
            Name::new("GraphEditorWorld"),
            Node {
                width: Val::Px(GRAPH_WORLD_EXTENT_PX),
                height: Val::Px(GRAPH_WORLD_EXTENT_PX),
                position_type: bevy::ui::PositionType::Absolute,
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            bevy::ui::GlobalZIndex(0),
            GraphEditorWorld,
            bevy::camera::visibility::RenderLayers::from_layers(&[0, 2]),
            UiTargetCamera(graph_camera),
            Visibility::Visible,
            InheritedVisibility::default(),
            ViewVisibility::default(),
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id()
}

type GraphCameraQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Camera,
        &'static Transform,
        &'static Projection,
    ),
    (
        With<GraphCamera>,
        Without<CableCamera>,
        Without<BackgroundCamera>,
    ),
>;
type CableCameraQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Camera,
        &'static mut Transform,
        &'static mut Projection,
    ),
    (With<CableCamera>, Without<BackgroundCamera>),
>;
type BackgroundCameraSyncQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Transform, &'static mut Projection),
    (
        With<BackgroundCamera>,
        Without<GraphCamera>,
        Without<CableCamera>,
    ),
>;

/// System to sync `CableCamera` and `BackgroundCamera` to `GraphCamera` (Zoom/Pan Sync).
/// Only updates components that have actually changed to avoid triggering unnecessary
/// change detection downstream.
pub fn sync_cable_camera(
    graph_cam: GraphCameraQuery,
    mut cable_cam: CableCameraQuery,
    mut bg_cam: BackgroundCameraSyncQuery,
) {
    if let Some((_, g_cam, g_trans, g_proj)) = graph_cam.iter().next() {
        for (_, mut c_cam, mut c_trans, mut c_proj) in &mut cable_cam {
            if *c_trans != *g_trans {
                *c_trans = *g_trans;
            }
            if !projections_equal(g_proj, &c_proj) {
                *c_proj = g_proj.clone();
            }
            if !viewports_equal(c_cam.viewport.as_ref(), g_cam.viewport.as_ref()) {
                c_cam.viewport.clone_from(&g_cam.viewport);
            }
        }
        for (mut b_trans, mut b_proj) in &mut bg_cam {
            if *b_trans != *g_trans {
                *b_trans = *g_trans;
            }
            if !projections_equal(g_proj, &b_proj) {
                *b_proj = g_proj.clone();
            }
        }
    }
}

/// Clips the `GraphCamera` and `CableCamera` viewports to the `GraphEditorCanvas` bounds.
///
/// This prevents cables (rendered by `CableCamera`) from extending outside the graph
/// editor area and visually overlapping UI elements like the keyboard or transport bar.
pub fn clip_cameras_to_canvas(
    canvas_q: Query<(&bevy::ui::UiGlobalTransform, &ComputedNode), With<GraphEditorCanvas>>,
    mut graph_cam: Query<&mut Camera, (With<GraphCamera>, Without<CableCamera>)>,
    mut cable_cam: Query<&mut Camera, (With<CableCamera>, Without<GraphCamera>)>,
    window_q: Query<&Window, With<bevy::window::PrimaryWindow>>,
) {
    let Some((ugt, computed)) = canvas_q.iter().next() else {
        return;
    };

    let Some(window) = window_q.iter().next() else {
        return;
    };
    let win_w = window.physical_width();
    let win_h = window.physical_height();
    if win_w == 0 || win_h == 0 {
        return;
    }

    // ComputedNode::size() and UiGlobalTransform::translation in Bevy 0.19 are already in physical pixels.
    let physical_size = computed.size();
    if physical_size.x < 1.0 || physical_size.y < 1.0 {
        return;
    }

    let physical_pos = ugt.as_daffine2().translation.as_vec2();
    let physical_top_left = physical_pos - physical_size / 2.0;

    let pos_x = (physical_top_left.x.max(0.0) as u32).min(win_w.saturating_sub(1));
    let pos_y = (physical_top_left.y.max(0.0) as u32).min(win_h.saturating_sub(1));
    let size_w = (physical_size.x as u32).clamp(1, win_w.saturating_sub(pos_x));
    let size_h = (physical_size.y as u32).clamp(1, win_h.saturating_sub(pos_y));

    let viewport = bevy::camera::Viewport {
        physical_position: UVec2::new(pos_x, pos_y),
        physical_size: UVec2::new(size_w, size_h),
        ..default()
    };

    let new_viewport = Some(viewport);
    for mut cam in &mut graph_cam {
        if !viewports_equal(cam.viewport.as_ref(), new_viewport.as_ref()) {
            cam.viewport.clone_from(&new_viewport);
        }
    }
    for mut cam in &mut cable_cam {
        if !viewports_equal(cam.viewport.as_ref(), new_viewport.as_ref()) {
            cam.viewport.clone_from(&new_viewport);
        }
    }
}

/// Compares two optional `Viewport` values by their position and size fields,
/// since `Viewport` does not implement `PartialEq`.
fn viewports_equal(a: Option<&bevy::camera::Viewport>, b: Option<&bevy::camera::Viewport>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            a.physical_position == b.physical_position && a.physical_size == b.physical_size
        }
        (None, None) => true,
        _ => false,
    }
}

/// Compares two `Projection` values by their variant-specific fields,
/// since `Projection` does not implement `PartialEq`.
fn projections_equal(a: &Projection, b: &Projection) -> bool {
    match (a, b) {
        (Projection::Orthographic(a), Projection::Orthographic(b)) => {
            (a.scale - b.scale).abs() < f32::EPSILON
                && a.viewport_origin == b.viewport_origin
                && (a.near - b.near).abs() < f32::EPSILON
                && (a.far - b.far).abs() < f32::EPSILON
        }
        (Projection::Perspective(a), Projection::Perspective(b)) => {
            (a.fov - b.fov).abs() < f32::EPSILON
                && (a.aspect_ratio - b.aspect_ratio).abs() < f32::EPSILON
                && (a.near - b.near).abs() < f32::EPSILON
                && (a.far - b.far).abs() < f32::EPSILON
        }
        // Different variants are never equal.
        _ => false,
    }
}

type AllCamerasQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static GraphCamera>,
        Option<&'static CableCamera>,
        &'static Transform,
    ),
    With<Camera>,
>;

/// Debug system to verify a `GraphCamera` exists. Only runs when cameras are added or removed.
pub fn debug_all_cameras(query: AllCamerasQuery) {
    let found_graph = query.iter().any(|(_, gc, _, _)| gc.is_some());
    if !found_graph {
        debug!("No GraphCamera found in world yet (expected during startup)");
    }
}

type OrphanGlobalTransformFilter = (
    With<GlobalTransform>,
    Or<(Added<GlobalTransform>, Changed<ChildOf>)>,
);

/// Ensures every ancestor of an entity carrying [`GlobalTransform`] also carries
/// [`Transform`] and [`GlobalTransform`] BEFORE `TransformSystems::Propagate` runs,
/// eliminating `warning[B0004]` console floods in both debug and `wasm-release` builds.
pub(crate) fn repair_orphan_global_transforms(
    mut commands: Commands,
    q_added: Query<&ChildOf, OrphanGlobalTransformFilter>,
    q_ancestors: Query<(Has<GlobalTransform>, Option<&ChildOf>)>,
    mut repaired_this_pass: Local<std::collections::HashSet<Entity>>,
) {
    if q_added.is_empty() {
        return;
    }
    repaired_this_pass.clear();
    for parent in &q_added {
        let mut cursor = Some(parent.0);
        for _ in 0..32 {
            let Some(entity) = cursor else {
                break;
            };
            let Ok((has_gt, next_parent)) = q_ancestors.get(entity) else {
                break;
            };
            if !has_gt && repaired_this_pass.insert(entity) {
                commands
                    .entity(entity)
                    .try_insert((Transform::default(), GlobalTransform::default()));
            }
            cursor = next_parent.map(|p| p.0);
        }
    }
}

/// Query for root UI nodes that need targeting — only matches nodes without `UiTargetCamera`,
/// meaning this system only processes newly-spawned root nodes.
type RootUiQuery<'w, 's> =
    Query<'w, 's, Entity, (With<Node>, Without<ChildOf>, Without<UiTargetCamera>)>;

/// System parameters for targeting UI nodes, specifically for overlay assignment.
#[derive(SystemParam, Debug)]
pub struct UiTargetParams<'w, 's> {
    /// Query for root UI nodes that need targeting.
    pub root_query: RootUiQuery<'w, 's>,
    /// Query for the Overlay Camera.
    pub overlay_camera_query: Query<'w, 's, Entity, With<OverlayCamera>>,
}
/// Assigns root UI nodes to the Overlay Camera if not already targeted.
/// The `RootUiQuery` already filters for nodes without `UiTargetCamera`,
/// so this only processes newly-spawned nodes.
pub fn assign_ui_targets(
    mut commands: Commands,
    params: UiTargetParams,
    world_query: Query<(Entity, Option<&UiTargetCamera>), With<GraphEditorWorld>>,
    graph_cam_query: Query<Entity, With<GraphCamera>>,
    layers_query: Query<&bevy::camera::visibility::RenderLayers>,
) {
    let Some(overlay_cam) = params.overlay_camera_query.iter().next() else {
        return;
    };
    let graph_cam = graph_cam_query.iter().next();

    for entity in params.root_query.iter() {
        match commands.get_entity(entity) {
            Ok(mut cmds) => {
                let mut target_cam = overlay_cam;

                let is_layer_1 = if let Ok(layers) = layers_query.get(entity) {
                    layers.intersects(&bevy::camera::visibility::RenderLayers::layer(1))
                } else {
                    false
                };

                if is_layer_1 {
                    target_cam = overlay_cam;
                } else if let Some(g) = graph_cam {
                    target_cam = g;
                }

                cmds.insert(UiTargetCamera(target_cam));
            }
            Err(err) => {
                debug!("Skipping UiTargetCamera assignment for despawned root {entity:?}: {err}");
            }
        }
    }

    // Force GraphEditorWorld to use GraphCamera — only insert if not already correct.
    if let Some(graph_cam_entity) = graph_cam {
        for (world_entity, existing_target) in world_query.iter() {
            let already_correct = existing_target.is_some_and(|t| t.0 == graph_cam_entity);
            if !already_correct && let Ok(mut cmds) = commands.get_entity(world_entity) {
                cmds.insert(UiTargetCamera(graph_cam_entity));
            }
        }
    }
}

/// Only processes Node entities that have just been added to a parent (Added<ChildOf>)
/// and don't yet have `RenderLayers`. This avoids walking the entire hierarchy every frame.
type PropagateQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static ChildOf),
    (
        With<Node>,
        Without<bevy::camera::visibility::RenderLayers>,
        Added<ChildOf>,
    ),
>;

/// Propagates `RenderLayers` from parents to children for UI nodes.
/// Only runs on newly-parented entities to avoid per-frame hierarchy walks.
pub fn propagate_render_layers(
    mut commands: Commands,
    query: PropagateQuery,
    parent_query: Query<&bevy::camera::visibility::RenderLayers>,
) {
    for (entity, child_of) in &query {
        let mut ancestor = child_of.parent();
        for _ in 0..=16 {
            if let Ok(layers) = parent_query.get(ancestor) {
                let new_layers = layers.clone().without(2);
                match commands.get_entity(entity) {
                    Ok(mut cmds) => {
                        cmds.try_insert(new_layers);
                    }
                    Err(err) => {
                        bevy::log::debug!(
                            "Skipping RenderLayers propagation for despawned {entity:?}: {err}"
                        );
                    }
                }
                break;
            }
            if let Ok((_, anc_child_of)) = query.get(ancestor) {
                ancestor = anc_child_of.parent();
            } else {
                break;
            }
        }
    }
}
#[derive(Component, Debug, Default)]
pub struct ManualLayoutSync;

type WorldTransformQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Transform, &'static Node),
    Or<(With<GraphEditorWorld>, With<ManualLayoutSync>)>,
>;

/// Manually syncs `GraphEditorWorld` and `NodeViewport` Transform from Style.
/// This ensures `GlobalTransform` matches the `GraphCamera` expectation (Y-Up World, Y-Down UI -> Negative World Y).
pub fn sync_world_transform_from_style(
    mut query: WorldTransformQuery,
    _: Option<Res<UiScale>>,
    _: Query<&Window, With<bevy::window::PrimaryWindow>>,
) {
    for (mut transform, node) in &mut query {
        let left = match node.left {
            Val::Px(v) => v,
            _ => 0.0,
        };
        let top = match node.top {
            Val::Px(v) => v,
            _ => 0.0,
        };

        if (transform.translation.x - left).abs() > 1e-4
            || (transform.translation.y - (-top)).abs() > 1e-4
            || (transform.scale - Vec3::ONE).length_squared() > 1e-6
        {
            transform.translation.x = left;
            transform.translation.y = -top;
            // NO SPATIAL SCALE on container: UiScale + Camera scale handle everything
            transform.scale = Vec3::ONE;
        }
    }
}

/// Cameras whose projection follows the graph zoom level.
type ZoomedCameraFilter = Or<(With<GraphCamera>, With<CableCamera>, With<BackgroundCamera>)>;

/// Zoom delta below which an interactive zoom gesture is considered settled.
const ZOOM_SETTLE_DELTA_EPS: f32 = 0.002;
const ZOOM_MOTION_EPS: f32 = 0.0005;
const MIN_EFFECTIVE_ZOOM: f32 = 0.1;
const MAX_EFFECTIVE_ZOOM: f32 = 10.0;
const ZOOM_SYNC_EPS: f32 = 0.0001;
/// Consecutive stationary frames required after an interactive zoom gesture before committing
/// crisp `1:1` `UiScale` glyph rasterization (~50 ms at 60 Hz).
const ZOOM_SETTLE_FRAMES_REQUIRED: u8 = 3;
/// Minimum relative zoom ratio change required to trigger a final settled `UiScale` re-commit.
const ZOOM_RASTER_RECOMMIT_RATIO_EPS: f32 = 0.03;
/// Upscale ratio (`zoom / ui_scale`) above which an active zoom-in commits a fresh crisp
/// raster tier mid-gesture so text and icons never stretch blurry when zooming in deeply.
const ZOOM_MID_GESTURE_UPSCALE_TRIGGER: f32 = 1.25;
/// Downscale ratio (`zoom / ui_scale`) below which an active zoom-out commits a lighter
/// raster tier mid-gesture.
const ZOOM_MID_GESTURE_DOWNSCALE_TRIGGER: f32 = 0.55;
/// Minimum frames between progressive mid-gesture `UiScale` re-commits (~50 ms at 60 Hz).
const ZOOM_MID_GESTURE_COOLDOWN_FRAMES: u8 = 3;
/// Predictive lead multiplier when committing higher-res glyphs mid-zoom-in (capped by `target_zoom`)
/// so the GPU residual stays `<= 1.0` (sharp downsampling) across the next zoom frames.
const ZOOM_MID_GESTURE_LEAD_FACTOR: f32 = 1.15;
/// Maximum cached `FontAtlasKey` entries before evicting stale zoom-tier atlases when settled.
const MAX_CACHED_FONT_ATLAS_KEYS: usize = 32;
/// Quantum step (`0.025`) used for navigated `UiScale` raster tiers so zoom gestures reuse atlases.
const RASTER_UI_SCALE_QUANTUM: f32 = 0.025;

#[inline]
fn quantize_raster_scale(scale: f32) -> f32 {
    ((scale / RASTER_UI_SCALE_QUANTUM).round() * RASTER_UI_SCALE_QUANTUM)
        .clamp(MIN_EFFECTIVE_ZOOM, MAX_EFFECTIVE_ZOOM)
}

/// Pure decision helper determining whether `sync_graph_scale` should commit a new crisp
/// `UiScale` raster tier on this frame (initial sync, progressive mid-zoom tier, or settled 1:1).
#[must_use]
pub fn compute_next_raster_ui_scale(
    current_raster: f32,
    zoom: f32,
    target_zoom: f32,
    initialized: bool,
    user_has_navigated: bool,
    stationary_frames: u8,
    frames_since_commit: u8,
) -> Option<f32> {
    let safe_raster = current_raster.clamp(MIN_EFFECTIVE_ZOOM, MAX_EFFECTIVE_ZOOM);
    let safe_zoom = zoom.clamp(MIN_EFFECTIVE_ZOOM, MAX_EFFECTIVE_ZOOM);
    let safe_target = target_zoom.clamp(MIN_EFFECTIVE_ZOOM, MAX_EFFECTIVE_ZOOM);

    if !initialized || !user_has_navigated {
        return ((safe_zoom - safe_raster).abs() > ZOOM_SYNC_EPS).then_some(safe_zoom);
    }

    let ratio = safe_zoom / safe_raster;
    if stationary_frames >= ZOOM_SETTLE_FRAMES_REQUIRED {
        let snapped = quantize_raster_scale(safe_zoom);
        let needs_settle = (ratio - 1.0).abs() > ZOOM_RASTER_RECOMMIT_RATIO_EPS
            && (snapped - safe_raster).abs() > ZOOM_SYNC_EPS;
        return needs_settle.then_some(snapped);
    }

    if frames_since_commit >= ZOOM_MID_GESTURE_COOLDOWN_FRAMES {
        if ratio >= ZOOM_MID_GESTURE_UPSCALE_TRIGGER {
            let lead = quantize_raster_scale(
                (safe_zoom * ZOOM_MID_GESTURE_LEAD_FACTOR).min(safe_target.max(safe_zoom)),
            );
            if (lead - safe_raster).abs() > ZOOM_SYNC_EPS {
                return Some(lead);
            }
        } else if ratio <= ZOOM_MID_GESTURE_DOWNSCALE_TRIGGER {
            let snapped = quantize_raster_scale(safe_zoom);
            if (snapped - safe_raster).abs() > ZOOM_SYNC_EPS {
                return Some(snapped);
            }
        }
    }

    None
}

/// Returns the effective UI graph zoom (`ui_scale * GraphScaler.UiTransform.scale.x`).
#[must_use]
pub fn effective_graph_zoom(ui_scale: f32, scaler_transform: Option<&UiTransform>) -> f32 {
    let base = if ui_scale.is_finite() && ui_scale > MIN_EFFECTIVE_ZOOM {
        ui_scale
    } else {
        1.0
    };
    let residual = scaler_transform.map_or(1.0, |t| {
        if t.scale.x.is_finite() && t.scale.x > 0.0 {
            t.scale.x
        } else {
            1.0
        }
    });
    base * residual
}

/// Local tracking state for progressive mid-zoom and settle-commit GPU zoom synchronization.
#[derive(Debug, Default)]
pub struct GraphZoomSyncCache {
    initialized: bool,
    last_zoom: f32,
    stationary_frames: u8,
    frames_since_commit: u8,
}

type GraphScalerQuery<'w, 's> =
    Query<'w, 's, (&'static mut Transform, Option<&'static mut UiTransform>), With<GraphScaler>>;

/// System parameters for [`sync_graph_scale`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct SyncGraphScaleParams<'w, 's> {
    pub interaction: Res<'w, crate::ui::interaction::InteractionState>,
    pub ui_scale: ResMut<'w, UiScale>,
    pub camera_query: Query<'w, 's, &'static mut Projection, ZoomedCameraFilter>,
    pub scaler_query: GraphScalerQuery<'w, 's>,
    pub font_atlas_set: Option<ResMut<'w, bevy::text::FontAtlasSet>>,
    pub images: Option<ResMut<'w, Assets<Image>>>,
    pub cache: Local<'s, GraphZoomSyncCache>,
}

impl std::fmt::Debug for SyncGraphScaleParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncGraphScaleParams")
            .finish_non_exhaustive()
    }
}

fn evict_stale_font_atlases(
    font_atlas_set: Option<&mut bevy::text::FontAtlasSet>,
    images: Option<&mut Assets<Image>>,
) {
    let Some(atlas_set) = font_atlas_set else {
        return;
    };
    if atlas_set.len() <= MAX_CACHED_FONT_ATLAS_KEYS {
        return;
    }
    if let Some(img_assets) = images {
        for atlases in atlas_set.values() {
            for atlas in atlases {
                img_assets.remove(&atlas.texture);
            }
        }
    }
    atlas_set.clear();
}

/// Synchronizes camera projections, `GraphScaler` GPU `UiTransform`, and settle-committed `UiScale`.
///
/// Active zoom gestures scale purely on the GPU via `GraphScaler`'s `UiTransform` with zero
/// per-frame `FontAtlas` allocations or HUD re-layouts, then commit crisp `1:1` `UiScale` once
/// zoom settles (with bounded `FontAtlasSet` eviction so VRAM never leaks).
pub fn sync_graph_scale(mut params: SyncGraphScaleParams) {
    let raw_zoom = params.interaction.zoom_level;
    let zoom = if raw_zoom.is_finite() {
        raw_zoom.clamp(MIN_EFFECTIVE_ZOOM, MAX_EFFECTIVE_ZOOM)
    } else {
        1.0
    };
    let target_zoom = params
        .interaction
        .target_zoom_level
        .clamp(MIN_EFFECTIVE_ZOOM, MAX_EFFECTIVE_ZOOM);
    let is_moving = (zoom - target_zoom).abs() > ZOOM_SETTLE_DELTA_EPS
        || (params.cache.initialized && (zoom - params.cache.last_zoom).abs() > ZOOM_MOTION_EPS);

    if is_moving {
        params.cache.stationary_frames = 0;
    } else {
        params.cache.stationary_frames = params.cache.stationary_frames.saturating_add(1);
    }

    let mut has_ui_scaler = false;
    for (mut t, ui_tf) in &mut params.scaler_query {
        if (t.scale.x - 1.0).abs() > 0.001 {
            t.scale = Vec3::splat(1.0);
        }
        if ui_tf.is_some() {
            has_ui_scaler = true;
        }
    }

    if has_ui_scaler {
        params.cache.frames_since_commit = params.cache.frames_since_commit.saturating_add(1);
        if let Some(next_raster) = compute_next_raster_ui_scale(
            params.ui_scale.0,
            zoom,
            target_zoom,
            params.cache.initialized,
            params.interaction.user_has_navigated,
            params.cache.stationary_frames,
            params.cache.frames_since_commit,
        ) {
            if params.cache.stationary_frames >= ZOOM_SETTLE_FRAMES_REQUIRED {
                evict_stale_font_atlases(
                    params.font_atlas_set.as_deref_mut(),
                    params.images.as_deref_mut(),
                );
            }
            params.ui_scale.0 = next_raster;
            params.cache.frames_since_commit = 0;
        }
        let active_raster = params
            .ui_scale
            .0
            .clamp(MIN_EFFECTIVE_ZOOM, MAX_EFFECTIVE_ZOOM);
        let residual = Vec2::splat(zoom / active_raster);
        for (_, ui_tf_opt) in &mut params.scaler_query {
            if let Some(mut ui_tf) = ui_tf_opt
                && (ui_tf.scale - residual).length_squared() > ZOOM_SYNC_EPS * ZOOM_SYNC_EPS
            {
                ui_tf.scale = residual;
            }
        }
    } else if (params.ui_scale.0 - zoom).abs() > ZOOM_SYNC_EPS {
        params.ui_scale.0 = zoom;
    }

    for mut proj in &mut params.camera_query {
        if let Projection::Orthographic(ref mut ortho) = *proj {
            let target_scale = 1.0 / zoom;
            if (ortho.scale - target_scale).abs() > ZOOM_SYNC_EPS {
                ortho.scale = target_scale;
            }
        }
    }
    params.cache.initialized = true;
    params.cache.last_zoom = zoom;
}

/// DEBUG: Diagnoses widget interactivity by logging which entity receives a
/// pointer press and whether knob (encoder) values actually change on drag.
///
/// This distinguishes three failure modes for "widgets not working":
/// 1. No `PRESSED` line when clicking a knob -> picking never reaches the widget.
/// 2. `PRESSED` on a non-widget entity -> another node/overlay intercepts the pick.
/// 3. `PRESSED` on the encoder but no `value ->` line on drag -> the drag observer
///    or delta path is broken.
///
/// Uses `warn!` for press events (rare, user-driven) and `debug!` for value
/// changes (frequent, includes preset-loading bursts) so the default
/// `RUST_LOG=warn` stays quiet. A warmup skips the spawn-time `Changed` burst.
#[cfg(debug_assertions)]
pub fn debug_widget_probe(
    q_pressed: Query<(Entity, &Interaction, Option<&Name>), Changed<Interaction>>,
    q_value: Query<
        (Entity, &vut::widgets::encoder::EncoderState),
        Changed<vut::widgets::encoder::EncoderState>,
    >,
    mut warmup: Local<u32>,
) {
    const WARMUP_FRAMES: u32 = 300;
    if *warmup < WARMUP_FRAMES {
        *warmup += 1;
        return;
    }

    for (entity, interaction, name) in &q_pressed {
        if *interaction == Interaction::Pressed {
            if let Some(n) = name {
                warn!("WIDGET_PROBE: PRESSED {entity:?} name='{n}'");
            } else {
                warn!("WIDGET_PROBE: PRESSED {entity:?} (unnamed)");
            }
        }
    }
    for (entity, state) in &q_value {
        debug!(
            "WIDGET_PROBE: encoder {entity:?} value -> {:.4}",
            state.current
        );
    }
}

#[derive(Debug)]
/// Plugin for handling the Graph Editor UI, including camera, canvas, and zoom logic.
pub struct GraphEditorPlugin;
impl Plugin for GraphEditorPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreStartup, spawn_graph_editor)
            .add_systems(
                PostUpdate,
                sync_cable_camera.before(bevy::camera::CameraUpdateSystems),
            )
            .add_systems(
                PostUpdate,
                (
                    assign_ui_targets,
                    repair_orphan_global_transforms,
                    ApplyDeferred,
                    sync_world_transform_from_style,
                    propagate_render_layers,
                    clip_cameras_to_canvas,
                )
                    .chain()
                    .after(bevy::ui::UiSystems::Layout)
                    .before(bevy::transform::TransformSystems::Propagate),
            );
    }
}
