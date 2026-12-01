//! Pure geometric X-ray occlusion, unselected-card readability fade, and tempo-locked
//! directional signal pulse-wave helpers for 3D cables.

use bevy::prelude::*;

use super::Cable3d;

/// Full opacity for unobstructed or actively dragged cables in foreground patching mode.
pub const CABLE_OPACITY_FULL: f32 = 1.0;
/// Calm resting opacity for background braided patch cords (`CableCamera.order == -5`).
pub const CABLE_OPACITY_BACKGROUND_RESTING: f32 = 0.78;
/// Highlighted opacity for background cords connected to a `Selected` / focused module.
pub const CABLE_OPACITY_BACKGROUND_SELECTED_CONNECTED: f32 = 0.94;
/// Resting alpha for sleek dark anodized graphite cable plug barrel caps.
pub const PLUG_RESTING_ALPHA: f32 = 0.95;
/// Translucent opacity for cables crossing in front of a selected/expanded module's body.
pub const CABLE_OPACITY_OCCLUDING_SELECTED: f32 = 0.14;
/// Extra-translucent opacity for cables crossing in front of a module while a control is dragged.
pub const CABLE_OPACITY_OCCLUDING_MANIPULATING: f32 = 0.10;
/// Gentle readability translucency for interior cable segments crossing unselected module cards.
pub const CABLE_OPACITY_READABILITY_UNSELECTED: f32 = 0.42;
/// Crisp foreground opacity for spotlighted cables connected to a selected node or hovered port.
pub const CABLE_OPACITY_SPOTLIGHT_CONNECTED: f32 = 0.96;
/// Quiet ghost opacity for unrelated cables while a node selection or port hover spotlight is active.
pub const CABLE_OPACITY_SPOTLIGHT_UNRELATED: f32 = 0.16;
/// Soft interior control-window translucency for spotlighted cables so knobs stay legible.
pub const CABLE_OPACITY_SPOTLIGHT_INNER_XRAY: f32 = 0.26;
/// Subtle resting trace opacity in `CableViewMode::Minimal`.
pub const CABLE_OPACITY_MINIMAL_RESTING: f32 = 0.22;
/// Highlighted background opacity for selected-node cables in `CableViewMode::Minimal`.
pub const CABLE_OPACITY_MINIMAL_SELECTED: f32 = 0.66;
/// Minimum smoothed RMS threshold indicating live signal actively flowing through a cable.
pub const LIVE_CABLE_SIGNAL_THRESHOLD: f32 = 0.02;
/// Slightly calmer static base multiplier for connected-but-silent cables (`rms < 0.02`).
pub const IDLE_CABLE_BASE_GAIN: f32 = 0.88;

const SPOTLIGHT_GUTTER_INSET_X: f32 = 38.0;
const SPOTLIGHT_GUTTER_INSET_Y: f32 = 10.0;

const PLUGGED_ENDPOINT_ALPHA: f32 = 0.82;
const CONNECTED_CABLE_CONTROL_INSET_X: f32 = 44.0;
const CONNECTED_CABLE_CONTROL_INSET_Y: f32 = 12.0;
const UNSELECTED_READABILITY_INSET_X: f32 = 26.0;
const UNSELECTED_READABILITY_INSET_Y: f32 = 4.0;
const UNSELECTED_ENDPOINT_GUARD_JOINTS: usize = 2;
const SELECTED_RECT_PAD_PX: f32 = 4.0;
const MIN_NODE_VIEWPORT_PX: f32 = 4.0;
const XRAY_FEATHER_OUTER_PX: f32 = 2.0;
const XRAY_FEATHER_INNER_PX: f32 = 6.0;
const XRAY_FEATHER_SPAN_PX: f32 = XRAY_FEATHER_OUTER_PX + XRAY_FEATHER_INNER_PX;

pub const PULSE_TROUGH_DIM: f32 = 0.08;
pub const PULSE_CREST_BOOST: f32 = 0.26;
pub const PULSE_AMP_ZERO_SNAP: f32 = 1e-3;

/// World-space bounding box of a module card for cable occlusion testing.
#[derive(Debug, Clone, Copy)]
pub struct SelectedNodeWorldRect {
    pub node_id: crate::audio::graph::NodeId,
    pub rect: Rect,
}

