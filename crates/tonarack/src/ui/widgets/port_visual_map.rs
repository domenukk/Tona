//! Port visual map synchronization with zero-idle-churn guards and `UiScale`-accurate collapsed headers.

use std::collections::HashMap;

use bevy::{prelude::*, ui::UiGlobalTransform, window::PrimaryWindow};

use super::cables_3d::PortVisualMap;
use crate::{
    audio::graph::NodeId,
    ui::{
        editor::CableCamera,
        widgets::{
            node::NodeCollapsed,
            ports::{Port, PortCircle},
        },
    },
};

const COLLAPSED_HEADER_EDGE_INSET_PX: f32 = 6.0;
const COLLAPSED_HEADER_CENTER_Y_PX: f32 = 14.0;
const COLLAPSED_MAX_INSET_FRAC: f32 = 0.45;
const MAX_PORT_SUBTREE_STEPS: usize = 200;
/// Lower bound on window DPI, inverse scale, and `UiScale` preventing minimized-window div-by-zero.
const MIN_SCALE_FACTOR: f32 = 1e-4;
const POSITION_CHANGE_SQ_EPS: f32 = 1e-6;
const SCALE_CHANGE_EPS: f32 = 1e-4;

type PortVisualMapQueryData = (
    Entity,
    &'static Port,
    &'static GlobalTransform,
    &'static UiGlobalTransform,
    &'static ComputedNode,
    Option<&'static Children>,
    Option<&'static Node>,
);

type DirtyPortFilter = Or<(
    Added<Port>,
    Changed<Port>,
    Changed<UiGlobalTransform>,
    Changed<ComputedNode>,
    Changed<Node>,
)>;

type DirtyCircleFilter = (
    With<PortCircle>,
    Or<(
        Added<PortCircle>,
        Changed<UiGlobalTransform>,
        Changed<ComputedNode>,
    )>,
);

type DirtyCollapsedFilter = (
    With<NodeCollapsed>,
    Or<(
        Added<NodeCollapsed>,
        Changed<UiGlobalTransform>,
        Changed<ComputedNode>,
    )>,
);

type DirtyCameraFilter = (
    With<CableCamera>,
    Or<(
        Changed<Camera>,
        Changed<GlobalTransform>,
        Changed<Projection>,
    )>,
);

/// Cached `(scale_factor, ui_scale, proj_scale, physical_offset)` guarding idle frames in [`update_port_visual_map`].
#[derive(Debug, Default)]
pub struct PortVisualMapSyncCache {
    initialized: bool,
    last_window_scale: f32,
    last_ui_scale: f32,
    last_proj_scale: f32,
    last_physical_offset: Vec2,
}

/// Entity-to-port-key cache backing despawn cleanup in [`update_port_visual_map`].
#[derive(Debug, Default)]
pub struct PortEntityKeyCache(HashMap<Entity, (NodeId, String)>);

#[derive(bevy::ecs::system::SystemParam)]
pub struct PortVisualMapQueries<'w, 's> {
    pub port_query: Query<'w, 's, PortVisualMapQueryData>,
    pub dirty_ports: Query<'w, 's, (), (With<Port>, DirtyPortFilter)>,
    pub circle_query: Query<
        'w,
        's,
        (
            &'static GlobalTransform,
            &'static UiGlobalTransform,
            Option<&'static ComputedNode>,
        ),
        With<PortCircle>,
    >,
    pub dirty_circles: Query<'w, 's, (), DirtyCircleFilter>,
    pub children_query: Query<'w, 's, &'static Children>,
    pub collapsed_node_query: Query<
        'w,
        's,
        (
            &'static NodeId,
            &'static UiGlobalTransform,
            &'static ComputedNode,
        ),
        With<NodeCollapsed>,
    >,
    pub dirty_collapsed: Query<'w, 's, (), DirtyCollapsedFilter>,
    pub removed_collapsed: RemovedComponents<'w, 's, NodeCollapsed>,
    pub camera_query: Query<
        'w,
        's,
        (
            &'static Camera,
            &'static GlobalTransform,
            Option<&'static Projection>,
        ),
        With<CableCamera>,
    >,
    pub dirty_camera: Query<'w, 's, (), DirtyCameraFilter>,
    pub window_query: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    pub ui_scale: Option<Res<'w, UiScale>>,
}

impl std::fmt::Debug for PortVisualMapQueries<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PortVisualMapQueries")
            .finish_non_exhaustive()
    }
}

