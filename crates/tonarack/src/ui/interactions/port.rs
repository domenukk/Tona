use bevy::{prelude::*, ui::ComputedNode};
use vut::Interaction;

use crate::{
    audio::graph::{DataType, NodeId},
    ui::{
        editor::GraphEditorWorld,
        interaction::GraphInteractions,
        interactions::node::{is_ui_button_blocking_graph_click, topmost_hovered_entity},
        widgets::{
            cables_3d::PortVisualMap,
            node::{NodeCollapsed, NodeViewport},
            ports::Port,
        },
    },
};

type CollapsedNodeQuery<'w, 's> =
    Query<'w, 's, &'static NodeId, (With<NodeViewport>, With<NodeCollapsed>)>;

type PortQueryItem<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Interaction,
        &'static Port,
        &'static GlobalTransform,
        Option<&'static bevy::ui::UiGlobalTransform>,
        Option<&'static Node>,
        Option<&'static ComputedNode>,
    ),
    (Without<NodeViewport>, Without<GraphEditorWorld>),
>;

/// Baseline screen-space snap radius (logical px at `1.0x` zoom) for clicking/tapping a port circle.
const PORT_CLICK_SNAP_THRESHOLD: f32 = 24.0;
const MIN_PORT_CLICK_SNAP_PX: f32 = 16.0;
const MAX_PORT_CLICK_SNAP_PX: f32 = 38.0;

/// Baseline screen-space snap radius (logical px at `1.0x` zoom) while dragging or two-tap patching a wire.
const PORT_SNAP_THRESHOLD: f32 = 42.0;
const MIN_PORT_HOVER_SNAP_PX: f32 = 26.0;
const MAX_PORT_HOVER_SNAP_PX: f32 = 62.0;
const SNAP_ZOOM_MIN: f32 = 0.25;
const SNAP_ZOOM_MAX: f32 = 2.5;

fn scaled_click_snap_radius(zoom_level: f32) -> f32 {
    let z = zoom_level.clamp(SNAP_ZOOM_MIN, SNAP_ZOOM_MAX).sqrt();
    (PORT_CLICK_SNAP_THRESHOLD * z).clamp(MIN_PORT_CLICK_SNAP_PX, MAX_PORT_CLICK_SNAP_PX)
}

fn scaled_hover_snap_radius(zoom_level: f32) -> f32 {
    let z = zoom_level.clamp(SNAP_ZOOM_MIN, SNAP_ZOOM_MAX).sqrt();
    (PORT_SNAP_THRESHOLD * z).clamp(MIN_PORT_HOVER_SNAP_PX, MAX_PORT_HOVER_SNAP_PX)
}

/// Resolves the screen-space (logical window px) and world-space coordinates of a `Port`.
///
/// Prefers `PortVisualMap` (which tracks the exact `PortCircle` center in `CableCamera` world space),
/// then falls back to `UiGlobalTransform` (Bevy 0.19 UI physical pixel transform), and finally
/// `GlobalTransform` (used by minimal headless unit tests without `UiPlugin`).
fn resolve_port_screen_and_world(
    port: &Port,
    gt: &GlobalTransform,
    ugt_opt: Option<&bevy::ui::UiGlobalTransform>,
    camera: &Camera,
    camera_gt: &GlobalTransform,
    scale_factor: f32,
    port_visual_map: Option<&PortVisualMap>,
) -> Option<(Vec2, Vec2)> {
    if let Some(pvm) = port_visual_map
        && let Some((visual_world, _)) = pvm.get_port(port.node_id, &port.pin_id)
        && visual_world.truncate().length_squared() > 0.0
        && let Ok(screen_pos) = camera.world_to_viewport(camera_gt, *visual_world)
    {
        return Some((screen_pos, visual_world.truncate()));
    }

    if let Some(ugt) = ugt_opt {
        let phys = ugt.as_daffine2().translation.as_vec2();
        if phys.length_squared() > 0.0 {
            let physical_offset = camera
                .viewport
                .as_ref()
                .map_or(Vec2::ZERO, |vp| vp.physical_position.as_vec2());
            let screen_pos = (phys - physical_offset) / scale_factor.max(0.001);
            let world_pos = camera
                .viewport_to_world_2d(camera_gt, screen_pos)
                .unwrap_or_else(|err| {
                    bevy::log::debug!("viewport_to_world_2d fallback ({err})");
                    gt.translation().truncate()
                });
            return Some((screen_pos, world_pos));
        }
    }

    let screen_pos = match camera.world_to_viewport(camera_gt, gt.translation()) {
        Ok(pos) => pos,
        Err(err) => {
            bevy::log::debug!("world_to_viewport failed for port ({err})");
            return None;
        }
    };
    Some((screen_pos, gt.translation().truncate()))
}