type NodeViewportOcclusionItem = (
    &'static crate::audio::graph::NodeId,
    &'static bevy::ui::UiGlobalTransform,
    &'static ComputedNode,
    &'static crate::ui::widgets::expansion::NodeExpansion,
    Has<crate::ui::widgets::Selected>,
    Has<crate::ui::widgets::node::NodeCollapsed>,
);

/// System parameters detecting when 3D cables pass across selected or unselected module cards.
#[derive(bevy::ecs::system::SystemParam)]
pub struct CableOcclusionParams<'w, 's> {
    pub viewports:
        Query<'w, 's, NodeViewportOcclusionItem, With<crate::ui::widgets::node::NodeViewport>>,
    pub manipulating: Query<'w, 's, Entity, With<vut::widgets::UserManipulating>>,
    pub camera_query: Query<
        'w,
        's,
        (&'static Camera, &'static GlobalTransform),
        With<crate::ui::editor::CableCamera>,
    >,
    pub window_query: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
}

impl std::fmt::Debug for CableOcclusionParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CableOcclusionParams").finish()
    }
}

/// Pure geometric helper computing target opacity (`0.10..=1.0`) for a cable against
/// selected/expanded modules.
#[must_use]
pub fn compute_cable_occlusion_opacity(
    cable: &Cable3d,
    selected_nodes: &[SelectedNodeWorldRect],
    any_manipulating: bool,
) -> f32 {
    if cable.is_drag || selected_nodes.is_empty() || cable.segments.len() < 2 {
        return CABLE_OPACITY_FULL;
    }

    let occluding_alpha = if any_manipulating {
        CABLE_OPACITY_OCCLUDING_MANIPULATING
    } else {
        CABLE_OPACITY_OCCLUDING_SELECTED
    };

    let n = cable.segments.len();
    for sel in selected_nodes {
        let is_connected_to_sel =
            cable.source_node == Some(sel.node_id) || cable.target_node == Some(sel.node_id);

        if is_connected_to_sel {
            let min_x = sel.rect.min.x + CONNECTED_CABLE_CONTROL_INSET_X;
            let max_x = sel.rect.max.x - CONNECTED_CABLE_CONTROL_INSET_X;
            let min_y = sel.rect.min.y + CONNECTED_CABLE_CONTROL_INSET_Y;
            let max_y = sel.rect.max.y - CONNECTED_CABLE_CONTROL_INSET_Y;
            if min_x < max_x && min_y < max_y {
                let inner_rect =
                    Rect::from_corners(Vec2::new(min_x, min_y), Vec2::new(max_x, max_y));
                let start_idx = 3.min(n - 1);
                let end_idx = n.saturating_sub(3).max(start_idx);
                for seg in &cable.segments[start_idx..end_idx] {
                    if inner_rect.contains(seg.truncate()) {
                        return occluding_alpha;
                    }
                }
            }
        } else {
            let padded = sel.rect.inflate(SELECTED_RECT_PAD_PX);
            for i in 0..(n - 1) {
                let a = cable.segments[i].truncate();
                let b = cable.segments[i + 1].truncate();
                if padded.contains(a)
                    || padded.contains(b)
                    || padded.contains(a.lerp(b, 0.25))
                    || padded.contains(a.lerp(b, 0.5))
                    || padded.contains(a.lerp(b, 0.75))
                {
                    return occluding_alpha;
                }
            }
        }
    }

    CABLE_OPACITY_FULL
}

/// Computes calm resting opacity (`0.78`, or `0.94` when connected to a `Selected` node)
/// while `CableCamera` renders behind module faceplates (`order: -5`).
#[must_use]
pub fn compute_background_cable_opacity(
    cable: &Cable3d,
    selected_nodes: &[SelectedNodeWorldRect],
) -> f32 {
    if cable.is_drag {
        return CABLE_OPACITY_FULL;
    }
    let connected_to_selected = selected_nodes.iter().any(|sel| {
        cable.source_node == Some(sel.node_id) || cable.target_node == Some(sel.node_id)
    });
    if connected_to_selected {
        CABLE_OPACITY_BACKGROUND_SELECTED_CONNECTED
    } else {
        CABLE_OPACITY_BACKGROUND_RESTING
    }
}

