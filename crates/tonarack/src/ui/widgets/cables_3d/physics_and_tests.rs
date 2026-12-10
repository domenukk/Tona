use std::collections::HashMap;

use bevy::prelude::*;

use super::{
    CABLE_PLAY_VIBRATION_AMP, Cable3d, CableSystemParams, fill_cable_segments_with_weight,
};
use crate::{audio::graph::NodeId, ui::theme::Theme};

/// Velocity threshold below which a cable segment is considered at rest.
const CABLE_SETTLE_VELOCITY_SQ: f32 = 1e-5;
/// Position threshold for anchor movement detection.
const CABLE_ANCHOR_MOVE_THRESHOLD_SQ: f32 = 0.04;
/// Minimum anchor movement squared to apply smooth drag carry.
const CABLE_MICRO_MOVE_SQ: f32 = 1e-6;
/// Drag-cable cursor movement threshold squared triggering clean catenary re-seeding.
const DRAG_CABLE_MOVE_SQ: f32 = 1e-4;
/// Large teleport threshold squared (`420 px`) above which cables re-seed directly without whip.
const CABLE_TELEPORT_RESEED_SQ: f32 = 420.0 * 420.0;
/// Scale change epsilon detecting camera or `GraphEditorWorld` zoom changes.
const ZOOM_SCALE_CHANGE_EPS: f32 = 1e-4;
/// Fraction of endpoint displacement carried directly by interior cable joints during node drags.
const DRAG_SEGMENT_CARRY: f32 = 0.72;
/// Slightly higher fraction applied to `previous_segments` imparting gentle catenary swing lag.
const DRAG_PREV_SEGMENT_CARRY: f32 = 0.86;
/// Minimum sanitized `Cable3d::rms_level` required to excite playback micro-resonance.
const CABLE_ACTIVE_RMS_THRESHOLD: f32 = 1e-3;
/// Maximum clamped per-step Verlet segment velocity (in world px).
pub(super) const MAX_VERLET_STEP_VELOCITY: f32 = 80.0;
/// Angular frequency (`rad/s`) of subtle audio-reactive cable micro-resonance.
const CABLE_RESONANCE_FREQ_RAD: f32 = 4.0;
/// Slack base multiplier for catenary segment length.
const SLACK_RATIO_BASE: f32 = 1.05;
/// Additional short-cable slack boost factor.
const SLACK_RATIO_SHORT_BOOST: f32 = 0.15;
/// Characteristic cable distance (in px) for short-cable slack tapering.
const SLACK_RATIO_REF_DIST: f32 = 150.0;
/// Minimum inter-segment distance preventing division by zero in constraint solving.
const MIN_CONSTRAINT_SEG_DIST: f32 = 1e-4;
/// Compression stiffness multiplier allowing natural rope slack.
const COMPRESSION_STIFFNESS_SCALE: f32 = 0.2;
/// Number of Laplacian curvature smoothing passes per constraint step.
const CURVATURE_SMOOTH_PASSES: usize = 2;
/// Blend factor for Laplacian curvature smoothing.
const CURVATURE_SMOOTH_BLEND: f32 = 0.18;

/// Cached anchor positions, viewport zoom state, and reusable relaxation buffer.
#[derive(Default, Debug)]
pub struct CablePhysicsCache {
    prev_anchors: HashMap<Entity, (Vec3, Vec3)>,
    prev_zoom_sig: Option<(f32, f32)>,
    prev_world_translation: Option<Vec2>,
    relaxation_scratch: Vec<Vec3>,
}

/// Fixed physics substep (`60 Hz`) for deterministic Verlet cable simulation.
pub(super) const CABLE_PHYSICS_TIMESTEP: f32 = 1.0 / 60.0;
/// Maximum clamped frame delta-time / accumulator preventing spiral of death on slow frames.
const CABLE_MAX_ACCUMULATOR: f32 = 0.1;
/// Overdamped velocity retention factor for smooth non-bouncy cable swing.
pub(super) const CABLE_VELOCITY_DAMPING: f32 = 0.65;
/// Base downward gravity for catenary droop.
pub(super) const CABLE_GRAVITY_BASE: f32 = -900.0;

/// Snapping capture radius threshold in logical screen coordinates (`35.0 px`).
const PORT_SNAP_RADIUS_PX: f32 = 35.0;
/// Visual feedback glow for valid magnetic target port match.
pub const WIRE_SNAP_VALID: Color = Color::srgb(0.18, 0.98, 0.48);
/// Visual warning color for incompatible magnetic target port.
pub const WIRE_SNAP_INVALID: Color = Color::srgb(1.0, 0.22, 0.22);

#[derive(Debug, Clone, Copy)]
struct PortSnapResult {
    pub snapped_world_pos: Vec3,
    pub is_valid: bool,
}

