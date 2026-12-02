use bevy::{input::touch::Touch, prelude::*};
use vut::Interaction;

use super::{params::GraphInteractions, state::InteractionMode};
use crate::{
    audio::graph::NodeId,
    ui::{
        file_browser::clamp_file_browser_screen_width,
        widgets::{Selected, scroll_container::is_relative_cursor_inside},
    },
};

/// Top-right toolbar reserved bounding width/height in logical window pixels.
const TOP_PANEL_GUARD_WIDTH_PX: f32 = 760.0;
const TOP_PANEL_GUARD_HEIGHT_PX: f32 = 58.0;
const TOP_PANEL_PORTRAIT_MAX_W_PX: f32 = 700.0;
const TOP_PANEL_PORTRAIT_GUARD_HEIGHT_PX: f32 = 104.0;
/// Bottom-right minimap reserved bounding width/height in logical window pixels.
const MINIMAP_GUARD_WIDTH_PX: f32 = 228.0;
const MINIMAP_GUARD_HEIGHT_PX: f32 = 154.0;
/// Edge-pan border zone width in logical pixels.
const EDGE_PAN_MARGIN_PX: f32 = 50.0;
/// Edge-pan reference frame rate.
const EDGE_PAN_REF_FPS: f32 = 60.0;
/// Edge-pan speed per frame at 60 Hz.
const EDGE_PAN_BASE_SPEED_PX: f32 = 5.0;
/// Minimum zoom divisor preventing divide-by-zero when converting screen deltas.
const SAFE_ZOOM_FLOOR: f32 = 0.001;

const UNFOCUS_ZOOM_THRESHOLD: f32 = 1.05;
const ALREADY_FOCUSED_ZOOM_THRESHOLD: f32 = 1.15;
const MIN_OVERVIEW_ZOOM: f32 = 0.1;
const MIN_MEASURED_FOCUS_SIZE_PX: f32 = 10.0;

/// Returns `true` if `pos` sits over a fixed HUD overlay (open `FileBrowserPanel`, `TopPanel`, or `Minimap`).
#[must_use]
fn is_cursor_in_hud_zone(params: &GraphInteractions, pos: Vec2) -> bool {
    let win_size = params
        .window_query
        .iter()
        .next()
        .map(|w| Vec2::new(w.width(), w.height()));
    if let Some((_, fb_state)) = params
        .file_browser_query
        .iter()
        .find(|(n, _)| n.display == Display::Flex)
    {
        if fb_state.is_resizing {
            return true;
        }
        let sidebar_w = win_size.map_or(fb_state.desired_width_px, |ws| {
            clamp_file_browser_screen_width(fb_state.desired_width_px, ws.x)
        });
        if pos.x <= sidebar_w + 10.0 {
            return true;
        }
    }

    if let Some(ws) = win_size
        && ws.x > 0.0
        && ws.y > 0.0
    {
        let in_top_panel = if ws.x < TOP_PANEL_PORTRAIT_MAX_W_PX {
            pos.y <= TOP_PANEL_PORTRAIT_GUARD_HEIGHT_PX
        } else {
            pos.y <= TOP_PANEL_GUARD_HEIGHT_PX
                && pos.x >= (ws.x - TOP_PANEL_GUARD_WIDTH_PX).max(0.0)
        };
        let in_minimap = pos.x >= (ws.x - MINIMAP_GUARD_WIDTH_PX).max(0.0)
            && pos.y >= (ws.y - MINIMAP_GUARD_HEIGHT_PX).max(0.0);
        if in_top_panel || in_minimap {
            return true;
        }
    }
    false
}

/// Vertical screen-space margin (logical px) reserved for the floating top panel bar.
const TOP_BAR_SAFE_Y_PX: f32 = 46.0;

#[must_use]
pub fn check_pan_start(params: &GraphInteractions) -> bool {
    if is_overlay_or_scroll_blocking(params)
        || is_cursor_in_hud_zone(params, params.state.cursor_pos)
    {
        return false;
    }
    let space_held = params
        .keyboard
        .pressed(crate::ui::keybindings::CANVAS_PAN_MODIFIER_KEY);
    if params.mouse_button.just_pressed(MouseButton::Middle)
        || (space_held && params.mouse_button.just_pressed(MouseButton::Left))
    {
        return true;
    }
    if is_ui_control_or_node_blocking_pan(params) {
        return false;
    }
    if params.mouse_button.just_pressed(MouseButton::Left) || params.touches.any_just_pressed() {
        for interaction in params.canvas_query.iter() {
            if *interaction == Interaction::Pressed {
                return true;
            }
        }
        if let Some(hover_map) = params.hover_map.as_ref() {
            let any_hit = hover_map.0.iter().any(|(pointer_id, hits)| {
                crate::ui::interactions::node::pointer_matches_active_input(
                    pointer_id,
                    &params.touches,
                ) && !hits.is_empty()
            });
            if !any_hit
                && params.state.cursor_pos.y > TOP_BAR_SAFE_Y_PX
                && !is_cursor_in_hud_zone(params, params.state.cursor_pos)
            {
                return true;
            }
        }
    }
    false
}