pub fn collect_node_world_rects(
    occlusion: &CableOcclusionParams,
    selected_out: &mut Vec<SelectedNodeWorldRect>,
    unselected_out: &mut Vec<SelectedNodeWorldRect>,
) {
    selected_out.clear();
    unselected_out.clear();
    let Some((camera, camera_gt)) = occlusion.camera_query.iter().next() else {
        return;
    };
    let scale_factor = occlusion
        .window_query
        .iter()
        .next()
        .map_or(1.0, bevy::prelude::Window::scale_factor);
    if !scale_factor.is_finite() || scale_factor <= 0.0 {
        return;
    }
    let physical_offset = camera
        .viewport
        .as_ref()
        .map_or(Vec2::ZERO, |vp| vp.physical_position.as_vec2());

    for (node_id, ugt, computed, expansion, is_selected, is_collapsed) in &occlusion.viewports {
        let transform_scale = ugt.as_daffine2().matrix2.x_axis.length().max(1e-4) as f32;
        let phys_size = computed.size() * transform_scale;
        if phys_size.x < MIN_NODE_VIEWPORT_PX || phys_size.y < MIN_NODE_VIEWPORT_PX {
            continue;
        }
        let phys_center = ugt.as_daffine2().translation.as_vec2() - physical_offset;
        let tl_logical = (phys_center - phys_size * 0.5) / scale_factor;
        let br_logical = (phys_center + phys_size * 0.5) / scale_factor;
        let (w_tl, w_br) = match (
            camera.viewport_to_world_2d(camera_gt, tl_logical),
            camera.viewport_to_world_2d(camera_gt, br_logical),
        ) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(err), _) | (_, Err(err)) => {
                debug!("Skipping occlusion rect projection: {err}");
                continue;
            }
        };
        let entry = SelectedNodeWorldRect {
            node_id: *node_id,
            rect: Rect::from_corners(w_tl, w_br),
        };
        if expansion.user_selected || is_selected || expansion.target_expanded {
            selected_out.push(entry);
        } else if !is_collapsed {
            unselected_out.push(entry);
        }
    }
}

#[inline]
fn rect_signed_distance(point: Vec2, rect: Rect) -> f32 {
    let q = (point - rect.center()).abs() - rect.half_size();
    q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0)
}

/// Computes localized X-ray window alpha (`0.10..=1.0`) for joint `joint_idx` against
/// selected/expanded modules.
#[must_use]
pub fn compute_joint_window_alpha(
    cable: &Cable3d,
    joint_idx: usize,
    selected_nodes: &[SelectedNodeWorldRect],
    window_alpha: f32,
) -> f32 {
    if cable.is_drag || selected_nodes.is_empty() || joint_idx >= cable.segments.len() {
        return CABLE_OPACITY_FULL;
    }
    let p = cable.segments[joint_idx].truncate();
    let last_idx = cable.segments.len().saturating_sub(1);
    let mut min_alpha = CABLE_OPACITY_FULL;

    for sel in selected_nodes {
        let is_plugged_endpoint = (joint_idx == 0 && cable.source_node == Some(sel.node_id))
            || (joint_idx == last_idx && cable.target_node == Some(sel.node_id));
        if is_plugged_endpoint {
            min_alpha = min_alpha.min(PLUGGED_ENDPOINT_ALPHA);
            continue;
        }
        let sd = rect_signed_distance(p, sel.rect);
        if sd < XRAY_FEATHER_OUTER_PX {
            let t = ((sd + XRAY_FEATHER_INNER_PX) / XRAY_FEATHER_SPAN_PX).clamp(0.0, 1.0);
            let a = window_alpha + (CABLE_OPACITY_FULL - window_alpha) * t;
            min_alpha = min_alpha.min(a);
        }
    }
    min_alpha
}