#[inline]
const fn sanitize_rms(rms: f32) -> f32 {
    if rms.is_finite() {
        rms.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn check_port_data_type_overlap(
    params: &CableSystemParams,
    src_node: NodeId,
    src_pin: &str,
    src_is_input: bool,
    cand_node: NodeId,
    cand_pin: &str,
    cand_is_input: bool,
) -> bool {
    if src_is_input == cand_is_input {
        return false;
    }
    let (out_node, out_pin, in_node, in_pin) = if src_is_input {
        (cand_node, cand_pin, src_node, src_pin)
    } else {
        (src_node, src_pin, cand_node, cand_pin)
    };
    let find_def = |nid: NodeId| params.node_query.iter().find(|(id, _, _)| **id == nid);
    if let (Some((_, _, out_def)), Some((_, _, in_def))) = (find_def(out_node), find_def(in_node))
        && let (Some(op), Some(ip)) = (
            out_def.outputs.iter().find(|p| p.name == out_pin),
            in_def.inputs.iter().find(|p| p.name == in_pin),
        )
    {
        return matches!(
            crate::ui::interaction::connection_rules::validate_directed_port_types(
                out_node,
                out_pin,
                &op.data_types,
                in_node,
                in_pin,
                &ip.data_types,
            ),
            Ok(())
        );
    }
    let find_dt = |nid: NodeId, pin: &str| {
        params
            .port_query
            .iter()
            .find_map(|(_, p, _)| (p.node_id == nid && p.pin_id == pin).then_some(p.data_type))
    };
    if let (Some(odt), Some(idt)) = (find_dt(out_node, out_pin), find_dt(in_node, in_pin)) {
        return matches!(
            crate::ui::interaction::connection_rules::validate_directed_port_types(
                out_node,
                out_pin,
                &[odt],
                in_node,
                in_pin,
                &[idt],
            ),
            Ok(())
        );
    }
    false
}

fn resolve_snapped_port_target(
    params: &CableSystemParams,
    source_node: Option<NodeId>,
    source_pin: Option<&String>,
    cursor_pos: Vec2,
    camera: &Camera,
    camera_gt: &GlobalTransform,
) -> Option<PortSnapResult> {
    let (src_node, src_pin) = (source_node?, source_pin?);
    let src_is_input = params
        .port_map_res
        .get_port(src_node, src_pin)
        .map(|(_, is_in)| *is_in)
        .or_else(|| {
            params.port_query.iter().find_map(|(_, p, _)| {
                (p.node_id == src_node && p.pin_id == *src_pin).then_some(p.is_input)
            })
        })
        .is_some_and(|is_in| is_in);

    let mut best_snap: Option<(f32, Vec3, bool)> = None;
    for ((cand_node, cand_pin), (cand_world_pos, cand_is_input)) in &params.port_map_res.map {
        if *cand_node == src_node && cand_pin == src_pin {
            continue;
        }
        let Ok(screen_pos) = camera.world_to_viewport(camera_gt, *cand_world_pos) else {
            continue;
        };
        let dist_px = (screen_pos - cursor_pos).length();
        if dist_px <= PORT_SNAP_RADIUS_PX && best_snap.is_none_or(|(best_d, _, _)| dist_px < best_d)
        {
            let is_valid = (*cand_is_input != src_is_input)
                && check_port_data_type_overlap(
                    params,
                    src_node,
                    src_pin,
                    src_is_input,
                    *cand_node,
                    cand_pin,
                    *cand_is_input,
                );
            best_snap = Some((dist_px, *cand_world_pos, is_valid));
        }
    }
    best_snap.map(|(_, pos, is_valid)| PortSnapResult {
        snapped_world_pos: pos,
        is_valid,
    })
}

fn reseed_cable_in_place(
    cable: &mut Cable3d,
    p0: Vec3,
    p1: Vec3,
    relaxation_scratch: &mut Vec<Vec3>,
) {
    let Cable3d {
        segments,
        previous_segments,
        length,
        weight,
        ..
    } = cable;
    fill_cable_segments_with_weight(p0, p1, *weight, segments, relaxation_scratch);
    previous_segments.clear();
    previous_segments.extend_from_slice(segments);
    *length = p0.distance(p1);
}

fn apply_anchor_delta(
    cable: &mut Cable3d,
    (p0, p1): (Vec3, Vec3),
    (prev_p0, prev_p1): (Vec3, Vec3),
    (zoom_changed, canvas_panned, user_dragging_node): (bool, bool, bool),
    relaxation_scratch: &mut Vec<Vec3>,
) -> (bool, bool) {
    let dp0 = p0 - prev_p0;
    let dp1 = p1 - prev_p1;
    let dp0_sq = dp0.length_squared();
    let dp1_sq = dp1.length_squared();
    if dp0_sq <= CABLE_MICRO_MOVE_SQ && dp1_sq <= CABLE_MICRO_MOVE_SQ {
        return (false, false);
    }

    let is_drag_move =
        cable.is_drag && (dp0_sq > DRAG_CABLE_MOVE_SQ || dp1_sq > DRAG_CABLE_MOVE_SQ);
    let is_teleport = dp0_sq > CABLE_TELEPORT_RESEED_SQ || dp1_sq > CABLE_TELEPORT_RESEED_SQ;
    let is_rigid_pan = !user_dragging_node && !cable.is_drag && canvas_panned && !zoom_changed;

    if is_drag_move || zoom_changed || is_teleport {
        reseed_cable_in_place(cable, p0, p1, relaxation_scratch);
        (false, true)
    } else if is_rigid_pan {
        let last = cable.segments.len() - 1;
        let inv_last = 1.0 / (last as f32);
        cable.segments[0] = p0;
        cable.previous_segments[0] = p0;
        for i in 1..last {
            let t = (i as f32) * inv_last;
            let shift = (1.0 - t) * dp0 + t * dp1;
            cable.segments[i] += shift;
            cable.previous_segments[i] += shift;
        }
        cable.segments[last] = p1;
        cable.previous_segments[last] = p1;
        cable.length = p0.distance(p1);
        (false, true)
    } else {
        let last = cable.segments.len() - 1;
        let inv_last = 1.0 / (last as f32);
        cable.segments[0] = p0;
        cable.previous_segments[0] = p0;
        for i in 1..last {
            let t = (i as f32) * inv_last;
            let dp = (1.0 - t) * dp0 + t * dp1;
            cable.segments[i] += dp * DRAG_SEGMENT_CARRY;
            cable.previous_segments[i] += dp * DRAG_PREV_SEGMENT_CARRY;
        }
        cable.segments[last] = p1;
        cable.previous_segments[last] = p1;
        cable.length = p0.distance(p1);
        (true, false)
    }
}

fn resolve_cable_target_endpoint(
    cable: &Cable3d,
    params: &CableSystemParams,
    camera: &Camera,
    camera_gt: &GlobalTransform,
) -> (Option<Vec3>, Option<Color>) {
    let Some(target_screen) = cable.mouse_target else {
        return (
            get_anchor_pos_direct(params, cable.target_node, cable.target_pin.as_ref(), false),
            None,
        );
    };
    if let Some(snap) = resolve_snapped_port_target(
        params,
        cable.source_node,
        cable.source_pin.as_ref(),
        target_screen,
        camera,
        camera_gt,
    ) {
        if snap.is_valid {
            (Some(snap.snapped_world_pos), Some(WIRE_SNAP_VALID))
        } else {
            // Keep the rejected cable tip at the pointer instead of magnetically seating it inside
            // an incompatible socket, while coloring it `WIRE_SNAP_INVALID` to signal the rejection.
            let cursor_world = match camera.viewport_to_world_2d(camera_gt, target_screen) {
                Ok(p) => Some(Vec3::new(p.x, p.y, 0.0)),
                Err(err) => {
                    debug!("viewport_to_world_2d failed for {target_screen:?}: {err}");
                    Some(snap.snapped_world_pos)
                }
            };
            (cursor_world, Some(WIRE_SNAP_INVALID))
        }
    } else {
        let pos = match camera.viewport_to_world_2d(camera_gt, target_screen) {
            Ok(p) => Some(Vec3::new(p.x, p.y, 0.0)),
            Err(err) => {
                debug!("viewport_to_world_2d failed for {target_screen:?}: {err}");
                None
            }
        };
        (pos, Some(Theme::WIRE_DRAG))
    }
}
/// Updates world-space Verlet catenary physics for all active 3D cables.
pub fn update_cable_physics_screen_space(
    mut cables: Query<(Entity, &mut Cable3d, &mut Visibility)>,
    mut removed_cables: RemovedComponents<Cable3d>,
    time: Res<Time>,
    params: CableSystemParams,
    mut accumulator: Local<f32>,
    mut cache: Local<CablePhysicsCache>,
) {
    let had_removed_cables = removed_cables.read().count() > 0;
    if had_removed_cables {
        cache
            .prev_anchors
            .retain(|&entity, _| cables.contains(entity));
    }

    let raw_dt = time.delta_secs();
    if !raw_dt.is_finite() || raw_dt <= 0.0 {
        return;
    }
    let safe_dt = raw_dt.min(CABLE_MAX_ACCUMULATOR);
    *accumulator = (*accumulator + safe_dt).min(CABLE_MAX_ACCUMULATOR);

    let Some((camera, camera_gt, camera_proj)) = params.camera_query.iter().next() else {
        return;
    };
    let Some((_, world_ugt)) = params.graph_world_query.iter().next() else {
        return;
    };

    let world_affine = world_ugt.as_daffine2();
    let cam_ortho_scale = match camera_proj {
        Some(Projection::Orthographic(ortho)) if ortho.scale.is_finite() => ortho.scale,
        _ => camera_gt.affine().matrix3.x_axis.length(),
    };
    let cur_zoom_sig = (cam_ortho_scale, world_affine.matrix2.x_axis.length() as f32);
    let world_trans = world_affine.translation.as_vec2();
    let zoom_changed = cache.prev_zoom_sig.is_some_and(|(prev_cam, prev_world)| {
        (prev_cam - cur_zoom_sig.0).abs() > ZOOM_SCALE_CHANGE_EPS
            || (prev_world - cur_zoom_sig.1).abs() > ZOOM_SCALE_CHANGE_EPS
    });
    let canvas_panned = cache
        .prev_world_translation
        .is_some_and(|prev_t| (prev_t - world_trans).length_squared() > CABLE_MICRO_MOVE_SQ);
    cache.prev_zoom_sig = Some(cur_zoom_sig);
    cache.prev_world_translation = Some(world_trans);

    let user_dragging_node = params
        .interaction
        .as_ref()
        .is_some_and(|is| is.dragging_node.is_some());
    let steps = compute_physics_steps(&mut accumulator);
    let is_playing = params.transport.as_ref().is_some_and(|t| t.is_playing);
    let raw_elapsed = time.elapsed_secs();
    let elapsed_base = if raw_elapsed.is_finite() {
        raw_elapsed
    } else {
        0.0
    };

    for (entity, mut cable, mut visibility) in &mut cables {
        let p0_world =
            get_anchor_pos_direct(&params, cable.source_node, cable.source_pin.as_ref(), true);
        let (p1_world, want_color) =
            resolve_cable_target_endpoint(&cable, &params, camera, camera_gt);
        if let Some(color) = want_color
            && cable.color != color
        {
            cable.color = color;
        }
        let (Some(p0), Some(p1)) = (p0_world, p1_world) else {
            if *visibility != Visibility::Hidden {
                *visibility = Visibility::Hidden;
            }
            continue;
        };
        if !p0.is_finite() || !p1.is_finite() {
            continue;
        }

        let prev_anchors = cache.prev_anchors.get(&entity).copied();
        let needs_seed = *visibility != Visibility::Visible
            || prev_anchors.is_none()
            || cable.segments.len() < 2
            || cable.previous_segments.len() != cable.segments.len();

        let (mut anchors_shifted, freshly_seeded) = if needs_seed {
            if *visibility != Visibility::Visible {
                *visibility = Visibility::Visible;
            }
            reseed_cable_in_place(&mut cable, p0, p1, &mut cache.relaxation_scratch);
            (false, true)
        } else if let Some(prev_pair) = prev_anchors {
            let dp0_sq = (p0 - prev_pair.0).length_squared();
            let dp1_sq = (p1 - prev_pair.1).length_squared();
            if dp0_sq > CABLE_MICRO_MOVE_SQ || dp1_sq > CABLE_MICRO_MOVE_SQ {
                apply_anchor_delta(
                    &mut cable,
                    (p0, p1),
                    prev_pair,
                    (zoom_changed, canvas_panned, user_dragging_node),
                    &mut cache.relaxation_scratch,
                )
            } else {
                (false, false)
            }
        } else {
            (false, false)
        };

        if prev_anchors != Some((p0, p1)) {
            cache.prev_anchors.insert(entity, (p0, p1));
        }
        if freshly_seeded {
            continue;
        }

        let last = cable.segments.len() - 1;
        if cable.segments[0] != p0 || cable.segments[last] != p1 {
            cable.segments[0] = p0;
            cable.segments[last] = p1;
            cable.length = p0.distance(p1);
            anchors_shifted = true;
        }
        if anchors_shifted {
            apply_distance_constraints(&mut cable, p0, p1);
        }
        if !anchors_shifted && is_cable_settled(entity, &cable, &cache, p0, p1, is_playing) {
            continue;
        }

        let start_time = elapsed_base - ((steps.saturating_sub(1)) as f32) * CABLE_PHYSICS_TIMESTEP;
        for step_idx in 0..steps {
            let substep_time = start_time + (step_idx as f32) * CABLE_PHYSICS_TIMESTEP;
            integrate_verlet_physics(&mut cable, substep_time, is_playing, p0, p1);
        }
    }
}

fn compute_physics_steps(accumulator: &mut f32) -> usize {
    let steps_f32 = (*accumulator / CABLE_PHYSICS_TIMESTEP).floor();
    let steps = steps_f32 as usize;
    *accumulator = (*accumulator - steps_f32 * CABLE_PHYSICS_TIMESTEP).max(0.0);
    steps
}

fn is_cable_settled(
    entity: Entity,
    cable: &Cable3d,
    cache: &CablePhysicsCache,
    p0: Vec3,
    p1: Vec3,
    is_playing: bool,
) -> bool {
    if cable.is_drag || cable.segments.len() <= 2 {
        return false;
    }
    let last = cable.segments.len() - 1;
    let anchors_moved = cache
        .prev_anchors
        .get(&entity)
        .is_none_or(|(prev_p0, prev_p1)| {
            (*prev_p0 - p0).length_squared() > CABLE_ANCHOR_MOVE_THRESHOLD_SQ
                || (*prev_p1 - p1).length_squared() > CABLE_ANCHOR_MOVE_THRESHOLD_SQ
        });

    let active_rms_vibration =
        is_playing && sanitize_rms(cable.rms_level) >= CABLE_ACTIVE_RMS_THRESHOLD;

    !anchors_moved
        && !active_rms_vibration
        && (1..last).all(|i| {
            (cable.segments[i] - cable.previous_segments[i]).length_squared()
                < CABLE_SETTLE_VELOCITY_SQ
        })
}

fn integrate_verlet_physics(
    cable: &mut Cable3d,
    substep_time: f32,
    is_playing: bool,
    p0: Vec3,
    p1: Vec3,
) {
    let last = cable.segments.len() - 1;
    let gravity = Vec3::new(0.0, CABLE_GRAVITY_BASE * cable.weight, 0.0);
    let rms = if is_playing {
        sanitize_rms(cable.rms_level)
    } else {
        0.0
    };
    let time_wave = if rms >= CABLE_ACTIVE_RMS_THRESHOLD {
        (substep_time * CABLE_RESONANCE_FREQ_RAD).sin()
            * rms
            * CABLE_PLAY_VIBRATION_AMP
            * cable.weight
    } else {
        0.0
    };
    let inv_last = 1.0 / (last as f32);
    let dt_sq = CABLE_PHYSICS_TIMESTEP * CABLE_PHYSICS_TIMESTEP;

    for i in 1..last {
        let pos = cable.segments[i];
        let prev = cable.previous_segments[i];
        let vel =
            ((pos - prev) * CABLE_VELOCITY_DAMPING).clamp_length_max(MAX_VERLET_STEP_VELOCITY);

        let mut force = gravity;
        if time_wave != 0.0 {
            let u = (i as f32) * inv_last;
            force.y += time_wave * (u * std::f32::consts::PI).sin();
        }

        let new_pos = pos + vel + force * dt_sq;
        cable.previous_segments[i] = pos;
        cable.segments[i] = new_pos;
    }

    apply_distance_constraints(cable, p0, p1);
}

fn apply_distance_constraints(cable: &mut Cable3d, p0: Vec3, p1: Vec3) {
    solve_segment_constraints(
        &mut cable.segments,
        p0,
        p1,
        cable.iterations,
        cable.stiffness,
    );
}

pub(super) fn solve_segment_constraints(
    segments: &mut [Vec3],
    p0: Vec3,
    p1: Vec3,
    iterations: usize,
    stiffness: f32,
) {
    let last = segments.len() - 1;
    let dist = p0.distance(p1);
    let slack_ratio = SLACK_RATIO_BASE
        + SLACK_RATIO_SHORT_BOOST * (SLACK_RATIO_REF_DIST / (dist + SLACK_RATIO_REF_DIST));
    let seg_len = (dist * slack_ratio) / (last as f32);

    for _ in 0..iterations {
        for i in 0..last {
            let (a, b) = (segments[i], segments[i + 1]);
            let d = a.distance(b);
            if d > MIN_CONSTRAINT_SEG_DIST {
                let k = if d >= seg_len {
                    stiffness
                } else {
                    stiffness * COMPRESSION_STIFFNESS_SCALE
                };
                let offset = (b - a) * (((d - seg_len) / d) * 0.5 * k);
                if i > 0 {
                    segments[i] += offset;
                }
                if i + 1 < last {
                    segments[i + 1] -= offset;
                }
            }
        }
    }

    for _ in 0..CURVATURE_SMOOTH_PASSES {
        for i in 1..last {
            let mid = (segments[i - 1] + segments[i + 1]) * 0.5;
            segments[i] = segments[i].lerp(mid, CURVATURE_SMOOTH_BLEND);
        }
    }
    segments[0] = p0;
    segments[last] = p1;
}

pub(super) fn get_anchor_pos_direct(
    params: &CableSystemParams,
    node: Option<NodeId>,
    pin: Option<&String>,
    is_source: bool,
) -> Option<Vec3> {
    let (cable_camera, cable_camera_gt, _) = params.camera_query.iter().next()?;
    let world_transform = params.graph_world_query.iter().next().map(|w| w.1);
    let scale_factor = params
        .window_query
        .iter()
        .next()
        .map_or(1.0, bevy::prelude::Window::scale_factor);
    let state = params.state.as_ref();
    let node_query = &params.node_query;

    if let (Some(n), Some(p)) = (node, pin) {
        if let Some((global_pos, _)) = params.port_map_res.get_port(n, p) {
            return Some(*global_pos);
        }

        let has_ui_port_circle = params.port_query.iter().any(|(_, port, children)| {
            port.node_id == n
                && port.pin_id == *p
                && children.iter().any(|c| params.circle_query.contains(c))
        });
        if has_ui_port_circle && !params.port_map_res.map.is_empty() {
            return None;
        }

        if let Some((_, offsets, _)) = node_query.iter().find(|(id, _, _)| *id == &n) {
            let cluster_data = state.nodes.get(&n.0)?;
            let node_global_pos = Vec3::new(cluster_data.position.x, cluster_data.position.y, 0.0);
            let offset_map = if is_source {
                &offsets.outputs
            } else {
                &offsets.inputs
            };
            if let Some(offset) = offset_map
                .get(p)
                .or_else(|| offsets.inputs.get(p))
                .or_else(|| offsets.outputs.get(p))
            {
                let local_pos = node_global_pos.truncate() + *offset;
                let physical_pos = world_transform.map_or(local_pos, |wt| {
                    wt.as_daffine2()
                        .transform_point2((local_pos * scale_factor).as_dvec2())
                        .as_vec2()
                });
                let physical_offset = cable_camera
                    .viewport
                    .as_ref()
                    .map_or(Vec2::ZERO, |vp| vp.physical_position.as_vec2());
                let window_logical_pos = (physical_pos - physical_offset) / scale_factor;
                match cable_camera.viewport_to_world_2d(cable_camera_gt, window_logical_pos) {
                    Ok(world_pos) => return Some(world_pos.extend(0.0)),
                    Err(err) => {
                        debug!("viewport_to_world_2d failed for {window_logical_pos:?}: {err}");
                        return Some(window_logical_pos.extend(0.0));
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::widgets::cables_3d::{
        CABLE_SEGMENT_COUNT, CABLE_WEIGHT_CONTROL, evaluate_cubic_bezier,
        init_cable_segments_with_weight,
    };

    #[test]
    fn test_init_cable_segments_produces_correct_count_and_reuses_capacity() {
        let (p0, p1) = (Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0));
        let segments = init_cable_segments_with_weight(p0, p1, CABLE_WEIGHT_CONTROL);
        assert_eq!(segments.len(), CABLE_SEGMENT_COUNT);
        assert_eq!(segments[0], p0);
        assert_eq!(segments[CABLE_SEGMENT_COUNT - 1], p1);
        let mut cable = Cable3d {
            segments: segments.clone(),
            previous_segments: segments.clone(),
            weight: CABLE_WEIGHT_CONTROL,
            ..default()
        };
        integrate_verlet_physics(&mut cable, 0.0, false, p0, p1);
        for (a, b) in segments.iter().zip(cable.segments.iter()) {
            assert!((*a - *b).length() < 0.25);
        }

        // Verify in-place re-seed does not grow Vec capacity.
        let mut scratch = vec![Vec3::ZERO; CABLE_SEGMENT_COUNT];
        let cap_before = cable.segments.capacity();
        reseed_cable_in_place(&mut cable, p0, Vec3::new(220.0, -40.0, 0.0), &mut scratch);
        assert_eq!(cable.segments.capacity(), cap_before);
    }

    #[test]
    fn test_silent_playing_cable_stays_settled() {
        let (p0, p1) = (Vec3::ZERO, Vec3::new(150.0, 0.0, 0.0));
        let segs = init_cable_segments_with_weight(p0, p1, CABLE_WEIGHT_CONTROL);
        let cable = Cable3d {
            segments: segs.clone(),
            previous_segments: segs,
            rms_level: 0.0,
            ..default()
        };
        let entity = Entity::from_bits(1);
        let mut cache = CablePhysicsCache::default();
        cache.prev_anchors.insert(entity, (p0, p1));
        assert!(is_cable_settled(entity, &cable, &cache, p0, p1, true));
        assert!(is_cable_settled(entity, &cable, &cache, p0, p1, false));
    }

    #[test]
    fn test_cubic_bezier_evaluation_boundary_conditions() {
        let (p0, c1, c2, p1) = (
            Vec3::ZERO,
            Vec3::new(50.0, 20.0, 0.0),
            Vec3::new(80.0, 20.0, 0.0),
            Vec3::new(100.0, 0.0, 0.0),
        );
        assert_eq!(evaluate_cubic_bezier(p0, c1, c2, p1, 0.0), p0);
        assert_eq!(evaluate_cubic_bezier(p0, c1, c2, p1, 1.0), p1);
        assert!(evaluate_cubic_bezier(p0, c1, c2, p1, 0.5).y > 0.0);
    }

    #[test]
    fn test_sync_cable_camera_layer_order_switches_between_background_and_patching() {
        use crate::ui::{
            editor::{CABLE_CAMERA_BACKGROUND_ORDER, CABLE_CAMERA_FOREGROUND_ORDER, CableCamera},
            interaction::{InteractionMode, InteractionState},
            widgets::cables_3d::sync_cable_camera_layer_order,
        };

        let mut app = App::new();
        app.init_resource::<InteractionState>()
            .add_systems(Update, sync_cable_camera_layer_order);

        let cam_entity = app
            .world_mut()
            .spawn((
                CableCamera,
                Camera {
                    order: CABLE_CAMERA_BACKGROUND_ORDER,
                    ..default()
                },
            ))
            .id();

        app.update();
        assert_eq!(
            app.world().get::<Camera>(cam_entity).unwrap().order,
            CABLE_CAMERA_BACKGROUND_ORDER
        );

        let nid = NodeId::new();
        app.world_mut()
            .resource_mut::<InteractionState>()
            .hovered_port = Some((nid, "out".to_string()));
        app.update();
        assert_eq!(
            app.world().get::<Camera>(cam_entity).unwrap().order,
            CABLE_CAMERA_FOREGROUND_ORDER
        );

        {
            let mut is = app.world_mut().resource_mut::<InteractionState>();
            is.hovered_port = None;
            is.mode = InteractionMode::DraggingWire {
                source_node: nid,
                source_pin: "out".to_string(),
                source_entity: cam_entity,
            };
        }
        app.update();
        assert_eq!(
            app.world().get::<Camera>(cam_entity).unwrap().order,
            CABLE_CAMERA_FOREGROUND_ORDER
        );

        app.world_mut().resource_mut::<InteractionState>().mode = InteractionMode::Idle;
        app.update();
        assert_eq!(
            app.world().get::<Camera>(cam_entity).unwrap().order,
            CABLE_CAMERA_BACKGROUND_ORDER
        );
    }

    #[test]
    fn test_settled_cable_does_not_mark_changed_on_idle_frames() {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<crate::core::state::TonaRackState>()
            .init_resource::<super::super::PortVisualMap>()
            .add_systems(Update, update_cable_physics_screen_space);

        app.world_mut().spawn((
            Camera::default(),
            GlobalTransform::default(),
            crate::ui::editor::CableCamera,
        ));
        app.world_mut().spawn((
            crate::ui::editor::GraphEditorWorld,
            bevy::ui::UiGlobalTransform::default(),
        ));

        let n1 = NodeId::new();
        let n2 = NodeId::new();
        let (p0, p1) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(150.0, 0.0, 0.0));
        {
            let mut pvm = app
                .world_mut()
                .resource_mut::<super::super::PortVisualMap>();
            pvm.map.insert((n1, "out".to_string()), (p0, false));
            pvm.map.insert((n2, "in".to_string()), (p1, true));
        }

        let segs = init_cable_segments_with_weight(p0, p1, CABLE_WEIGHT_CONTROL);
        let cable_entity = app
            .world_mut()
            .spawn((
                Cable3d {
                    source_node: Some(n1),
                    source_pin: Some("out".to_string()),
                    target_node: Some(n2),
                    target_pin: Some("in".to_string()),
                    segments: segs.clone(),
                    previous_segments: segs,
                    weight: CABLE_WEIGHT_CONTROL,
                    rms_level: 0.0,
                    ..default()
                },
                Visibility::Visible,
            ))
            .id();

        // Prime initial frame (seeds prev_anchors cache).
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();

        // Next idle frame must NOT trigger DerefMut / Changed<Cable3d>.
        app.world_mut().clear_trackers();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.world_mut().run_schedule(Update);

        assert!(
            !app.world()
                .entity(cable_entity)
                .get_ref::<Cable3d>()
                .unwrap()
                .is_changed(),
            "Settled connected cable must not mark Cable3d as Changed on idle frames"
        );
    }

    #[test]
    fn test_drag_cable_leaves_invalid_target_unseated_and_snaps_self_feedback() {
        use audio_engine::graph::{DataType, NodeDefinition, PortDefinition, PortType};
        use bevy::camera::{ComputedCameraValues, RenderTargetInfo, Viewport};

        use crate::{audio::graph::NodeDefinitionComponent, ui::widgets::node::NodePortLocations};

        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<crate::core::state::TonaRackState>()
            .init_resource::<super::super::PortVisualMap>()
            .add_systems(Update, update_cable_physics_screen_space);

        let projection = bevy::math::proj::orthographic(0.0, 800.0, 0.0, 600.0, 0.0, 1000.0);
        let cam_entity = app
            .world_mut()
            .spawn((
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
                crate::ui::editor::CableCamera,
            ))
            .id();
        app.world_mut().spawn((
            crate::ui::editor::GraphEditorWorld,
            bevy::ui::UiGlobalTransform::default(),
        ));

        let osc_def = || NodeDefinition {
            name: "Oscillator".into(),
            inputs: vec![PortDefinition::new(
                "fm",
                vec![DataType::Audio, DataType::Control],
                PortType::Optional,
                "FM",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Out",
            )],
        };
        let ctrl_def = NodeDefinition {
            name: "CtrlOnly".into(),
            inputs: vec![PortDefinition::new(
                "cv_in",
                vec![DataType::Control],
                PortType::Optional,
                "CV In",
            )],
            outputs: vec![PortDefinition::new(
                "cv_out",
                vec![DataType::Control],
                PortType::Mandatory,
                "CV Out",
            )],
        };

        let osc1 = NodeId::new();
        let osc2 = NodeId::new();
        let ctrl1 = NodeId::new();
        for (nid, def) in [(osc1, osc_def()), (osc2, osc_def()), (ctrl1, ctrl_def)] {
            app.world_mut().spawn((
                nid,
                NodePortLocations::default(),
                NodeDefinitionComponent(def),
            ));
        }

        let osc1_out_pos = Vec3::new(100.0, 300.0, 0.0);
        let osc1_fm_pos = Vec3::new(220.0, 300.0, 0.0);
        let osc2_out_pos = Vec3::new(420.0, 300.0, 0.0);
        let ctrl1_out_pos = Vec3::new(560.0, 300.0, 0.0);
        let ctrl1_in_pos = Vec3::new(660.0, 300.0, 0.0);
        {
            let mut pvm = app
                .world_mut()
                .resource_mut::<super::super::PortVisualMap>();
            pvm.map
                .insert((osc1, "out".to_string()), (osc1_out_pos, false));
            pvm.map
                .insert((osc1, "fm".to_string()), (osc1_fm_pos, true));
            pvm.map
                .insert((osc2, "out".to_string()), (osc2_out_pos, false));
            pvm.map
                .insert((ctrl1, "cv_out".to_string()), (ctrl1_out_pos, false));
            pvm.map
                .insert((ctrl1, "cv_in".to_string()), (ctrl1_in_pos, true));
        }

        let screen_offset = Vec2::new(12.0, 0.0);
        let (fm_screen, osc2_out_screen, ctrl_in_screen, osc2_cursor_world, ctrl_cursor_world) = {
            let cam = app.world().get::<Camera>(cam_entity).unwrap();
            let gt = app.world().get::<GlobalTransform>(cam_entity).unwrap();
            let fm_s = cam.world_to_viewport(gt, osc1_fm_pos).unwrap() + screen_offset;
            let o2_s = cam.world_to_viewport(gt, osc2_out_pos).unwrap() + screen_offset;
            let ci_s = cam.world_to_viewport(gt, ctrl1_in_pos).unwrap() + screen_offset;
            let o2_w = cam.viewport_to_world_2d(gt, o2_s).unwrap();
            let ci_w = cam.viewport_to_world_2d(gt, ci_s).unwrap();
            (
                fm_s,
                o2_s,
                ci_s,
                Vec3::new(o2_w.x, o2_w.y, 0.0),
                Vec3::new(ci_w.x, ci_w.y, 0.0),
            )
        };

        let segs = init_cable_segments_with_weight(osc1_out_pos, osc1_fm_pos, CABLE_WEIGHT_CONTROL);
        let cable_entity = app
            .world_mut()
            .spawn((
                Cable3d {
                    source_node: Some(osc1),
                    source_pin: Some("out".to_string()),
                    mouse_target: Some(fm_screen),
                    is_drag: true,
                    segments: segs.clone(),
                    previous_segments: segs,
                    weight: CABLE_WEIGHT_CONTROL,
                    ..default()
                },
                Visibility::Visible,
            ))
            .id();

        let step = |app: &mut App| {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            app.update();
        };

        // 1. Valid same-node Audio self-feedback magnetically snaps into the target socket.
        step(&mut app);
        let cable = app.world().get::<Cable3d>(cable_entity).unwrap();
        assert_eq!(cable.color, WIRE_SNAP_VALID);
        let tip = *cable.segments.last().unwrap();
        assert!(
            tip.distance(osc1_fm_pos) < 1e-3,
            "Valid Audio self-feedback should snap to socket, got {tip:?} vs {osc1_fm_pos:?}"
        );

        // 2. Invalid same-direction hover (`out -> out`) stays unseated at the pointer.
        app.world_mut()
            .get_mut::<Cable3d>(cable_entity)
            .unwrap()
            .mouse_target = Some(osc2_out_screen);
        step(&mut app);
        let cable = app.world().get::<Cable3d>(cable_entity).unwrap();
        assert_eq!(cable.color, WIRE_SNAP_INVALID);
        let tip = *cable.segments.last().unwrap();
        assert!(
            tip.distance(osc2_cursor_world) < 1e-3,
            "Invalid out->out drag tip must track pointer {osc2_cursor_world:?}, got {tip:?}"
        );
        assert!(
            tip.distance(osc2_out_pos) > 10.0,
            "Invalid out->out drag tip must not snap into socket {osc2_out_pos:?}"
        );

        // 3. Invalid Control-only self-loop (`cv_out -> cv_in`) stays unseated at the pointer.
        {
            let mut c = app.world_mut().get_mut::<Cable3d>(cable_entity).unwrap();
            c.source_node = Some(ctrl1);
            c.source_pin = Some("cv_out".to_string());
            c.mouse_target = Some(ctrl_in_screen);
        }
        step(&mut app);
        let cable = app.world().get::<Cable3d>(cable_entity).unwrap();
        assert_eq!(cable.color, WIRE_SNAP_INVALID);
        let tip = *cable.segments.last().unwrap();
        assert!(
            tip.distance(ctrl_cursor_world) < 1e-3,
            "Invalid Control self-loop tip must track pointer {ctrl_cursor_world:?}, got {tip:?}"
        );
        assert!(
            tip.distance(ctrl1_in_pos) > 10.0,
            "Invalid Control self-loop tip must not snap into socket {ctrl1_in_pos:?}"
        );
    }
}