fn is_node_collapsed(collapsed_nodes: &CollapsedNodeQuery, node_id: NodeId) -> bool {
    collapsed_nodes.iter().any(|&id| id == node_id)
}

/// Returns `true` when `bevy_picking`'s topmost hit is an interactive non-port UI
/// element (e.g. `NodeHeader`, `CollapseToggle`, a widget inside `NodeContent`, or a
/// HUD control), so the forgiving port proximity snap fallback must not steal its click.
#[must_use]
fn is_topmost_blocking_port_snap(params: &GraphInteractions) -> bool {
    let Some(topmost) = topmost_hovered_entity(params) else {
        return false;
    };
    if params.node_query.contains(topmost) || params.canvas_query.contains(topmost) {
        return false;
    }
    let mut cursor = Some(topmost);
    while let Some(entity) = cursor {
        if params.port_query.contains(entity) {
            return false;
        }
        if params.node_query.contains(entity) {
            return true;
        }
        match params.parent_query.get(entity) {
            Ok(child_of) => cursor = Some(child_of.0),
            Err(err) => {
                bevy::log::trace!("Reached UI root while checking port snap ancestor: {err}");
                break;
            }
        }
    }
    true
}

/// Checks for clicks on ports.
#[must_use]
pub fn check_port_interactions(
    params: &GraphInteractions,
) -> Option<(NodeId, String, Entity, Vec2)> {
    if is_ui_button_blocking_graph_click(params) {
        return None;
    }

    let mut best_match: Option<(NodeId, String, Entity, Vec2)> = None;
    let mut min_dist = f32::MAX;

    let cursor_screen_pos = params.state.cursor_pos;
    let (camera, camera_gt, _, _) = params.camera_query.iter().next()?;
    let scale_factor = params
        .window_query
        .iter()
        .next()
        .map_or(1.0, Window::scale_factor);
    let port_visual_map = params.port_visual_map.as_deref();

    for (entity, interaction, port, gt, ugt_opt, node_opt, _) in params.port_query.iter() {
        if *interaction == Interaction::Pressed {
            if is_node_collapsed(&params.collapsed_node_query, port.node_id) {
                continue;
            }
            let (port_screen_pos, port_world_pos) = resolve_port_screen_and_world(
                port,
                gt,
                ugt_opt,
                camera,
                camera_gt,
                scale_factor,
                port_visual_map,
            )
            .unwrap_or_else(|| (cursor_screen_pos, gt.translation().truncate()));

            let dist = port_screen_pos.distance(cursor_screen_pos);
            debug!(
                "Port Pressed: {:?} (Node: {:?}). ScreenDist: {}",
                port.pin_id, port.node_id, dist
            );

            if node_opt.is_some_and(|n| n.display == Display::None) && best_match.is_some() {
                continue;
            }

            if dist < min_dist {
                min_dist = dist;
                best_match = Some((port.node_id, port.pin_id.clone(), entity, port_world_pos));
            }
        }
    }

    // Fallback: if the user clicked directly on a visible port circle or 3D cable plug cap
    // within PORT_CLICK_SNAP_THRESHOLD, match that port even if Bevy UI focus has not yet
    // transitioned the parent flex row to Interaction::Pressed on this frame.
    // Never steal clicks whose topmost hit is a header, button, or body widget, and never
    // match ports hidden inside a collapsed node's `Display::None` body.
    if best_match.is_none() && !is_topmost_blocking_port_snap(params) {
        let mut snap_dist = scaled_click_snap_radius(params.state.zoom_level);
        for (entity, _, port, gt, ugt_opt, node_opt, computed_opt) in params.port_query.iter() {
            if node_opt.is_some_and(|n| n.display == Display::None)
                || is_node_collapsed(&params.collapsed_node_query, port.node_id)
            {
                continue;
            }
            let has_ui_layout = computed_opt.is_some_and(|c| c.size().length_squared() > 0.0)
                && ugt_opt.is_some_and(|u| u.as_daffine2().translation.length_squared() > 0.0);
            let has_visual_entry =
                port_visual_map.is_some_and(|pvm| pvm.contains_port(port.node_id, &port.pin_id));
            if !has_ui_layout && !has_visual_entry {
                continue;
            }
            if let Some((port_screen_pos, port_world_pos)) = resolve_port_screen_and_world(
                port,
                gt,
                ugt_opt,
                camera,
                camera_gt,
                scale_factor,
                port_visual_map,
            ) {
                let dist = port_screen_pos.distance(cursor_screen_pos);
                if dist < snap_dist {
                    snap_dist = dist;
                    min_dist = dist;
                    best_match = Some((port.node_id, port.pin_id.clone(), entity, port_world_pos));
                }
            }
        }
    }

    if let Some((_, ref pin, _, _)) = best_match {
        debug!("Selected Closest Port: {:?} (Dist: {})", pin, min_dist);
    }

    best_match
}