#[must_use]
fn hover_hit_blocks_canvas_pan(params: &GraphInteractions, hit_entity: Entity) -> bool {
    let mut cursor = Some(hit_entity);
    while let Some(entity) = cursor {
        if params
            .node_query
            .get(entity)
            .is_ok_and(|(_, _, _, _, _, _, _, vis)| vis.get())
        {
            return true;
        }
        if params
            .ui_button_query
            .get(entity)
            .is_ok_and(|(_, _, vis)| vis.is_none_or(|v| *v != Visibility::Hidden))
        {
            return true;
        }
        if params
            .virtual_keyboard_query
            .get(entity)
            .is_ok_and(|(vis, _)| *vis != Visibility::Hidden)
        {
            return true;
        }
        match params.parent_query.get(entity) {
            Ok(child_of) => cursor = Some(child_of.0),
            Err(err) => {
                trace!("Reached hierarchy root while checking pan-blocking hit: {err}");
                break;
            }
        }
    }
    false
}

#[must_use]
pub(super) fn is_ui_control_or_node_blocking_pan(params: &GraphInteractions) -> bool {
    if !params.tool_and_theme.3.is_empty() {
        return true;
    }
    let has_active_touch = params.touches.iter().next().is_some();
    if let Some(hover_map) = params.hover_map.as_ref() {
        for (pointer_id, hits) in &hover_map.0 {
            if crate::ui::interactions::node::pointer_matches_active_input(
                pointer_id,
                &params.touches,
            ) && hits
                .keys()
                .copied()
                .any(|ent| hover_hit_blocks_canvas_pan(params, ent))
            {
                return true;
            }
        }
    }
    if params.ui_button_query.iter().any(|(_, interaction, vis)| {
        vis.is_none_or(|v| *v != Visibility::Hidden)
            && (*interaction == Interaction::Pressed
                || (!has_active_touch && *interaction == Interaction::Hovered))
    }) {
        return true;
    }
    if params
        .node_query
        .iter()
        .any(|(_, _, _, _, interaction, _, _, vis)| {
            vis.get()
                && (*interaction == Interaction::Pressed
                    || (!has_active_touch && *interaction == Interaction::Hovered))
        })
    {
        return true;
    }
    if !has_active_touch
        && params.virtual_keyboard_query.iter().any(|(vis, rcp)| {
            *vis != Visibility::Hidden
                && rcp.is_some_and(bevy::ui::RelativeCursorPosition::cursor_over)
        })
    {
        return true;
    }
    false
}

#[must_use]
fn is_pointer_actively_held(params: &GraphInteractions) -> bool {
    if check_interaction_end(params) {
        return false;
    }
    params.mouse_button.pressed(MouseButton::Left) || params.touches.iter().next().is_some()
}

#[must_use]
pub(super) fn is_overlay_or_scroll_blocking(params: &GraphInteractions) -> bool {
    if params
        .context_menu_state
        .as_ref()
        .is_some_and(|s| s.is_open)
    {
        return true;
    }
    if params
        .file_browser_query
        .iter()
        .any(|(n, s)| n.display == Display::Flex && s.is_resizing)
    {
        return true;
    }
    if params
        .tool_and_theme
        .2
        .as_deref()
        .is_some_and(|kb| kb.is_resizing)
    {
        return true;
    }
    if !params.modal_query.is_empty() {
        return true;
    }
    params
        .scroll_hover_query
        .iter()
        .any(|(rcp, comp)| is_relative_cursor_inside(rcp, Some(comp)))
}

#[must_use]
pub fn check_interaction_end(params: &GraphInteractions) -> bool {
    let mouse_up = params.mouse_button.just_released(MouseButton::Left)
        || params.mouse_button.just_released(MouseButton::Middle);
    let touch_up = params.touches.any_just_released();
    let no_touches = params.touches.iter().next().is_none();
    mouse_up || (touch_up && no_touches)
}

const fn val_px_or_zero(val: Val) -> f32 {
    match val {
        Val::Px(v) => v,
        _ => 0.0,
    }
}

fn apply_world_screen_pan_delta(params: &mut GraphInteractions, screen_delta: Vec2) {
    if screen_delta == Vec2::ZERO {
        return;
    }
    params.state.user_has_navigated = true;
    params.state.target_world_pan = None;

    if let Some((mut node, _, _)) = params.world_query.iter_mut().next() {
        let current_left = val_px_or_zero(node.left);
        let current_top = val_px_or_zero(node.top);
        let scale = params.state.zoom_level;
        let s_safe = if scale.abs() < SAFE_ZOOM_FLOOR {
            1.0
        } else {
            scale
        };
        let d_adj = screen_delta / s_safe;

        node.left = Val::Px(current_left + d_adj.x);
        node.top = Val::Px(current_top + d_adj.y);
    }
}

pub fn handle_graph_pan(params: &mut GraphInteractions) {
    if params.touches.iter().nth(1).is_some() {
        for _ in params.mouse_motion.read() {}
        return;
    }
    let mut delta = params.mouse_motion.read().map(|e| e.delta).sum::<Vec2>();
    if let Some(touch) = params.touches.iter().next() {
        delta += touch.delta();
    }

    apply_world_screen_pan_delta(params, delta);
}