/// Computes readability-aware X-ray alpha for `joint_idx` along `cable`.
///
/// Extends [`compute_joint_window_alpha`] with gentle translucency (`0.42`) strictly for
/// interior joints (`2..n-2`) crossing unselected cards' inner content area (`26 px` X, `4 px` Y).
#[must_use]
pub fn compute_joint_readability_alpha(
    cable: &Cable3d,
    joint_idx: usize,
    selected_nodes: &[SelectedNodeWorldRect],
    unselected_nodes: &[SelectedNodeWorldRect],
    selected_window_alpha: f32,
) -> f32 {
    let mut alpha =
        compute_joint_window_alpha(cable, joint_idx, selected_nodes, selected_window_alpha);
    let n = cable.segments.len();
    if cable.is_drag
        || unselected_nodes.is_empty()
        || n <= UNSELECTED_ENDPOINT_GUARD_JOINTS * 2
        || joint_idx < UNSELECTED_ENDPOINT_GUARD_JOINTS
        || joint_idx >= n - UNSELECTED_ENDPOINT_GUARD_JOINTS
    {
        return alpha;
    }

    let p = cable.segments[joint_idx].truncate();
    for card in unselected_nodes {
        let min_x = card.rect.min.x + UNSELECTED_READABILITY_INSET_X;
        let max_x = card.rect.max.x - UNSELECTED_READABILITY_INSET_X;
        let min_y = card.rect.min.y + UNSELECTED_READABILITY_INSET_Y;
        let max_y = card.rect.max.y - UNSELECTED_READABILITY_INSET_Y;
        if min_x >= max_x || min_y >= max_y {
            continue;
        }
        let inner = Rect::from_corners(Vec2::new(min_x, min_y), Vec2::new(max_x, max_y));
        let sd = rect_signed_distance(p, inner);
        if sd < XRAY_FEATHER_OUTER_PX {
            let t = ((sd + XRAY_FEATHER_INNER_PX) / XRAY_FEATHER_SPAN_PX).clamp(0.0, 1.0);
            let card_alpha = CABLE_OPACITY_READABILITY_UNSELECTED
                + (CABLE_OPACITY_FULL - CABLE_OPACITY_READABILITY_UNSELECTED) * t;
            alpha = alpha.min(card_alpha);
        }
    }
    alpha
}

/// Returns `true` if `cable` connects to the hovered `(NodeId, pin)` or to any `Selected` node.
#[must_use]
pub fn is_cable_spotlighted(
    cable: &Cable3d,
    selected_nodes: &[SelectedNodeWorldRect],
    hovered_port: Option<(crate::audio::graph::NodeId, &str)>,
) -> bool {
    if cable.is_drag {
        return true;
    }
    if let Some((h_node, h_pin)) = hovered_port {
        let src_hit =
            cable.source_node == Some(h_node) && cable.source_pin.as_deref() == Some(h_pin);
        let dst_hit =
            cable.target_node == Some(h_node) && cable.target_pin.as_deref() == Some(h_pin);
        return src_hit || dst_hit;
    }
    selected_nodes
        .iter()
        .any(|sel| cable.source_node == Some(sel.node_id) || cable.target_node == Some(sel.node_id))
}

/// Context for mode- and spotlight-aware joint opacity calculation.
#[derive(Debug, Clone, Copy)]
pub struct CableJointAlphaContext<'a> {
    pub mode: crate::ui::theme::CableViewMode,
    pub foreground: bool,
    pub selected_nodes: &'a [SelectedNodeWorldRect],
    pub unselected_nodes: &'a [SelectedNodeWorldRect],
    pub hovered_port: Option<(crate::audio::graph::NodeId, &'a str)>,
    pub selected_window_alpha: f32,
}