/// Updates the `hovered_port` state based on cursor proximity and type compatibility.
pub fn update_hovered_port(params: &mut GraphInteractions, source_node: &NodeId, source_pin: &str) {
    let Some((camera, camera_gt, _, _)) = params.camera_query.iter().next() else {
        warn!("update_hovered_port: No camera found!");
        return;
    };
    let scale_factor = params
        .window_query
        .iter()
        .next()
        .map_or(1.0, Window::scale_factor);
    let port_visual_map = params.port_visual_map.as_deref();

    let (source_type, source_is_input) =
        find_source_port_info(&params.port_query, source_node, source_pin);

    let new_hover = find_nearest_compatible_port(
        &params.port_query,
        &params.collapsed_node_query,
        PortSearchContext {
            camera,
            camera_gt,
            scale_factor,
            snap_threshold: scaled_hover_snap_radius(params.state.zoom_level),
            port_visual_map,
            cursor_screen_pos: params.state.cursor_pos,
            source_node,
            source_type,
            source_is_input,
        },
    );

    if let Some((_, ref pin, _)) = new_hover {
        debug!("Hovering Port: {:?}", pin);
    }

    let next_hover = new_hover.map(|(node_id, pin_id, _)| (node_id, pin_id));
    if params.state.hovered_port != next_hover {
        params.state.hovered_port = next_hover;
    }
}

fn find_source_port_info(
    port_query: &PortQueryItem,
    source_node: &NodeId,
    source_pin: &str,
) -> (DataType, bool) {
    for (_, _, port, ..) in port_query.iter() {
        if port.node_id == *source_node && port.pin_id == *source_pin {
            return (port.data_type, port.is_input);
        }
    }
    (DataType::Any, false)
}

/// Search context for finding the nearest compatible port.
struct PortSearchContext<'a> {
    camera: &'a Camera,
    camera_gt: &'a GlobalTransform,
    scale_factor: f32,
    snap_threshold: f32,
    port_visual_map: Option<&'a PortVisualMap>,
    cursor_screen_pos: Vec2,
    source_node: &'a NodeId,
    source_type: DataType,
    source_is_input: bool,
}