pub fn handle_edge_pan(params: &mut GraphInteractions) {
    let is_dragging = matches!(
        params.state.mode,
        InteractionMode::DraggingNode(_) | InteractionMode::DraggingWire { .. }
    );
    if !is_dragging {
        return;
    }
    let Some(window) = params.window_query.iter().next() else {
        return;
    };
    let pos = params.state.cursor_pos;
    if pos.x <= 1.0
        || pos.y <= 1.0
        || pos.x >= window.width() - 1.0
        || pos.y >= window.height() - 1.0
    {
        return;
    }
    let dt_scale = (params.time.delta_secs() * EDGE_PAN_REF_FPS).clamp(0.1, 4.0);
    let speed = EDGE_PAN_BASE_SPEED_PX * dt_scale;
    let mut delta = Vec2::ZERO;

    if pos.x < EDGE_PAN_MARGIN_PX {
        delta.x = speed;
    } else if pos.x > window.width() - EDGE_PAN_MARGIN_PX {
        delta.x = -speed;
    }

    if pos.y < EDGE_PAN_MARGIN_PX {
        delta.y = speed;
    } else if pos.y > window.height() - EDGE_PAN_MARGIN_PX {
        delta.y = -speed;
    }

    if delta != Vec2::ZERO
        && let Some((mut node, _, _)) = params.world_query.iter_mut().next()
    {
        let current_left = val_px_or_zero(node.left);
        let current_top = val_px_or_zero(node.top);
        let scale = params.state.zoom_level;
        let s_safe = if scale.abs() < SAFE_ZOOM_FLOOR {
            1.0
        } else {
            scale
        };
        let d_adj = delta / s_safe;
        node.left = Val::Px(current_left + d_adj.x);
        node.top = Val::Px(current_top + d_adj.y);
    }
}

/// Maximum per-frame delta (seconds) accumulated toward a long-press hold so a single slow
/// software frame cannot falsely trigger a context menu.
pub const LONG_PRESS_MAX_FRAME_DT_SECS: f64 = 0.05;
/// Continuous clamped hold duration (seconds) required to open a long-press context menu.
pub const LONG_PRESS_DURATION_SECS: f64 = 0.55;
/// Minimum distinct held frames required before a long-press can trigger.
pub const MIN_LONG_PRESS_HOLD_FRAMES: u32 = 2;
/// Maximum pointer drift (logical px) allowed while holding for a long-press.
const LONG_PRESS_MAX_DISTANCE_PX: f32 = 10.0;
/// Floating-point rounding tolerance when accumulating discrete `0.05s` frame steps toward `0.55s`.
const LONG_PRESS_EPSILON_SECS: f64 = 1e-9;

/// Advances an accumulated long-press hold duration by a clamped per-frame delta.
#[must_use]
pub fn accumulate_long_press_secs(accumulated_secs: f64, dt_secs: f64) -> f64 {
    accumulated_secs + dt_secs.clamp(0.0, LONG_PRESS_MAX_FRAME_DT_SECS)
}

/// Returns `true` when accumulated clamped hold time meets both the duration threshold
/// and the multi-frame minimum (`MIN_LONG_PRESS_HOLD_FRAMES`).
#[must_use]
pub fn is_long_press_duration_met(accumulated_secs: f64) -> bool {
    let min_multi_frame_secs = f64::from(MIN_LONG_PRESS_HOLD_FRAMES) * LONG_PRESS_MAX_FRAME_DT_SECS;
    accumulated_secs + LONG_PRESS_EPSILON_SECS >= LONG_PRESS_DURATION_SECS.max(min_multi_frame_secs)
}

