pub mod occlusion;
mod physics_and_tests;
mod signal;

use std::collections::{HashMap, HashSet};

use bevy::{prelude::*, render::render_resource::PrimitiveTopology, window::PrimaryWindow};
use physics_and_tests::{
    CABLE_GRAVITY_BASE, CABLE_PHYSICS_TIMESTEP, CABLE_VELOCITY_DAMPING, MAX_VERLET_STEP_VELOCITY,
    get_anchor_pos_direct, solve_segment_constraints,
};
pub use physics_and_tests::{
    CablePhysicsCache, WIRE_SNAP_INVALID, WIRE_SNAP_VALID, update_cable_physics_screen_space,
};
pub use signal::{
    CableSignalInputs, CableSignalScratch, propagate_wire_signal_levels, step_cable_rms_envelope,
    update_cable_signal_levels,
};

use crate::{
    audio::{
        graph::{
            AudioGraph, DataType, NodeDefinitionComponent, NodeId, Wire, WireConnected,
            WireDisconnected,
        },
        music::Transport,
    },
    ui::{
        editor::GraphEditorWorld,
        interaction::{InteractionMode, InteractionState},
        theme::Theme,
        widgets::{
            cable_rendering::{
                create_port_flash_animation, spawn_cable_plugs, update_cable_hdr_pulse_waves,
                update_cable_meshes, update_cable_plugs,
            },
            ports::{Port, PortCircle},
        },
    },
};

/// Resource to control visual alignment debugging.
#[derive(Resource, Debug, Default, Reflect)]
#[reflect(Resource)]
pub struct AlignmentDebugResource;

/// A visual cache of physical port positions avoiding per-frame layout recalculations.
#[derive(Resource, Default, Debug)]
pub struct PortVisualMap {
    pub map: HashMap<(NodeId, String), (Vec3, bool)>,
}

/// Shared cached capsule [`Mesh`] handle reused across all cable end plugs (zero duplicate GPU meshes).
#[derive(Resource, Default, Debug)]
pub struct SharedCablePlugMesh(pub Option<Handle<Mesh>>);

/// Shared cached [`ColorMaterial`] handle reused across all cable end plugs (zero duplicate materials).
#[derive(Resource, Default, Debug)]
pub struct SharedCablePlugMaterial(pub Option<Handle<ColorMaterial>>);

/// Change-gating filters preventing idle per-frame `reconcile_cables` O(W * C) scans.
#[derive(bevy::ecs::system::SystemParam)]
pub struct CableReconcileDirtyParams<'w, 's> {
    added_nodes: Query<'w, 's, (), Added<NodeId>>,
    removed_nodes: RemovedComponents<'w, 's, NodeId>,
    added_defs: Query<'w, 's, (), Added<NodeDefinitionComponent>>,
    added_cameras: Query<'w, 's, (), Added<crate::ui::editor::CableCamera>>,
}

impl std::fmt::Debug for CableReconcileDirtyParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CableReconcileDirtyParams")
            .finish_non_exhaustive()
    }
}

/// Plugin for 3D cable rendering and interaction in Screen Space.
#[derive(Debug)]
pub struct Cables3dPlugin;

impl Plugin for Cables3dPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AlignmentDebugResource>();
        app.init_resource::<PortVisualMap>();
        app.init_resource::<SharedCablePlugMesh>();
        app.init_resource::<SharedCablePlugMaterial>();
        app.register_type::<AlignmentDebugResource>();
        app.add_systems(
            Update,
            (
                on_wire_connected,
                on_wire_disconnected,
                ApplyDeferred,
                reconcile_cables,
                sync_drag_cable_3d,
                sync_cable_camera_layer_order,
            )
                .chain(),
        );
        app.add_systems(
            PostUpdate,
            (
                sync_cable_camera_layer_order,
                super::port_visual_map::update_port_visual_map,
                update_cable_physics_screen_space,
                update_cable_meshes,
                update_cable_plugs,
                update_cable_signal_levels,
                update_cable_hdr_pulse_waves,
            )
                .chain()
                .after(bevy::ui::UiSystems::Layout)
                .after(bevy::transform::TransformSystems::Propagate)
                .after(bevy::camera::CameraUpdateSystems)
                .after(crate::ui::layout_jobs::update_node_port_locations),
        );
    }
}