fn find_nearest_compatible_port(
    port_query: &PortQueryItem,
    collapsed_nodes: &CollapsedNodeQuery,
    ctx: PortSearchContext<'_>,
) -> Option<(NodeId, String, Entity)> {
    let PortSearchContext {
        camera,
        camera_gt,
        scale_factor,
        snap_threshold,
        port_visual_map,
        cursor_screen_pos,
        source_node,
        source_type,
        source_is_input,
    } = ctx;
    let mut min_dist = snap_threshold;
    let mut new_hover: Option<(NodeId, String, Entity)> = None;

    for (entity, interaction, port, gt, ugt_opt, node_opt, _) in port_query.iter() {
        if port.node_id == *source_node {
            continue;
        }
        if port.is_input == source_is_input {
            continue;
        }
        if node_opt.is_some_and(|n| n.display == Display::None)
            || is_node_collapsed(collapsed_nodes, port.node_id)
        {
            continue;
        }

        let (out_type, in_type) = if source_is_input {
            (port.data_type, source_type)
        } else {
            (source_type, port.data_type)
        };

        if !out_type.is_compatible_with(&in_type) {
            continue;
        }

        if *interaction == Interaction::Hovered || *interaction == Interaction::Pressed {
            new_hover = Some((port.node_id, port.pin_id.clone(), entity));
            min_dist = 0.0;
            continue;
        }

        let Some((port_screen_pos, _)) = resolve_port_screen_and_world(
            port,
            gt,
            ugt_opt,
            camera,
            camera_gt,
            scale_factor,
            port_visual_map,
        ) else {
            continue;
        };

        let mut dist = port_screen_pos.distance(cursor_screen_pos);
        if gt.translation().truncate().length_squared() > 0.0
            && let Ok(gt_screen_pos) = camera.world_to_viewport(camera_gt, gt.translation())
        {
            dist = dist.min(gt_screen_pos.distance(cursor_screen_pos));
        }
        if dist < min_dist {
            min_dist = dist;
            new_hover = Some((port.node_id, port.pin_id.clone(), entity));
        }
    }

    new_hover
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Resource, Default)]
    struct SnapResult(Option<(NodeId, String, Entity)>);

    fn run_find_snap(
        source_node: NodeId,
        source_type: DataType,
        source_is_input: bool,
        candidate_node: NodeId,
        candidate_type: DataType,
        candidate_is_input: bool,
    ) -> Option<(NodeId, String, Entity)> {
        let mut app = App::new();
        app.init_resource::<SnapResult>();
        app.world_mut().spawn((
            Interaction::Hovered,
            Port {
                node_id: candidate_node,
                pin_id: "target_pin".to_string(),
                data_type: candidate_type,
                is_input: candidate_is_input,
            },
            GlobalTransform::default(),
        ));
        app.add_systems(
            Update,
            move |port_query: PortQueryItem,
                  collapsed_nodes: CollapsedNodeQuery,
                  mut out: ResMut<SnapResult>| {
                let camera = Camera::default();
                let camera_gt = GlobalTransform::default();
                out.0 = find_nearest_compatible_port(
                    &port_query,
                    &collapsed_nodes,
                    PortSearchContext {
                        camera: &camera,
                        camera_gt: &camera_gt,
                        scale_factor: 1.0,
                        snap_threshold: scaled_hover_snap_radius(1.0),
                        port_visual_map: None,
                        cursor_screen_pos: Vec2::ZERO,
                        source_node: &source_node,
                        source_type,
                        source_is_input,
                    },
                );
            },
        );
        app.update();
        app.world().resource::<SnapResult>().0.clone()
    }

    #[test]
    fn test_find_nearest_compatible_port_rejects_same_node_self_loop() {
        let node = NodeId::new();
        let snap = run_find_snap(node, DataType::Audio, false, node, DataType::Audio, true);
        assert!(
            snap.is_none(),
            "Port snap must reject input/output ports belonging to the same node"
        );
    }

    #[test]
    fn test_find_nearest_compatible_port_uses_ssot_data_type_compatibility() {
        let src = NodeId::new();
        let dst = NodeId::new();

        // AudioEngine SSOT rejects Midi -> Control (legacy duplicate falsely allowed it).
        assert!(
            run_find_snap(src, DataType::Midi, false, dst, DataType::Control, true).is_none(),
            "Midi output must NOT snap to Control input"
        );

        // AudioEngine SSOT allows Control -> Audio and Automation -> Control.
        let ctrl_to_audio =
            run_find_snap(src, DataType::Control, false, dst, DataType::Audio, true);
        assert!(
            ctrl_to_audio.is_some_and(|(id, pin, _)| id == dst && pin == "target_pin"),
            "Control output must snap to Audio input per DataType::is_compatible_with"
        );
        let auto_to_ctrl = run_find_snap(
            src,
            DataType::Automation,
            false,
            dst,
            DataType::Control,
            true,
        );
        assert!(
            auto_to_ctrl.is_some_and(|(id, pin, _)| id == dst && pin == "target_pin"),
            "Automation output must snap to Control input per DataType::is_compatible_with"
        );
    }
}