/// Computes joint opacity honoring [`crate::ui::theme::CableViewMode`], selection spotlighting,
/// and exact source/destination port-gutter pin visibility.
#[must_use]
pub fn compute_mode_joint_alpha(
    cable: &Cable3d,
    joint_idx: usize,
    ctx: CableJointAlphaContext<'_>,
) -> f32 {
    if cable.is_drag {
        return CABLE_OPACITY_FULL;
    }
    if !ctx.foreground {
        return match ctx.mode {
            crate::ui::theme::CableViewMode::Minimal => {
                if is_cable_spotlighted(cable, ctx.selected_nodes, ctx.hovered_port)
                    && (!ctx.selected_nodes.is_empty() || ctx.hovered_port.is_some())
                {
                    CABLE_OPACITY_MINIMAL_SELECTED
                } else {
                    CABLE_OPACITY_MINIMAL_RESTING
                }
            }
            crate::ui::theme::CableViewMode::Smart | crate::ui::theme::CableViewMode::Front => {
                compute_background_cable_opacity(cable, ctx.selected_nodes)
            }
        };
    }

    let spotlight_active = ctx.hovered_port.is_some() || !ctx.selected_nodes.is_empty();
    if !spotlight_active {
        return compute_joint_readability_alpha(
            cable,
            joint_idx,
            ctx.selected_nodes,
            ctx.unselected_nodes,
            ctx.selected_window_alpha,
        );
    }

    if !is_cable_spotlighted(cable, ctx.selected_nodes, ctx.hovered_port) {
        return compute_joint_window_alpha(
            cable,
            joint_idx,
            ctx.selected_nodes,
            ctx.selected_window_alpha,
        )
        .min(CABLE_OPACITY_SPOTLIGHT_UNRELATED);
    }

    // Spotlighted cable: keep exact port plugs and outer port gutters at full crisp 0.96,
    // fading softly only when crossing interior knob/OLED control zones.
    let n = cable.segments.len();
    if joint_idx >= n
        || n <= UNSELECTED_ENDPOINT_GUARD_JOINTS * 2
        || joint_idx < UNSELECTED_ENDPOINT_GUARD_JOINTS
        || joint_idx >= n - UNSELECTED_ENDPOINT_GUARD_JOINTS
    {
        return CABLE_OPACITY_SPOTLIGHT_CONNECTED;
    }

    let p = cable.segments[joint_idx].truncate();
    let mut alpha = CABLE_OPACITY_SPOTLIGHT_CONNECTED;
    for card in ctx.selected_nodes.iter().chain(ctx.unselected_nodes.iter()) {
        let min_x = card.rect.min.x + SPOTLIGHT_GUTTER_INSET_X;
        let max_x = card.rect.max.x - SPOTLIGHT_GUTTER_INSET_X;
        let min_y = card.rect.min.y + SPOTLIGHT_GUTTER_INSET_Y;
        let max_y = card.rect.max.y - SPOTLIGHT_GUTTER_INSET_Y;
        if min_x >= max_x || min_y >= max_y {
            continue;
        }
        let inner = Rect::from_corners(Vec2::new(min_x, min_y), Vec2::new(max_x, max_y));
        let sd = rect_signed_distance(p, inner);
        if sd < XRAY_FEATHER_OUTER_PX {
            let t = ((sd + XRAY_FEATHER_INNER_PX) / XRAY_FEATHER_SPAN_PX).clamp(0.0, 1.0);
            let inner_floor = ctx
                .selected_window_alpha
                .max(CABLE_OPACITY_SPOTLIGHT_INNER_XRAY);
            let card_a = inner_floor + (CABLE_OPACITY_SPOTLIGHT_CONNECTED - inner_floor) * t;
            alpha = alpha.min(card_a);
        }
    }
    alpha
}