pub trait PortKeyBorrow {
    fn node_id(&self) -> NodeId;
    fn pin_id(&self) -> &str;
}

impl PortKeyBorrow for (NodeId, String) {
    fn node_id(&self) -> NodeId {
        self.0
    }
    fn pin_id(&self) -> &str {
        &self.1
    }
}

impl PortKeyBorrow for (NodeId, &str) {
    fn node_id(&self) -> NodeId {
        self.0
    }
    fn pin_id(&self) -> &str {
        self.1
    }
}

impl<'a> std::borrow::Borrow<dyn PortKeyBorrow + 'a> for (NodeId, String) {
    fn borrow(&self) -> &(dyn PortKeyBorrow + 'a) {
        self
    }
}

impl PartialEq for dyn PortKeyBorrow + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.node_id() == other.node_id() && self.pin_id() == other.pin_id()
    }
}

impl Eq for dyn PortKeyBorrow + '_ {}

impl std::hash::Hash for dyn PortKeyBorrow + '_ {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.node_id().hash(state);
        self.pin_id().hash(state);
    }
}

impl PortVisualMap {
    /// Looks up a port entry by `(NodeId, &str)` without allocating a `String`.
    #[must_use]
    pub fn get_port(&self, node_id: NodeId, pin_id: &str) -> Option<&(Vec3, bool)> {
        let key = (node_id, pin_id);
        self.map.get(&key as &dyn PortKeyBorrow)
    }

    /// Mutably looks up a port entry by `(NodeId, &str)` without allocating a `String`.
    #[must_use]
    pub fn get_port_mut(&mut self, node_id: NodeId, pin_id: &str) -> Option<&mut (Vec3, bool)> {
        let key = (node_id, pin_id);
        self.map.get_mut(&key as &dyn PortKeyBorrow)
    }

    /// Checks whether a port entry exists by `(NodeId, &str)` without allocating a `String`.
    #[must_use]
    pub fn contains_port(&self, node_id: NodeId, pin_id: &str) -> bool {
        let key = (node_id, pin_id);
        self.map.contains_key(&key as &dyn PortKeyBorrow)
    }
}

fn collapsed_node_port_world_pos(
    queries: &PortVisualMapQueries,
    port: &Port,
    camera: &Camera,
    camera_gt: &GlobalTransform,
    physical_offset: Vec2,
    dpi: f32,
    total_ui_scale: f32,
) -> Option<Vec3> {
    let (_, node_ugt, node_computed) = queries
        .collapsed_node_query
        .iter()
        .find(|(nid, _, _)| **nid == port.node_id)?;
    let node_center = node_ugt.as_daffine2().translation.as_vec2();
    let transform_scale = node_ugt
        .as_daffine2()
        .matrix2
        .x_axis
        .length()
        .max(f64::from(MIN_SCALE_FACTOR)) as f32;
    let node_size = node_computed.size() * transform_scale;
    if node_size.x <= 0.0 || node_size.y <= 0.0 {
        return None;
    }
    let total_phys_scale = if node_computed.inverse_scale_factor > MIN_SCALE_FACTOR {
        transform_scale / node_computed.inverse_scale_factor
    } else {
        total_ui_scale * transform_scale
    };
    let edge_inset = (COLLAPSED_HEADER_EDGE_INSET_PX * total_phys_scale)
        .min(node_size.x * COLLAPSED_MAX_INSET_FRAC);
    let physical_x = if port.is_input {
        node_center.x - node_size.x * 0.5 + edge_inset
    } else {
        node_center.x + node_size.x * 0.5 - edge_inset
    };
    let node_top_y = node_center.y - node_size.y * 0.5;
    let physical_y =
        node_top_y + (node_size.y * 0.5).min(COLLAPSED_HEADER_CENTER_Y_PX * total_phys_scale);
    let window_logical_pos = (Vec2::new(physical_x, physical_y) - physical_offset) / dpi;
    match camera.viewport_to_world_2d(camera_gt, window_logical_pos) {
        Ok(world_pos) => Some(world_pos.extend(0.0)),
        Err(err) => {
            debug!("viewport_to_world_2d failed for collapsed node: {err:?}");
            Some(window_logical_pos.extend(0.0))
        }
    }
}