pub fn handle_long_press_check(params: &mut GraphInteractions) {
    if !matches!(
        params.state.mode,
        InteractionMode::DraggingNode(_) | InteractionMode::Panning
    ) {
        params.state.press_hold_frames = 0;
        params.state.long_press_frames = 0;
        return;
    }
    if !is_pointer_actively_held(params)
        || params.touches.iter().nth(1).is_some()
        || is_overlay_or_scroll_blocking(params)
        || is_cursor_in_hud_zone(params, params.state.cursor_pos)
    {
        params.state.press_hold_frames = 0;
        params.state.long_press_frames = 0;
        return;
    }

    if matches!(params.state.mode, InteractionMode::Panning)
        && is_ui_control_or_node_blocking_pan(params)
    {
        params.state.press_hold_frames = 0;
        params.state.long_press_frames = 0;
        params.state.mode = InteractionMode::Idle;
        return;
    }

    let dt = params.time.delta_secs_f64();
    params.state.drag_start_time = accumulate_long_press_secs(params.state.drag_start_time, dt);

    let dist = params.state.drag_start_screen_pos.map_or_else(
        || {
            params
                .state
                .drag_start_mouse
                .distance(params.state.drag_current_pos)
        },
        |start| start.distance(params.state.cursor_pos),
    );
    if dist >= LONG_PRESS_MAX_DISTANCE_PX {
        params.state.press_hold_frames = 0;
        params.state.long_press_frames = 0;
        return;
    }

    params.state.press_hold_frames = params.state.press_hold_frames.saturating_add(1);
    params.state.long_press_frames = params.state.press_hold_frames;
    if params.state.press_hold_frames < MIN_LONG_PRESS_HOLD_FRAMES
        || !is_long_press_duration_met(params.state.drag_start_time)
    {
        return;
    }

    match params.state.mode {
        InteractionMode::DraggingNode(entity) => {
            info!("Long Press Detected on Node {:?}!", entity);
            if let Ok(module_type) = params.module_type_query.get(entity) {
                let node_id = params
                    .node_query
                    .get(entity)
                    .map_or(NodeId(uuid::Uuid::nil()), |(_, _, _, _, _, _, nid, _)| *nid);

                if let Some(module) = params.registry.as_ref().and_then(|r| r.get(&module_type.0)) {
                    if let Some(state) = params.context_menu_state.as_mut() {
                        state.is_open = true;
                        state.position = params.state.cursor_pos;
                        state.world_position = params.state.cursor_world_pos;
                        state.context = crate::ui::context_menu::MenuContext::Node {
                            node_id,
                            entity,
                            name: module.name().to_string(),
                            description: module.documentation().to_string(),
                        };
                    }
                    params.state.mode = InteractionMode::Idle;
                    params.state.dragging_node = None;
                    params.state.drag_start_screen_pos = None;
                    params.state.drag_start_time = 0.0;
                    params.state.press_hold_frames = 0;
                    params.state.long_press_frames = 0;
                    params.commands.entity(entity).remove::<Selected>();
                }
            }
        }
        InteractionMode::Panning => {
            info!("Long Press Detected on Background!");
            if let Some(state) = params.context_menu_state.as_mut() {
                state.is_open = true;
                state.position = params.state.cursor_pos;
                state.world_position = params.state.cursor_world_pos;
                state.context = crate::ui::context_menu::MenuContext::Global;
            }
            params.state.mode = InteractionMode::Idle;
            params.state.drag_start_screen_pos = None;
            params.state.drag_start_time = 0.0;
            params.state.press_hold_frames = 0;
            params.state.long_press_frames = 0;
        }
        _ => {}
    }
}

pub fn update_drag_pos(params: &mut GraphInteractions) {
    let mut screen_pos = params.state.cursor_pos;
    let mut found = screen_pos != Vec2::ZERO;

    if let Some(touch) = params.touches.iter().next() {
        screen_pos = touch.position();
        found = true;
    } else if let Some(window) = params.window_query.iter().next()
        && let Some(pos) = window.cursor_position()
    {
        if params.state.last_window_cursor != Some(pos) {
            params.state.last_window_cursor = Some(pos);
            screen_pos = pos;
        }
        found = true;
    }

    if !found {
        return;
    }

    let (world_pos_y_up, flip_y) = if let Some((camera, camera_gt, _, proj)) =
        params.camera_query.iter().next()
        && let Ok(wp) = camera.viewport_to_world_2d(camera_gt, screen_pos)
    {
        let top_left_origin = matches!(
            proj,
            Projection::Orthographic(ortho) if ortho.viewport_origin.y >= 0.99
        );
        (wp, top_left_origin)
    } else {
        (screen_pos, false)
    };

    let ui_local = if let Some((_, _, global_transform)) = params.world_query.iter().next() {
        let inverse = global_transform.to_matrix().inverse();
        let local_pos =
            inverse.transform_point3(Vec3::new(world_pos_y_up.x, world_pos_y_up.y, 0.0));
        if flip_y {
            Vec2::new(local_pos.x, -local_pos.y)
        } else {
            local_pos.truncate()
        }
    } else if flip_y {
        Vec2::new(world_pos_y_up.x, -world_pos_y_up.y)
    } else {
        world_pos_y_up
    };

    let is_active_drag = params.state.dragging_node.is_some()
        || matches!(
            params.state.mode,
            InteractionMode::DraggingNode(_)
                | InteractionMode::DraggingWire { .. }
                | InteractionMode::WiringPending { .. }
                | InteractionMode::Panning
        );
    if screen_pos != params.state.cursor_pos
        || (is_active_drag && ui_local != params.state.drag_current_pos)
        || ui_local != params.state.cursor_world_pos
    {
        params.state.cursor_pos = screen_pos;
        let old_pos = params.state.drag_current_pos;
        params.state.drag_last_pos = old_pos;
        params.state.drag_current_pos = ui_local;
        params.state.cursor_world_pos = ui_local;
    } else if params.state.drag_last_pos != params.state.drag_current_pos {
        params.state.drag_last_pos = params.state.drag_current_pos;
    }
}