/// Evaluates the loop-seamless directional pulse brightness gain at cable coordinate `u`.
///
/// Maps normalized `u` in `[0.0, 1.0]` (`source -> target`), wrapped `beat_phase_rad` in
/// `[0.0, TAU)`, and smoothed `wave_amp` in `[0.0, 1.0]` into a clamped linear multiplier.
#[must_use]
pub fn compute_directional_pulse_gain(
    u: f32,
    beat_phase_rad: f32,
    wave_amp: f32,
    max_gain_cap: f32,
) -> f32 {
    let amp = if wave_amp.is_finite() {
        wave_amp.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if amp <= PULSE_AMP_ZERO_SNAP {
        return 1.0;
    }
    let clean_u = if u.is_finite() {
        u.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let phase = if beat_phase_rad.is_finite() {
        beat_phase_rad
    } else {
        0.0
    };
    let carrier = 0.5 + 0.5 * (clean_u * core::f32::consts::TAU - phase).cos();
    let packet = carrier * carrier;
    let raw_gain =
        1.0 - PULSE_TROUGH_DIM * amp + (PULSE_TROUGH_DIM + PULSE_CREST_BOOST) * amp * packet;
    raw_gain.clamp(1.0 - PULSE_TROUGH_DIM, max_gain_cap.max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compute_cable_occlusion_opacity_fades_crossing_cables() {
        let sel_id = crate::audio::graph::NodeId::new();
        let other_a = crate::audio::graph::NodeId::new();
        let other_b = crate::audio::graph::NodeId::new();
        let selected = [SelectedNodeWorldRect {
            node_id: sel_id,
            rect: Rect::from_corners(Vec2::new(100.0, -300.0), Vec2::new(400.0, -100.0)),
        }];

        let crossing_cable = Cable3d {
            source_node: Some(other_a),
            target_node: Some(other_b),
            segments: vec![
                Vec3::new(0.0, -200.0, 0.0),
                Vec3::new(250.0, -200.0, 0.0),
                Vec3::new(500.0, -200.0, 0.0),
            ],
            ..default()
        };
        assert_eq!(
            compute_cable_occlusion_opacity(&crossing_cable, &selected, false),
            CABLE_OPACITY_OCCLUDING_SELECTED
        );
        assert_eq!(
            compute_cable_occlusion_opacity(&crossing_cable, &selected, true),
            CABLE_OPACITY_OCCLUDING_MANIPULATING
        );

        let connected_outward = Cable3d {
            source_node: Some(sel_id),
            target_node: Some(other_b),
            segments: vec![
                Vec3::new(395.0, -150.0, 0.0),
                Vec3::new(420.0, -160.0, 0.0),
                Vec3::new(450.0, -170.0, 0.0),
                Vec3::new(480.0, -180.0, 0.0),
                Vec3::new(510.0, -180.0, 0.0),
                Vec3::new(540.0, -170.0, 0.0),
                Vec3::new(570.0, -160.0, 0.0),
            ],
            ..default()
        };
        assert_eq!(
            compute_cable_occlusion_opacity(&connected_outward, &selected, false),
            CABLE_OPACITY_FULL
        );
    }

    #[test]
    fn test_readability_occlusion_and_loop_seamless_directional_pulse() {
        let card_id = crate::audio::graph::NodeId::new();
        let unselected = [SelectedNodeWorldRect {
            node_id: card_id,
            rect: Rect::from_corners(Vec2::new(100.0, -300.0), Vec2::new(300.0, -100.0)),
        }];
        let cable = Cable3d {
            segments: vec![
                Vec3::new(105.0, -200.0, 0.0),
                Vec3::new(150.0, -200.0, 0.0),
                Vec3::new(200.0, -200.0, 0.0),
                Vec3::new(50.0, -200.0, 0.0),
                Vec3::new(250.0, -200.0, 0.0),
                Vec3::new(295.0, -200.0, 0.0),
            ],
            ..default()
        };
        assert_eq!(
            compute_joint_readability_alpha(
                &cable,
                0,
                &[],
                &unselected,
                CABLE_OPACITY_OCCLUDING_SELECTED
            ),
            CABLE_OPACITY_FULL
        );
        assert_eq!(
            compute_joint_readability_alpha(
                &cable,
                1,
                &[],
                &unselected,
                CABLE_OPACITY_OCCLUDING_SELECTED
            ),
            CABLE_OPACITY_FULL
        );
        assert!(
            (compute_joint_readability_alpha(
                &cable,
                2,
                &[],
                &unselected,
                CABLE_OPACITY_OCCLUDING_SELECTED
            ) - CABLE_OPACITY_READABILITY_UNSELECTED)
                .abs()
                < 1e-4
        );
        assert_eq!(
            compute_joint_readability_alpha(
                &cable,
                3,
                &[],
                &unselected,
                CABLE_OPACITY_OCCLUDING_SELECTED
            ),
            CABLE_OPACITY_FULL
        );

        let g_start = compute_directional_pulse_gain(0.25, 0.0, 0.8, 1.25);
        let g_wrap = compute_directional_pulse_gain(0.25, core::f32::consts::TAU, 0.8, 1.25);
        assert!((g_start - g_wrap).abs() < 1e-5);
        let g_quarter =
            compute_directional_pulse_gain(0.25, core::f32::consts::FRAC_PI_2, 0.8, 1.25);
        assert!(g_quarter > g_start);
        assert_eq!(compute_directional_pulse_gain(0.5, 1.0, 0.0, 1.25), 1.0);
    }

    #[test]
    fn test_background_cable_opacity_highlights_selected_connections() {
        let sel_id = crate::audio::graph::NodeId::new();
        let other_a = crate::audio::graph::NodeId::new();
        let other_b = crate::audio::graph::NodeId::new();
        let selected = [SelectedNodeWorldRect {
            node_id: sel_id,
            rect: Rect::from_corners(Vec2::new(0.0, -100.0), Vec2::new(200.0, 0.0)),
        }];

        let resting = Cable3d {
            source_node: Some(other_a),
            target_node: Some(other_b),
            ..default()
        };
        assert_eq!(
            compute_background_cable_opacity(&resting, &selected),
            CABLE_OPACITY_BACKGROUND_RESTING
        );

        let selected_conn = Cable3d {
            source_node: Some(sel_id),
            target_node: Some(other_b),
            ..default()
        };
        assert_eq!(
            compute_background_cable_opacity(&selected_conn, &selected),
            CABLE_OPACITY_BACKGROUND_SELECTED_CONNECTED
        );

        let dragged = Cable3d {
            is_drag: true,
            ..default()
        };
        assert_eq!(
            compute_background_cable_opacity(&dragged, &selected),
            CABLE_OPACITY_FULL
        );
    }
}