pub fn update_port_visual_map(
    mut port_visual_map: ResMut<PortVisualMap>,
    mut queries: PortVisualMapQueries,
    mut removed_ports: RemovedComponents<Port>,
    mut local_port_map: Local<PortEntityKeyCache>,
    mut stack: Local<Vec<Entity>>,
    mut sync_cache: Local<PortVisualMapSyncCache>,
) {
    let mut removed_any_port = false;
    for removed_entity in removed_ports.read() {
        removed_any_port = true;
        if let Some(key) = local_port_map.0.remove(&removed_entity) {
            let still_in_use = local_port_map.0.values().any(|k| k == &key);
            if !still_in_use {
                port_visual_map.map.remove(&key);
            }
        }
    }
    let uncollapsed_any = queries.removed_collapsed.read().count() > 0;

    let Some((camera, camera_gt, proj_opt)) = queries.camera_query.iter().next() else {
        return;
    };
    let proj_scale = match proj_opt {
        Some(Projection::Orthographic(ortho)) if ortho.scale.is_finite() => ortho.scale,
        _ => 1.0,
    };
    let raw_dpi = queries
        .window_query
        .iter()
        .next()
        .map_or(1.0, Window::scale_factor);
    let dpi = if raw_dpi.is_finite() {
        raw_dpi.max(MIN_SCALE_FACTOR)
    } else {
        1.0
    };
    let raw_ui_scale = queries.ui_scale.as_ref().map_or(1.0, |s| s.0);
    let ui_scale_val = if raw_ui_scale.is_finite() {
        raw_ui_scale.max(MIN_SCALE_FACTOR)
    } else {
        1.0
    };
    let total_ui_scale = dpi * ui_scale_val;
    let physical_offset = camera
        .viewport
        .as_ref()
        .map_or(Vec2::ZERO, |vp| vp.physical_position.as_vec2());

    let camera_or_scale_changed = !sync_cache.initialized
        || !queries.dirty_camera.is_empty()
        || (dpi - sync_cache.last_window_scale).abs() > SCALE_CHANGE_EPS
        || (ui_scale_val - sync_cache.last_ui_scale).abs() > SCALE_CHANGE_EPS
        || (proj_scale - sync_cache.last_proj_scale).abs() > SCALE_CHANGE_EPS
        || (physical_offset - sync_cache.last_physical_offset).length_squared() > SCALE_CHANGE_EPS;

    if !camera_or_scale_changed
        && !removed_any_port
        && !uncollapsed_any
        && queries.dirty_ports.is_empty()
        && queries.dirty_circles.is_empty()
        && queries.dirty_collapsed.is_empty()
    {
        return;
    }

    sync_cache.initialized = true;
    sync_cache.last_window_scale = dpi;
    sync_cache.last_ui_scale = ui_scale_val;
    sync_cache.last_proj_scale = proj_scale;
    sync_cache.last_physical_offset = physical_offset;

    stack.clear();
    for (entity, port, _, ugt, _, children, node_opt) in &queries.port_query {
        if node_opt.is_some_and(|n| n.display == Display::None) {
            if let Some(old_key) = local_port_map.0.remove(&entity) {
                let still_in_use = local_port_map.0.values().any(|k| k == &old_key);
                if !still_in_use {
                    port_visual_map.map.remove(&old_key);
                }
            }
            continue;
        }
        let mut visual_pos = collapsed_node_port_world_pos(
            &queries,
            port,
            camera,
            camera_gt,
            physical_offset,
            dpi,
            total_ui_scale,
        );
        if visual_pos.is_none()
            && let Some(c) = children
        {
            stack.extend_from_slice(c);
        }
        let mut steps = 0usize;
        while let Some(e) = stack.pop() {
            if steps > MAX_PORT_SUBTREE_STEPS {
                break;
            }
            steps += 1;
            if let Ok((_, circle_ugt, _)) = queries.circle_query.get(e) {
                let physical_pos = circle_ugt.as_daffine2().translation.as_vec2() - physical_offset;
                let window_logical_pos = physical_pos / dpi;
                match camera.viewport_to_world_2d(camera_gt, window_logical_pos) {
                    Ok(world_pos) => {
                        visual_pos = Some(world_pos.extend(0.0));
                    }
                    Err(err) => {
                        debug!("viewport_to_world_2d failed: {err:?}");
                        visual_pos = Some(window_logical_pos.extend(0.0));
                    }
                }
                break;
            }
            if let Ok(ch) = queries.children_query.get(e) {
                stack.extend_from_slice(ch);
            }
        }
        stack.clear();

        if visual_pos.is_none() {
            let physical_pos = ugt.as_daffine2().translation.as_vec2() - physical_offset;
            let window_logical_pos = physical_pos / dpi;
            match camera.viewport_to_world_2d(camera_gt, window_logical_pos) {
                Ok(world_pos) => {
                    visual_pos = Some(world_pos.extend(0.0));
                }
                Err(err) => {
                    debug!("viewport_to_world_2d failed for fallback: {err:?}");
                    visual_pos = Some(window_logical_pos.extend(0.0));
                }
            }
        }
        if let Some(pos) = visual_pos {
            let same_entity_key = local_port_map
                .0
                .get(&entity)
                .is_some_and(|old| old.0 == port.node_id && old.1 == port.pin_id);

            if same_entity_key {
                if let Some(&(old_pos, old_is_in)) =
                    port_visual_map.get_port(port.node_id, &port.pin_id)
                {
                    if ((old_pos - pos).length_squared() > POSITION_CHANGE_SQ_EPS
                        || old_is_in != port.is_input)
                        && let Some(entry) =
                            port_visual_map.get_port_mut(port.node_id, &port.pin_id)
                    {
                        *entry = (pos, port.is_input);
                    }
                    continue;
                }
            } else if let Some(old_key) = local_port_map.0.get(&entity) {
                port_visual_map.map.remove(old_key);
            }

            let key = (port.node_id, port.pin_id.clone());
            port_visual_map
                .map
                .insert(key.clone(), (pos, port.is_input));
            local_port_map.0.insert(entity, key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_port_visual_map_zero_alloc_borrow_lookup() {
        let mut pvm = PortVisualMap::default();
        let n1 = NodeId::new();
        let n2 = NodeId::new();
        pvm.map.insert(
            (n1, "audio_out".to_string()),
            (Vec3::new(10.0, 20.0, 0.0), false),
        );
        pvm.map.insert(
            (n2, "cv_in".to_string()),
            (Vec3::new(-5.0, 15.0, 0.0), true),
        );

        assert!(pvm.contains_port(n1, "audio_out"));
        assert!(!pvm.contains_port(n1, "cv_in"));
        assert!(!pvm.contains_port(n2, "audio_out"));
        assert!(pvm.contains_port(n2, "cv_in"));

        assert_eq!(
            pvm.get_port(n1, "audio_out"),
            Some(&(Vec3::new(10.0, 20.0, 0.0), false))
        );
        assert_eq!(pvm.get_port(n1, "missing"), None);

        if let Some(entry) = pvm.get_port_mut(n1, "audio_out") {
            entry.0 = Vec3::new(42.0, 84.0, 0.0);
        }
        assert_eq!(
            pvm.get_port(n1, "audio_out"),
            Some(&(Vec3::new(42.0, 84.0, 0.0), false))
        );
    }

    #[test]
    fn test_collapsed_port_offset_scales_with_dpi_and_ui_scale() {
        let mut app = App::new();
        app.init_resource::<PortVisualMap>();
        app.insert_resource(UiScale(0.5));
        app.add_systems(Update, update_port_visual_map);

        app.world_mut()
            .spawn((Camera::default(), GlobalTransform::default(), CableCamera));
        app.world_mut().spawn((
            Window {
                resolution: bevy::window::WindowResolution::new(1280, 720)
                    .with_scale_factor_override(2.0),
                ..default()
            },
            PrimaryWindow,
        ));

        let node_id = NodeId::new();
        // Physical box at dpi=2.0, ui_scale=0.5 => total_ui_scale=1.0:
        // logical 200x40 header => physical 200x40 centered at (300, 120) -> top-left (200, 100).
        app.world_mut().spawn((
            node_id,
            NodeCollapsed,
            UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
                300.0, 120.0,
            ))),
            ComputedNode {
                size: Vec2::new(200.0, 40.0),
                ..default()
            },
        ));
        app.world_mut().spawn((
            Port {
                node_id,
                pin_id: "in".to_string(),
                data_type: crate::audio::graph::DataType::Audio,
                is_input: true,
            },
            GlobalTransform::default(),
            UiGlobalTransform::default(),
            ComputedNode::default(),
        ));

        app.update();

        let pvm = app.world().resource::<PortVisualMap>();
        let (pos, is_input) = *pvm.get_port(node_id, "in").expect("collapsed input port");
        assert!(is_input);
        assert!(
            (pos.x - 103.0).abs() < 1e-3 && (pos.y - 57.0).abs() < 1e-3,
            "Collapsed port must scale inset/center by dpi*ui_scale: expected (103, 57), got {pos:?}"
        );
    }
}