const SCROLL_LINE_SENSITIVITY: f32 = 0.1;
const SCROLL_PIXEL_SENSITIVITY: f32 = 0.0015;
const PINCH_GESTURE_SENSITIVITY: f32 = 0.1;
const MIN_WHEEL_ZOOM_FACTOR: f32 = 0.75;
const MAX_WHEEL_ZOOM_FACTOR: f32 = 1.35;
const MIN_PINCH_FINGER_DIST_PX: f32 = 12.0;
const MIN_PINCH_STEP_RATIO: f32 = 0.80;
const MAX_PINCH_STEP_RATIO: f32 = 1.25;
const ZOOM_MIN: f32 = 0.2;
const ZOOM_MAX: f32 = 5.0;
const ZOOM_LERP_SPEED: f32 = 16.0;
/// Maximum frame delta (seconds) fed into exponential zoom/pan smoothing.
const ZOOM_MAX_DT_SECS: f32 = 0.1;
const ZOOM_CONVERGENCE_THRESHOLD: f32 = 0.002;
const PAN_CONVERGENCE_THRESHOLD: f32 = 0.5;
const SCALE_EPSILON: f32 = 0.000_001;
/// Target zoom level when tapping a node to focus and inspect its detailed controls.
pub const FOCUS_NODE_ZOOM_LEVEL: f32 = 1.35;
/// Default fallback node dimensions when `ComputedNode` is not yet populated.
const DEFAULT_FOCUS_NODE_SIZE: Vec2 = Vec2::new(220.0, 180.0);

pub fn handle_zoom(params: &mut GraphInteractions) {
    apply_zoom_and_pinch_inputs(params);
    apply_zoom_smoothing(params);
}