/// Returns `true` when the user is actively dragging, pending, or hovering a patch port.
#[must_use]
pub const fn is_actively_patching(interaction_state: &InteractionState) -> bool {
    matches!(
        interaction_state.mode,
        InteractionMode::DraggingWire { .. } | InteractionMode::WiringPending { .. }
    ) || interaction_state.hovered_port.is_some()
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CableLayerCache {
    initialized: bool,
    mode: crate::ui::theme::CableViewMode,
    actively_patching: bool,
    dragging_wire: bool,
    any_selected: bool,
}

/// Syncs `CableCamera` order between `-5` (behind cards) and `20` (foreground) according to
/// [`crate::ui::theme::CableViewMode`], active wire patching, and node selection spotlighting.
///
/// Mutates `Camera::order` strictly when changed so idle frames perform zero `DerefMut`.
pub fn sync_cable_camera_layer_order(
    cable_mode: Option<Res<crate::ui::theme::CableViewMode>>,
    interaction_state: Option<Res<InteractionState>>,
    q_ports: Query<&vut::Interaction, With<Port>>,
    q_selected: Query<(), With<crate::ui::widgets::Selected>>,
    mut q_cable_cam: Query<&mut Camera, With<crate::ui::editor::CableCamera>>,
    mut cache: Local<CableLayerCache>,
) {
    let mode = crate::ui::theme::CableViewMode::resolve(cable_mode.as_deref());
    let dragging_wire = interaction_state.as_deref().is_some_and(|is| {
        matches!(
            is.mode,
            InteractionMode::DraggingWire { .. } | InteractionMode::WiringPending { .. }
        )
    });
    let port_ui_hovered = q_ports
        .iter()
        .any(|i| matches!(*i, vut::Interaction::Hovered | vut::Interaction::Pressed));
    let actively_patching = interaction_state
        .as_deref()
        .is_some_and(is_actively_patching)
        || port_ui_hovered;
    let any_selected = !q_selected.is_empty()
        || interaction_state
            .as_deref()
            .is_some_and(|is| is.focused_node.is_some());

    let next = CableLayerCache {
        initialized: true,
        mode,
        actively_patching,
        dragging_wire,
        any_selected,
    };
    if *cache == next {
        return;
    }
    *cache = next;

    let bring_to_front = match mode {
        crate::ui::theme::CableViewMode::Smart => actively_patching || any_selected,
        crate::ui::theme::CableViewMode::Front => true,
        crate::ui::theme::CableViewMode::Minimal => dragging_wire,
    };
    let target_order = if bring_to_front {
        crate::ui::editor::CABLE_CAMERA_FOREGROUND_ORDER
    } else {
        crate::ui::editor::CABLE_CAMERA_BACKGROUND_ORDER
    };

    for mut cam in &mut q_cable_cam {
        if cam.order != target_order {
            cam.order = target_order;
        }
    }
}

/// A visible plug cap at the start or end of a cable.
#[derive(Component, Debug, Clone, Copy)]
pub struct CablePlug {
    pub is_start: bool,
}

/// A physical cable simulation component (Direct World Space).
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct Cable3d {
    pub source_node: Option<NodeId>,
    pub source_pin: Option<String>,
    pub target_node: Option<NodeId>,
    pub target_pin: Option<String>,
    pub color: Color,
    pub segments: Vec<Vec3>,
    pub previous_segments: Vec<Vec3>,
    pub length: f32,
    pub stiffness: f32,
    pub iterations: usize,
    pub is_drag: bool,
    pub mouse_target: Option<Vec2>,
    pub thickness: f32,
    pub weight: f32,
    pub rms_level: f32,
    /// Current rendered opacity (`1.0` = opaque, `0.10..0.14` = translucent over selected module).
    pub current_opacity: f32,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct CableSystemParams<'w, 's> {
    pub commands: Commands<'w, 's>,
    pub state: Res<'w, crate::core::state::TonaRackState>,
    pub graph_world_query:
        Query<'w, 's, (Entity, &'static bevy::ui::UiGlobalTransform), With<GraphEditorWorld>>,
    pub node_query: Query<
        'w,
        's,
        (
            &'static NodeId,
            &'static crate::ui::widgets::node::NodePortLocations,
            &'static NodeDefinitionComponent,
        ),
    >,
    pub transport: Option<Res<'w, Transport>>,
    pub port_query: Query<'w, 's, (Entity, &'static Port, &'static Children)>,
    pub circle_query: Query<'w, 's, Entity, With<PortCircle>>,
    pub port_map_res: Res<'w, PortVisualMap>,
    pub children_query: Query<'w, 's, &'static Children>,
    pub camera_query: Query<
        'w,
        's,
        (
            &'static Camera,
            &'static GlobalTransform,
            Option<&'static Projection>,
        ),
        With<crate::ui::editor::CableCamera>,
    >,
    pub window_query: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    pub interaction: Option<Res<'w, crate::ui::interaction::InteractionState>>,
    pub shared_plug_mesh: Option<ResMut<'w, SharedCablePlugMesh>>,
    pub shared_plug_material: Option<ResMut<'w, SharedCablePlugMaterial>>,
}

impl std::fmt::Debug for CableSystemParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CableSystemParams").finish()
    }
}

#[derive(Component, Debug, Default)]
pub struct CableRenderCache {
    pub last_segments: Vec<Vec3>,
    /// Smoothed per-joint X-ray occlusion alphas (`0.10..=1.0`).
    pub last_joint_alphas: Vec<f32>,
    /// Last uploaded per-joint directional pulse brightness gains (`~0.92..=1.24`).
    pub last_joint_gains: Vec<f32>,
    /// Smoothly damped pulse-wave intensity (`0.0..=1.0`, fades cleanly to `0.0` when paused).
    pub smoothed_wave_amp: f32,
    /// Reusable buffer for mesh vertex positions (avoids per-frame allocation).
    pub cached_positions: Vec<[f32; 3]>,
    /// Reusable buffer for mesh vertex normals (avoids per-frame allocation).
    pub cached_normals: Vec<[f32; 3]>,
    /// Reusable buffer for mesh vertex UVs (avoids per-frame allocation).
    pub cached_uvs: Vec<[f32; 2]>,
    /// Reusable buffer for per-vertex RGBA colors (`Mesh::ATTRIBUTE_COLOR`).
    pub cached_colors: Vec<[f32; 4]>,
}

impl Default for Cable3d {
    fn default() -> Self {
        Self {
            source_node: None,
            source_pin: None,
            target_node: None,
            target_pin: None,
            color: Theme::WIRE_DEFAULT,
            segments: Vec::new(),
            previous_segments: Vec::new(),
            length: DEFAULT_CABLE_LENGTH,
            stiffness: DEFAULT_CABLE_STIFFNESS,
            iterations: DEFAULT_CONSTRAINT_ITERATIONS,
            is_drag: false,
            mouse_target: None,
            thickness: CABLE_THICKNESS_CONTROL,
            weight: CABLE_WEIGHT_CONTROL,
            rms_level: 0.0,
            current_opacity: occlusion::CABLE_OPACITY_BACKGROUND_RESTING,
        }
    }
}

/// Sentinel initial alpha selecting `AlphaMode2d::Blend` before restoring exact target color.
const BLEND_MODE_INIT_ALPHA: f32 = 0.999;

/// Creates a [`ColorMaterial`] with `AlphaMode2d::Blend` enabled while preserving `color` at full opacity.
#[must_use]
pub fn blendable_color_material(color: Color) -> ColorMaterial {
    let mut mat = ColorMaterial::from(color.with_alpha(BLEND_MODE_INIT_ALPHA));
    mat.color = color;
    mat
}

/// Number of segments in a cable rope simulation.
pub(super) const CABLE_SEGMENT_COUNT: usize = 36;
/// Number of damped relaxation iterations reaching zero-bounce fixed-point equilibrium.
const EQUILIBRIUM_RELAX_STEPS: usize = 48;
/// Fallback horizontal offset (in world px) before port layout resolves on frame 0.
const INITIAL_FALLBACK_ENDPOINT_X: f32 = 50.0;
/// Z-elevation for an actively dragged cable so it sits crisply above settled cables.
const DRAG_CABLE_Z_LAYER: f32 = 1.0;
/// Bezier droop ratio relative to endpoint distance.
const BEZIER_DROOP_RATIO: f32 = 0.18;
/// Minimum catenary droop in pixels.
const BEZIER_DROOP_MIN_PX: f32 = 4.0;
/// Maximum catenary droop in pixels.
const BEZIER_DROOP_MAX_PX: f32 = 90.0;
/// First cubic Bezier control-point fraction along `p0 -> p1`.
const BEZIER_CTRL_T1: f32 = 0.33;
/// Second cubic Bezier control-point fraction along `p0 -> p1`.
const BEZIER_CTRL_T2: f32 = 0.67;
/// Minimum squared distance between endpoints to run relaxation.
const MIN_ENDPOINT_DIST_SQ: f32 = 1e-6;
/// Sleek braided cord half-thickness (in world px) for audio-type cables.
const CABLE_THICKNESS_AUDIO: f32 = 2.1;
/// Weight for audio-type cables.
const CABLE_WEIGHT_AUDIO: f32 = 1.5;
/// Sleek braided cord half-thickness (in world px) for MIDI-type cables.
const CABLE_THICKNESS_MIDI: f32 = 1.7;
/// Weight for MIDI-type cables.
const CABLE_WEIGHT_MIDI: f32 = 0.7;
/// Sleek braided cord half-thickness (in world px) for control-type cables (default).
const CABLE_THICKNESS_CONTROL: f32 = 1.9;
/// Weight for control-type cables (default).
pub(super) const CABLE_WEIGHT_CONTROL: f32 = 1.0;
/// Base amplitude of subtle audio-reactive cable micro-resonance (scaled by live `rms_level`).
pub(super) const CABLE_PLAY_VIBRATION_AMP: f32 = 1.5;
/// Default cable rest length.
const DEFAULT_CABLE_LENGTH: f32 = 100.0;
/// Default cable stiffness.
const DEFAULT_CABLE_STIFFNESS: f32 = 0.9;
/// Default constraint solver iterations.
const DEFAULT_CONSTRAINT_ITERATIONS: usize = 4;
/// Radius of cable plug mesh capsule.
const PLUG_CAPSULE_RADIUS: f32 = 2.6;
/// Half-length of cable plug mesh capsule.
const PLUG_CAPSULE_HALF_LENGTH: f32 = 1.8;
/// Sleek dark anodized graphite color for resting cable plug barrel caps.
pub const PLUG_COLOR: Color = Color::srgba(0.14, 0.16, 0.20, 0.95);
/// Render layer for cable visuals.
const CABLE_RENDER_LAYER: usize = 2;

fn get_or_create_plug_mesh(
    params: &mut CableSystemParams,
    meshes: &mut Assets<Mesh>,
) -> Handle<Mesh> {
    if let Some(ref mut shared) = params.shared_plug_mesh {
        if let Some(ref existing) = shared.0
            && meshes.contains(existing.id())
        {
            return existing.clone();
        }
        let handle = meshes.add(Mesh::from(Capsule3d::new(
            PLUG_CAPSULE_RADIUS,
            PLUG_CAPSULE_HALF_LENGTH,
        )));
        shared.0 = Some(handle.clone());
        handle
    } else {
        meshes.add(Mesh::from(Capsule3d::new(
            PLUG_CAPSULE_RADIUS,
            PLUG_CAPSULE_HALF_LENGTH,
        )))
    }
}

/// Reusable per-frame deduplication scratch buffer for [`on_wire_connected`].
#[derive(Default, Debug)]
pub struct WireConnectDedupScratch(HashSet<crate::audio::graph::Wire>);

/// Reacts to [`WireConnected`] messages by spawning a new [`Cable3d`] entity.
pub fn on_wire_connected(
    mut params: CableSystemParams,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    events: Option<MessageReader<WireConnected>>,
    cables_query: Query<&Cable3d>,
    mut spawned_this_frame: Local<WireConnectDedupScratch>,
) {
    let Some(mut events) = events else {
        return;
    };
    if events.is_empty() {
        return;
    }
    spawned_this_frame.0.clear();
    for WireConnected(wire) in events.read() {
        let already_exists = cables_query.iter().any(|c| {
            !c.is_drag
                && c.source_node == Some(wire.source_node)
                && c.source_pin.as_deref() == Some(wire.source_pin.as_str())
                && c.target_node == Some(wire.target_node)
                && c.target_pin.as_deref() == Some(wire.target_pin.as_str())
        });
        if already_exists || !spawned_this_frame.0.insert(wire.clone()) {
            continue;
        }
        spawn_cable_for_wire(&mut params, &mut meshes, &mut materials, wire);
    }
}

/// Reacts to [`WireDisconnected`] messages by despawning the matching [`Cable3d`] entity.
pub fn on_wire_disconnected(
    mut params: CableSystemParams,
    events: Option<MessageReader<WireDisconnected>>,
    cables_query: Query<(Entity, &Cable3d)>,
) {
    let Some(mut events) = events else {
        return;
    };
    for WireDisconnected(wire) in events.read() {
        for (entity, cable) in &cables_query {
            if cable.is_drag {
                continue;
            }
            if cable.source_node == Some(wire.source_node)
                && cable.source_pin.as_deref() == Some(wire.source_pin.as_str())
                && cable.target_node == Some(wire.target_node)
                && cable.target_pin.as_deref() == Some(wire.target_pin.as_str())
            {
                debug!(
                    "Despawning Cable3d {:?} for disconnected wire {:?}:{} -> {:?}:{}",
                    entity, wire.source_node, wire.source_pin, wire.target_node, wire.target_pin
                );
                crate::ui::despawn_with_children(
                    &mut params.commands,
                    entity,
                    &params.children_query,
                );
                break;
            }
        }
    }
}

/// Reconciles [`Cable3d`] entities with [`AudioGraph`] wires when graph or node topology changes.
pub fn reconcile_cables(
    mut params: CableSystemParams,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    audio_graph: Res<AudioGraph>,
    cables_query: Query<(Entity, &Cable3d)>,
    internal_nodes: Query<
        &NodeId,
        (
            With<crate::audio::graph::AudioNode>,
            Without<NodeDefinitionComponent>,
        ),
    >,
    (mut dirty, mut initialized): (CableReconcileDirtyParams, Local<bool>),
) {
    let nodes_removed = !dirty.removed_nodes.is_empty();
    for _ in dirty.removed_nodes.read() {}

    if params.camera_query.is_empty() {
        return;
    }

    let needs_reconcile = !*initialized
        || audio_graph.is_changed()
        || !dirty.added_nodes.is_empty()
        || nodes_removed
        || !dirty.added_defs.is_empty()
        || !dirty.added_cameras.is_empty();
    if !needs_reconcile {
        return;
    }
    *initialized = true;

    let is_hidden = |id: NodeId| internal_nodes.iter().any(|&n| n == id);

    for wire in &audio_graph.wires {
        if is_hidden(wire.source_node) || is_hidden(wire.target_node) {
            continue;
        }
        let already_exists = cables_query.iter().any(|(_, c)| {
            !c.is_drag
                && c.source_node == Some(wire.source_node)
                && c.source_pin.as_deref() == Some(wire.source_pin.as_str())
                && c.target_node == Some(wire.target_node)
                && c.target_pin.as_deref() == Some(wire.target_pin.as_str())
        });
        if !already_exists {
            spawn_cable_for_wire(&mut params, &mut meshes, &mut materials, wire);
        }
    }

    for (entity, cable) in &cables_query {
        if cable.is_drag {
            continue;
        }
        let touches_hidden =
            cable.source_node.is_some_and(is_hidden) || cable.target_node.is_some_and(is_hidden);
        let wire_exists = audio_graph.wires.iter().any(|w| {
            Some(w.source_node) == cable.source_node
                && cable.source_pin.as_deref() == Some(w.source_pin.as_str())
                && Some(w.target_node) == cable.target_node
                && cable.target_pin.as_deref() == Some(w.target_pin.as_str())
        });
        if !wire_exists || touches_hidden {
            crate::ui::despawn_with_children(&mut params.commands, entity, &params.children_query);
        }
    }
}

/// Spawns a [`Cable3d`] entity with shared plug capsule mesh and independent blendable plug materials.
fn spawn_cable_for_wire(
    params: &mut CableSystemParams,
    meshes: &mut ResMut<Assets<Mesh>>,
    materials: &mut ResMut<Assets<ColorMaterial>>,
    wire: &Wire,
) {
    if params.camera_query.is_empty() {
        return;
    }

    let start_world =
        get_anchor_pos_direct(params, Some(wire.source_node), Some(&wire.source_pin), true);
    let end_world = get_anchor_pos_direct(
        params,
        Some(wire.target_node),
        Some(&wire.target_pin),
        false,
    );

    let p0 = start_world.unwrap_or(Vec3::ZERO);
    let p1 = end_world.unwrap_or(Vec3::new(INITIAL_FALLBACK_ENDPOINT_X, 0.0, 0.0));
    let initial_visibility = if start_world.is_some() && end_world.is_some() {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };

    let (thickness, weight) = cable_properties_for_port(params, wire.source_node, &wire.source_pin);
    let segments = init_cable_segments_with_weight(p0, p1, weight);

    let plug_mesh = get_or_create_plug_mesh(params, meshes);
    let shared_plug_mat = if let Some(ref mut cache) = params.shared_plug_material {
        cache
            .0
            .get_or_insert_with(|| materials.add(blendable_color_material(PLUG_COLOR)))
            .clone()
    } else {
        materials.add(blendable_color_material(PLUG_COLOR))
    };
    let plug_mat_start = shared_plug_mat.clone();
    let plug_mat_end = shared_plug_mat;

    let mesh = meshes.add(Mesh::new(
        PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::default(),
    ));
    let wire_color = color_for_wire_type(params, wire.source_node, &wire.source_pin);
    let material = materials.add(blendable_color_material(wire_color));

    let mut cable_entity = params.commands.spawn(Cable3d {
        source_node: Some(wire.source_node),
        source_pin: Some(wire.source_pin.clone()),
        target_node: Some(wire.target_node),
        target_pin: Some(wire.target_pin.clone()),
        color: wire_color,
        segments: segments.clone(),
        previous_segments: segments,
        length: p0.distance(p1),
        thickness,
        weight,
        ..default()
    });

    cable_entity.insert((
        Mesh2d(mesh),
        MeshMaterial2d(material),
        Transform::from_xyz(0.0, 0.0, 0.0),
        initial_visibility,
        InheritedVisibility::default(),
        ViewVisibility::default(),
        GlobalTransform::default(),
        CableRenderCache::default(),
        bevy::camera::visibility::RenderLayers::layer(CABLE_RENDER_LAYER),
    ));

    spawn_cable_plugs(
        &mut cable_entity,
        plug_mesh,
        (plug_mat_start, plug_mat_end),
        CABLE_RENDER_LAYER,
    );

    trigger_port_animation(params, wire.source_node, &wire.source_pin, wire_color);
    trigger_port_animation(params, wire.target_node, &wire.target_pin, wire_color);
}

/// Evaluates a cubic Bezier curve point `B(t)` given control points `p0`, `c1`, `c2`, `p1`.
#[must_use]
pub fn evaluate_cubic_bezier(p0: Vec3, c1: Vec3, c2: Vec3, p1: Vec3, t: f32) -> Vec3 {
    let inv_t = 1.0 - t;
    let inv_t2 = inv_t * inv_t;
    let inv_t3 = inv_t2 * inv_t;
    let t2 = t * t;
    let t3 = t2 * t;
    inv_t3 * p0 + 3.0 * inv_t2 * t * c1 + 3.0 * inv_t * t2 * c2 + t3 * p1
}

fn compute_bezier_control_points(p0: Vec3, p1: Vec3) -> (Vec3, Vec3) {
    let dist = p0.distance(p1);
    let droop = (dist * BEZIER_DROOP_RATIO).clamp(BEZIER_DROOP_MIN_PX, BEZIER_DROOP_MAX_PX);
    let c1 = p0.lerp(p1, BEZIER_CTRL_T1) - Vec3::new(0.0, droop, 0.0);
    let c2 = p0.lerp(p1, BEZIER_CTRL_T2) - Vec3::new(0.0, droop, 0.0);
    (c1, c2)
}

/// Fills `segments` in place with the zero-bounce fixed-point catenary between `p0` and `p1`,
/// reusing existing `Vec` capacities without per-frame heap allocation.
pub(super) fn fill_cable_segments_with_weight(
    p0: Vec3,
    p1: Vec3,
    weight: f32,
    segments: &mut Vec<Vec3>,
    prev_scratch: &mut Vec<Vec3>,
) {
    segments.resize(CABLE_SEGMENT_COUNT, Vec3::ZERO);
    let (c1, c2) = compute_bezier_control_points(p0, p1);
    let inv_last = 1.0 / ((CABLE_SEGMENT_COUNT - 1) as f32);
    for (i, seg) in segments.iter_mut().enumerate() {
        *seg = evaluate_cubic_bezier(p0, c1, c2, p1, (i as f32) * inv_last);
    }

    if p0.distance_squared(p1) > MIN_ENDPOINT_DIST_SQ && CABLE_SEGMENT_COUNT > 2 {
        let last = CABLE_SEGMENT_COUNT - 1;
        prev_scratch.resize(CABLE_SEGMENT_COUNT, Vec3::ZERO);
        prev_scratch.copy_from_slice(segments);
        let grav_step = Vec3::new(0.0, CABLE_GRAVITY_BASE * weight, 0.0)
            * (CABLE_PHYSICS_TIMESTEP * CABLE_PHYSICS_TIMESTEP);
        for _ in 0..EQUILIBRIUM_RELAX_STEPS {
            for i in 1..last {
                let pos = segments[i];
                let prev = prev_scratch[i];
                let vel = ((pos - prev) * CABLE_VELOCITY_DAMPING)
                    .clamp_length_max(MAX_VERLET_STEP_VELOCITY);
                prev_scratch[i] = pos;
                segments[i] = pos + vel + grav_step;
            }
            solve_segment_constraints(
                segments,
                p0,
                p1,
                DEFAULT_CONSTRAINT_ITERATIONS,
                DEFAULT_CABLE_STIFFNESS,
            );
        }
    }
}

/// Allocates and initializes equilibrium catenary segments between `p0` and `p1`.
pub(super) fn init_cable_segments_with_weight(p0: Vec3, p1: Vec3, weight: f32) -> Vec<Vec3> {
    let mut segments = Vec::with_capacity(CABLE_SEGMENT_COUNT);
    let mut prev_scratch = Vec::with_capacity(CABLE_SEGMENT_COUNT);
    fill_cable_segments_with_weight(p0, p1, weight, &mut segments, &mut prev_scratch);
    segments
}

fn cable_properties_for_port(
    params: &CableSystemParams,
    source_node: NodeId,
    source_pin: &str,
) -> (f32, f32) {
    if let Some((_, _, node_def)) = params
        .node_query
        .iter()
        .find(|(id, _, _)| **id == source_node)
        && let Some(port) = node_def
            .outputs
            .iter()
            .chain(node_def.inputs.iter())
            .find(|p| p.name == source_pin)
    {
        if port.data_types.contains(&DataType::Audio) {
            return (CABLE_THICKNESS_AUDIO, CABLE_WEIGHT_AUDIO);
        } else if port.data_types.contains(&DataType::Midi) {
            return (CABLE_THICKNESS_MIDI, CABLE_WEIGHT_MIDI);
        }
    }
    if let Some((_, port, _)) = params
        .port_query
        .iter()
        .find(|(_, p, _)| p.node_id == source_node && p.pin_id == source_pin)
    {
        match port.data_type {
            DataType::Audio => return (CABLE_THICKNESS_AUDIO, CABLE_WEIGHT_AUDIO),
            DataType::Midi => return (CABLE_THICKNESS_MIDI, CABLE_WEIGHT_MIDI),
            _ => {}
        }
    }
    (CABLE_THICKNESS_CONTROL, CABLE_WEIGHT_CONTROL)
}

fn color_for_wire_type(params: &CableSystemParams, source_node: NodeId, source_pin: &str) -> Color {
    if let Some((_, _, node_def)) = params
        .node_query
        .iter()
        .find(|(id, _, _)| **id == source_node)
        && let Some(port) = node_def
            .outputs
            .iter()
            .chain(node_def.inputs.iter())
            .find(|p| p.name == source_pin)
    {
        if port.data_types.contains(&DataType::Audio) {
            return Theme::WIRE_AUDIO_HDR;
        } else if port.data_types.contains(&DataType::Midi) {
            return Theme::WIRE_MIDI_HDR;
        }
    }
    if let Some((_, port, _)) = params
        .port_query
        .iter()
        .find(|(_, p, _)| p.node_id == source_node && p.pin_id == source_pin)
    {
        match port.data_type {
            DataType::Audio => return Theme::WIRE_AUDIO_HDR,
            DataType::Midi => return Theme::WIRE_MIDI_HDR,
            _ => {}
        }
    }
    Theme::WIRE_CONTROL_HDR
}

fn trigger_port_animation(
    params: &mut CableSystemParams,
    node_id: NodeId,
    pin_id: &str,
    color: Color,
) {
    for (_, port, children) in &params.port_query {
        if port.node_id == node_id && port.pin_id == pin_id {
            for &child in children {
                if params.circle_query.get(child).is_ok() {
                    let seq = create_port_flash_animation(color);
                    params.commands.entity(child).insert(seq);
                }
            }
        }
    }
}

/// Spawns, updates, or despawns the interactive cable being dragged by the pointer.
pub fn sync_drag_cable_3d(
    mut params: CableSystemParams,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    interaction: Res<InteractionState>,
    mut cables_query: Query<(Entity, &mut Cable3d)>,
) {
    let mode = &interaction.mode;

    let mut current_drag_cable = None;
    for (e, c) in &mut cables_query {
        if c.is_drag {
            if current_drag_cable.is_none() {
                current_drag_cable = Some((e, c));
            } else {
                crate::ui::despawn_with_children(&mut params.commands, e, &params.children_query);
            }
        }
    }

    match mode {
        InteractionMode::DraggingWire {
            source_node,
            source_pin,
            ..
        }
        | InteractionMode::WiringPending {
            source_node,
            source_pin,
            ..
        } => {
            if let Some((_, mut c)) = current_drag_cable {
                if c.mouse_target != Some(interaction.cursor_pos) {
                    c.mouse_target = Some(interaction.cursor_pos);
                }
                if c.source_node != Some(*source_node) {
                    c.source_node = Some(*source_node);
                }
                if c.source_pin.as_deref() != Some(source_pin.as_str()) {
                    c.source_pin = Some(source_pin.clone());
                }
            } else {
                spawn_drag_cable_internal(
                    &mut params,
                    &mut meshes,
                    &mut materials,
                    &interaction,
                    source_node,
                    source_pin,
                );
            }
        }
        _ => {
            if let Some((e, _)) = current_drag_cable {
                crate::ui::despawn_with_children(&mut params.commands, e, &params.children_query);
            }
        }
    }
}

fn spawn_drag_cable_internal(
    params: &mut CableSystemParams,
    meshes: &mut ResMut<Assets<Mesh>>,
    materials: &mut ResMut<Assets<ColorMaterial>>,
    interaction: &InteractionState,
    source_node: &NodeId,
    source_pin: &String,
) {
    let Some((camera, camera_gt, _)) = params.camera_query.iter().next() else {
        return;
    };

    let start_world = get_anchor_pos_direct(params, Some(*source_node), Some(source_pin), true);
    let p1 = match camera.viewport_to_world_2d(camera_gt, interaction.cursor_pos) {
        Ok(p) => Vec3::new(p.x, p.y, 0.0),
        Err(err) => {
            debug!(
                "viewport_to_world_2d failed for {:?}: {err}",
                interaction.cursor_pos
            );
            Vec3::ZERO
        }
    };
    let p0 = start_world.unwrap_or(p1);

    let (thickness, weight) = cable_properties_for_port(params, *source_node, source_pin);
    let segments = init_cable_segments_with_weight(p0, p1, weight);

    let plug_mesh = get_or_create_plug_mesh(params, meshes);
    let shared_plug_mat = if let Some(ref mut cache) = params.shared_plug_material {
        cache
            .0
            .get_or_insert_with(|| materials.add(blendable_color_material(PLUG_COLOR)))
            .clone()
    } else {
        materials.add(blendable_color_material(PLUG_COLOR))
    };
    let plug_mat_start = shared_plug_mat.clone();
    let plug_mat_end = shared_plug_mat;

    let mesh = meshes.add(Mesh::new(
        PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::default(),
    ));
    let material = materials.add(blendable_color_material(Theme::WIRE_DRAG));
    let mut drag_entity = params.commands.spawn((
        Mesh2d(mesh),
        MeshMaterial2d(material),
        Transform::from_xyz(0.0, 0.0, DRAG_CABLE_Z_LAYER),
        Cable3d {
            source_node: Some(*source_node),
            source_pin: Some(source_pin.clone()),
            color: Theme::WIRE_DRAG,
            segments: segments.clone(),
            previous_segments: segments,
            length: p0.distance(p1),
            is_drag: true,
            mouse_target: Some(interaction.cursor_pos),
            thickness,
            weight,
            current_opacity: occlusion::CABLE_OPACITY_FULL,
            ..default()
        },
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
        GlobalTransform::default(),
        CableRenderCache::default(),
        bevy::camera::visibility::RenderLayers::layer(CABLE_RENDER_LAYER),
    ));

    spawn_cable_plugs(
        &mut drag_entity,
        plug_mesh,
        (plug_mat_start, plug_mat_end),
        CABLE_RENDER_LAYER,
    );
}