fn apply_zoom_and_pinch_inputs(params: &mut GraphInteractions) {
    if is_overlay_or_scroll_blocking(params) {
        params.mouse_wheel.clear();
        params.pinch_gesture.clear();
        params.state.last_pinch_distance = None;
        params.state.last_pinch_midpoint = None;
        return;
    }

    let mut wheel_delta = 0.0f32;
    for event in params.mouse_wheel.read() {
        let sensitivity = match event.unit {
            bevy::input::mouse::MouseScrollUnit::Line => SCROLL_LINE_SENSITIVITY,
            bevy::input::mouse::MouseScrollUnit::Pixel => SCROLL_PIXEL_SENSITIVITY,
        };
        if event.y.is_finite() {
            wheel_delta += event.y * sensitivity;
        }
    }
    for event in params.pinch_gesture.read() {
        if event.0.is_finite() {
            wheel_delta += event.0 * PINCH_GESTURE_SENSITIVITY;
        }
    }

    if wheel_delta != 0.0 {
        params.state.zoom_focal_pos = Some(params.state.cursor_pos);
        let factor = (1.0 + wheel_delta).clamp(MIN_WHEEL_ZOOM_FACTOR, MAX_WHEEL_ZOOM_FACTOR);
        let new_target = (params.state.target_zoom_level * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        params.state.user_has_navigated = true;
        params.state.target_zoom_level = new_target;
        params.state.target_world_pan = None;
        if new_target < UNFOCUS_ZOOM_THRESHOLD {
            params.state.focused_node = None;
        }
    }

    let two_touches = {
        let mut touch_iter = params.touches.iter();
        let first_touch: Option<&Touch> = touch_iter.next();
        let second_touch: Option<&Touch> = touch_iter.next();
        first_touch
            .zip(second_touch)
            .map(|(t0, t1)| (t0.position(), t1.position()))
    };

    if let Some((p0, p1)) = two_touches {
        params.state.press_hold_frames = 0;
        params.state.long_press_frames = 0;
        params.state.drag_start_time = 0.0;
        params.state.drag_start_screen_pos = None;
        if matches!(
            params.state.mode,
            InteractionMode::DraggingNode(_) | InteractionMode::Idle
        ) {
            params.state.mode = InteractionMode::Panning;
            params.state.dragging_node = None;
        }

        let midpoint = (p0 + p1) * 0.5;
        let dist = p0.distance(p1);
        params.state.zoom_focal_pos = Some(midpoint);

        if let Some(prev_midpoint) = params.state.last_pinch_midpoint {
            let centroid_delta = midpoint - prev_midpoint;
            if centroid_delta != Vec2::ZERO {
                apply_world_screen_pan_delta(params, centroid_delta);
            }
        }
        params.state.last_pinch_midpoint = Some(midpoint);

        if let Some(prev_dist) = params.state.last_pinch_distance
            && prev_dist > MIN_PINCH_FINGER_DIST_PX
            && dist > MIN_PINCH_FINGER_DIST_PX
        {
            let ratio = (dist / prev_dist).clamp(MIN_PINCH_STEP_RATIO, MAX_PINCH_STEP_RATIO);
            if (ratio - 1.0).abs() > f32::EPSILON {
                let new_target = (params.state.target_zoom_level * ratio).clamp(ZOOM_MIN, ZOOM_MAX);
                params.state.user_has_navigated = true;
                params.state.target_zoom_level = new_target;
                params.state.target_world_pan = None;
                if new_target < UNFOCUS_ZOOM_THRESHOLD {
                    params.state.focused_node = None;
                }
            }
        }
        params.state.last_pinch_distance = Some(dist);
    } else {
        if params.state.last_pinch_distance.is_some() {
            params.state.last_pinch_distance = None;
        }
        if params.state.last_pinch_midpoint.is_some() {
            params.state.last_pinch_midpoint = None;
        }
    }
}

/// Computes the frame-rate-independent exponential smoothing factor for zoom/pan transitions.
#[must_use]
pub fn compute_zoom_lerp_factor(dt_secs: f32) -> f32 {
    1.0 - (-ZOOM_LERP_SPEED * dt_secs.clamp(0.0, ZOOM_MAX_DT_SECS)).exp()
}

/// Frame-rate-independent exponential smoothing with world-center interpolation for focus/overview zooms.
fn apply_zoom_smoothing(params: &mut GraphInteractions) {
    let current_level = params.state.zoom_level;
    let target_level = params.state.target_zoom_level;
    let t = compute_zoom_lerp_factor(params.time.delta_secs());

    if let Some(target_pan) = params.state.target_world_pan {
        let raw_level = current_level + (target_level - current_level) * t;
        let new_level = if (raw_level - target_level).abs() <= ZOOM_CONVERGENCE_THRESHOLD {
            target_level
        } else {
            raw_level
        };
        params.state.zoom_level = new_level;

        let win_center_opt = params
            .window_query
            .iter()
            .next()
            .map(|w| Vec2::new(w.width() * 0.5, w.height() * 0.5))
            .filter(|wc| wc.x > 0.0 && wc.y > 0.0);

        if let Some((mut node, _, _)) = params.world_query.iter_mut().next() {
            let cur_pan = Vec2::new(val_px_or_zero(node.left), val_px_or_zero(node.top));
            let next_pan = if let Some(win_center) = win_center_opt
                && current_level > SCALE_EPSILON
                && target_level > SCALE_EPSILON
                && new_level > SCALE_EPSILON
            {
                // Interpolate world-space viewport center along a straight line while zooming.
                let cur_world_center = win_center / current_level - cur_pan;
                let target_world_center = win_center / target_level - target_pan;
                let next_world_center = cur_world_center.lerp(target_world_center, t);
                win_center / new_level - next_world_center
            } else {
                cur_pan.lerp(target_pan, t)
            };

            if next_pan.distance(target_pan) <= PAN_CONVERGENCE_THRESHOLD
                && (new_level - target_level).abs() <= ZOOM_CONVERGENCE_THRESHOLD
            {
                node.left = Val::Px(target_pan.x);
                node.top = Val::Px(target_pan.y);
                params.state.target_world_pan = None;
            } else {
                node.left = Val::Px(next_pan.x);
                node.top = Val::Px(next_pan.y);
            }
        }
        return;
    }

    if (current_level - target_level).abs() <= f32::EPSILON {
        return;
    }

    let raw_level = current_level + (target_level - current_level) * t;
    let new_level = if (raw_level - target_level).abs() <= ZOOM_CONVERGENCE_THRESHOLD {
        target_level
    } else {
        raw_level
    };
    adjust_pan_for_zoom(params, current_level, new_level);
    params.state.zoom_level = new_level;
}

fn adjust_pan_for_zoom(params: &mut GraphInteractions, s_old: f32, s_new: f32) {
    if s_old.abs() <= SCALE_EPSILON || s_new.abs() <= SCALE_EPSILON {
        return;
    }
    let Some((mut node, _, _)) = params.world_query.iter_mut().next() else {
        return;
    };

    let delta_scale = (1.0 / s_new) - (1.0 / s_old);
    let pivot = params
        .state
        .zoom_focal_pos
        .unwrap_or(params.state.cursor_pos);
    let cur_left = val_px_or_zero(node.left);
    let cur_top = val_px_or_zero(node.top);

    node.left = Val::Px(cur_left + pivot.x * delta_scale);
    node.top = Val::Px(cur_top + pivot.y * delta_scale);
}

/// Smoothly focuses and zooms the viewport onto the tapped node, or toggles back to overview if already focused.
pub fn focus_zoom_to_node(params: &mut GraphInteractions, entity: Entity) {
    if params.state.focused_node == Some(entity)
        && params.state.target_zoom_level > ALREADY_FOCUSED_ZOOM_THRESHOLD
    {
        restore_overview_zoom(params);
        return;
    }

    let Some(window) = params.window_query.iter().next() else {
        return;
    };
    let Ok((_, node, _, computed_opt, _, phys_opt, _, _)) = params.node_query.get(entity) else {
        return;
    };

    let node_pos = phys_opt.map_or_else(
        || Vec2::new(val_px_or_zero(node.left), val_px_or_zero(node.top)),
        |phys| phys.target_position,
    );

    let node_size = computed_opt.map_or(DEFAULT_FOCUS_NODE_SIZE, |c| {
        let s = c.size() * c.inverse_scale_factor;
        if s.x > MIN_MEASURED_FOCUS_SIZE_PX && s.y > MIN_MEASURED_FOCUS_SIZE_PX {
            s
        } else {
            DEFAULT_FOCUS_NODE_SIZE
        }
    });

    let node_center = node_pos + node_size * 0.5;
    let target_zoom = FOCUS_NODE_ZOOM_LEVEL;
    let win_center = Vec2::new(window.width() * 0.5, window.height() * 0.5);
    let target_pan = win_center / target_zoom - node_center;

    params.state.user_has_navigated = true;
    params.state.focused_node = Some(entity);
    params.state.target_zoom_level = target_zoom;
    params.state.target_world_pan = Some(target_pan);
}

/// Smoothly returns the camera to the full-patch overview zoom and pan.
pub fn restore_overview_zoom(params: &mut GraphInteractions) {
    params.state.focused_node = None;
    if params.state.overview_zoom > MIN_OVERVIEW_ZOOM {
        params.state.target_zoom_level = params.state.overview_zoom;
        params.state.target_world_pan = Some(params.state.overview_pan);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{
        audio::graph::AudioGraph,
        core::state::TonaRackState,
        ui::{
            context_menu::ContextMenuState,
            interaction::{InteractionState, handle_interactions},
        },
    };

    fn setup_interaction_app() -> App {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<InteractionState>()
            .init_resource::<TonaRackState>()
            .init_resource::<AudioGraph>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<Touches>()
            .init_resource::<ContextMenuState>()
            .init_resource::<bevy::picking::hover::HoverMap>()
            .add_message::<bevy::input::mouse::MouseMotion>()
            .add_message::<bevy::input::mouse::MouseWheel>()
            .add_message::<bevy::input::gestures::PinchGesture>()
            .add_systems(Update, handle_interactions);
        app
    }

    #[test]
    fn test_slow_single_frame_does_not_trigger_long_press_but_sustained_hold_does() {
        let mut app = setup_interaction_app();
        {
            let mut state = app.world_mut().resource_mut::<InteractionState>();
            state.mode = InteractionMode::Panning;
            state.cursor_pos = Vec2::new(300.0, 200.0);
            state.drag_start_screen_pos = Some(Vec2::new(300.0, 200.0));
            state.drag_start_time = 0.0;
        }
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);

        // Single slow software frame (800ms) must clamp to 50ms and never trigger long-press.
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(800));
        app.update();

        assert!(
            !app.world().resource::<ContextMenuState>().is_open,
            "Single slow 0.8s frame must not falsely open context menu"
        );
        assert_eq!(
            app.world().resource::<InteractionState>().mode,
            InteractionMode::Panning
        );

        // Sustained multi-frame hold (11 more 50ms frames -> 0.60s total) must trigger long-press.
        for _ in 0..11 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(50));
            app.update();
        }
        assert!(
            app.world().resource::<ContextMenuState>().is_open,
            "Sustained hold across multiple frames must trigger long-press context menu"
        );
    }

    #[test]
    fn test_release_on_slow_frame_does_not_trigger_long_press() {
        let mut app = setup_interaction_app();
        {
            let mut state = app.world_mut().resource_mut::<InteractionState>();
            state.mode = InteractionMode::Panning;
            state.cursor_pos = Vec2::new(300.0, 200.0);
            state.drag_start_screen_pos = Some(Vec2::new(300.0, 200.0));
            state.drag_start_time = LONG_PRESS_DURATION_SECS - 0.01;
        }
        {
            let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
            mouse.press(MouseButton::Left);
            mouse.release(MouseButton::Left);
        }
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(800));
        app.update();

        assert!(
            !app.world().resource::<ContextMenuState>().is_open,
            "Releasing pointer must not trigger long-press even on a slow frame"
        );
        assert_eq!(
            app.world().resource::<InteractionState>().mode,
            InteractionMode::Idle
        );
    }

    #[test]
    fn test_pan_start_allows_left_edge_and_modal_blocks_idle_clicks() {
        let mut app = setup_interaction_app();
        app.world_mut()
            .resource_mut::<InteractionState>()
            .cursor_pos = Vec2::new(60.0, 120.0);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);

        app.update();
        assert_eq!(
            app.world().resource::<InteractionState>().mode,
            InteractionMode::Panning,
            "Empty canvas at x=60 (inside legacy 250px dead-zone) must start panning"
        );

        // Open a modal overlay: subsequent idle clicks & right-clicks must not bleed through.
        app.world_mut().resource_mut::<InteractionState>().mode = InteractionMode::Idle;
        app.world_mut()
            .spawn(crate::ui::library_browser::LibraryBrowserModal);
        {
            let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
            mouse.release(MouseButton::Left);
            mouse.clear();
            mouse.press(MouseButton::Left);
            mouse.press(MouseButton::Right);
        }

        app.update();
        assert_eq!(
            app.world().resource::<InteractionState>().mode,
            InteractionMode::Idle,
            "Open modal must block idle left-click panning"
        );
        assert!(
            !app.world().resource::<ContextMenuState>().is_open,
            "Open modal must block idle right-click context menu"
        );
    }

    #[test]
    fn test_exponential_zoom_lerp_and_tap_threshold_ordering() {
        assert_eq!(compute_zoom_lerp_factor(0.0), 0.0);
        let t16 = compute_zoom_lerp_factor(0.016);
        let t32 = compute_zoom_lerp_factor(0.032);
        let two_step_remaining = (1.0 - t16) * (1.0 - t16);
        let one_step_remaining = 1.0 - t32;
        assert!(
            (two_step_remaining - one_step_remaining).abs() < 1e-5,
            "Exponential lerp must be framerate-independent: {two_step_remaining} vs {one_step_remaining}"
        );

        let clamped = compute_zoom_lerp_factor(1.0);
        assert_eq!(clamped, compute_zoom_lerp_factor(ZOOM_MAX_DT_SECS));
        assert!(
            clamped < 1.0,
            "Clamped exponential lerp must stay below 1.0"
        );

        const {
            assert!(
                super::super::node_drag::TAP_MAX_DURATION_SECS < LONG_PRESS_DURATION_SECS,
                "Node tap duration must be strictly shorter than long-press duration"
            );
            assert!(
                super::super::systems::BACKGROUND_TAP_MAX_DURATION_SECS < LONG_PRESS_DURATION_SECS,
                "Background tap duration must be strictly shorter than long-press duration"
            );
        }
    }

    #[test]
    fn test_two_finger_pinch_ratio_zoom_centroid_pan_and_node_drag_cancel() {
        use bevy::input::touch::{TouchInput, TouchPhase, touch_screen_input_system};

        let mut app = setup_interaction_app();
        app.add_message::<TouchInput>()
            .add_systems(PreUpdate, touch_screen_input_system);
        let world_ent = app
            .world_mut()
            .spawn((
                crate::ui::editor::GraphEditorWorld,
                Node {
                    left: Val::Px(100.0),
                    top: Val::Px(50.0),
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
            ))
            .id();
        let dummy_node = app.world_mut().spawn_empty().id();

        {
            let mut state = app.world_mut().resource_mut::<InteractionState>();
            state.mode = InteractionMode::DraggingNode(dummy_node);
            state.dragging_node = Some(dummy_node);
            state.press_hold_frames = 3;
            state.zoom_level = 1.0;
            state.target_zoom_level = 1.0;
        }

        // Frame 1: two fingers land at (200, 300) and (400, 300) -> midpoint (300, 300), dist = 200.
        app.world_mut().write_message(TouchInput {
            phase: TouchPhase::Started,
            position: Vec2::new(200.0, 300.0),
            window: Entity::PLACEHOLDER,
            force: None,
            id: 1,
        });
        app.world_mut().write_message(TouchInput {
            phase: TouchPhase::Started,
            position: Vec2::new(400.0, 300.0),
            window: Entity::PLACEHOLDER,
            force: None,
            id: 2,
        });
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.update();

        {
            let state = app.world().resource::<InteractionState>();
            assert_eq!(state.mode, InteractionMode::Panning);
            assert_eq!(state.dragging_node, None);
            assert_eq!(state.press_hold_frames, 0);
            assert_eq!(state.zoom_focal_pos, Some(Vec2::new(300.0, 300.0)));
        }

        // Frame 2: fingers spread to dist = 240 (1.2x pinch) and shift centroid +20px X, +10px Y -> (320, 310).
        app.world_mut().write_message(TouchInput {
            phase: TouchPhase::Moved,
            position: Vec2::new(200.0, 310.0),
            window: Entity::PLACEHOLDER,
            force: None,
            id: 1,
        });
        app.world_mut().write_message(TouchInput {
            phase: TouchPhase::Moved,
            position: Vec2::new(440.0, 310.0),
            window: Entity::PLACEHOLDER,
            force: None,
            id: 2,
        });
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.update();

        let state = app.world().resource::<InteractionState>();
        assert!((state.target_zoom_level - 1.2).abs() < 1e-4);
        assert_eq!(state.zoom_focal_pos, Some(Vec2::new(320.0, 310.0)));
        let world_node = app.world().get::<Node>(world_ent).unwrap();
        assert_ne!(world_node.left, Val::Px(100.0));
        assert_ne!(world_node.top, Val::Px(50.0));
    }

    #[test]
    fn test_keyboard_resizing_blocks_canvas_pan_and_zoom() {
        let mut app = setup_interaction_app();
        app.insert_resource(crate::ui::widgets::keyboard::KeyboardSizingState {
            is_resizing: true,
            ..default()
        });
        app.world_mut()
            .resource_mut::<InteractionState>()
            .cursor_pos = Vec2::new(300.0, 500.0);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.world_mut()
            .write_message(bevy::input::mouse::MouseWheel {
                unit: bevy::input::mouse::MouseScrollUnit::Line,
                x: 0.0,
                y: 2.0,
                window: Entity::PLACEHOLDER,
                phase: bevy::input::touch::TouchPhase::Moved,
            });
        app.update();

        let st = app.world().resource::<InteractionState>();
        assert_eq!(
            st.mode,
            InteractionMode::Idle,
            "Active keyboard top-edge resize must block background canvas panning"
        );
        assert!(
            (st.target_zoom_level - 1.0).abs() < f32::EPSILON,
            "Active keyboard top-edge resize must swallow background wheel zoom"
        );
    }
}
