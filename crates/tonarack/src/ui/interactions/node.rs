use bevy::prelude::*;
use vut::Interaction;

use crate::ui::interaction::GraphInteractions;

/// Returns the entity that is currently topmost (nearest) under any pointer.
///
/// Reads `bevy_picking`'s per-pointer `HoverMap`, picking the hit with the
/// smallest depth (nearest to the camera near-plane = visually on top). Returns
/// `None` when no picking data is available (e.g. headless tests that do not
/// populate the map), which lets callers fall back to legacy `Interaction`-only
/// behaviour.
#[must_use]
pub(crate) fn pointer_matches_active_input(
    pointer_id: &bevy::picking::pointer::PointerId,
    touches: &Touches,
) -> bool {
    if touches.iter().next().is_some() {
        matches!(
            pointer_id,
            bevy::picking::pointer::PointerId::Touch(id)
                if touches.iter().any(|t| t.id() == *id)
        )
    } else {
        !matches!(pointer_id, bevy::picking::pointer::PointerId::Touch(_))
    }
}

#[must_use]
pub(crate) fn topmost_hovered_entity(params: &GraphInteractions) -> Option<Entity> {
    let hover_map = params.hover_map.as_ref()?;
    let mut best: Option<(Entity, f32)> = None;
    for (pointer_id, hits) in &hover_map.0 {
        if !pointer_matches_active_input(pointer_id, &params.touches) {
            continue;
        }
        for (entity, hit) in hits {
            match best {
                Some((_, best_depth)) if hit.depth >= best_depth => {}
                _ => best = Some((*entity, hit.depth)),
            }
        }
    }
    best.map(|(entity, _)| entity)
}

/// Returns `true` when an interactive UI button (e.g. `CollapseToggle`, node micro-action,
/// or toolbar `vut::Button`) is actively pressed or sits topmost under the pointer, so
/// graph-level clicks (wire select, port pickup, node drag, canvas pan) must not steal it.
#[must_use]
pub(crate) fn is_ui_button_blocking_graph_click(params: &GraphInteractions) -> bool {
    if params.ui_button_query.iter().any(|(_, interaction, vis)| {
        vis.is_none_or(|v| *v != Visibility::Hidden) && *interaction == Interaction::Pressed
    }) {
        return true;
    }

    if let Some(topmost) = topmost_hovered_entity(params) {
        let mut cursor = Some(topmost);
        while let Some(entity) = cursor {
            if let Ok((_, _, vis)) = params.ui_button_query.get(entity)
                && vis.is_none_or(|v| *v != Visibility::Hidden)
            {
                return true;
            }
            if params.header_query.contains(entity) || params.node_query.contains(entity) {
                break;
            }
            match params.parent_query.get(entity) {
                Ok(child_of) => cursor = Some(child_of.0),
                Err(err) => {
                    bevy::log::trace!("Reached UI root while checking button ancestor: {err}");
                    break;
                }
            }
        }
    }

    false
}

/// Checks if a node header or (empty) body was clicked, returning the node to drag.
///
/// Must not report a click when the press landed on an interactive widget inside
/// the node body; uses the topmost picking hit to distinguish header/body from widgets.
#[must_use]
pub fn check_node_click(params: &GraphInteractions) -> Option<Entity> {
    if let Some(topmost) = topmost_hovered_entity(params) {
        // 1. Header drag: walk up from the topmost hit. If we reach a pressed
        //    header before the node body root, drag that node. Stopping at the
        //    body root ensures widgets *inside* the body never match here.
        let mut cursor = Some(topmost);
        while let Some(entity) = cursor {
            if let Ok((_, interaction, parent)) = params.header_query.get(entity) {
                if *interaction == Interaction::Pressed {
                    return Some(parent.0);
                }
                break;
            }
            if params.node_query.contains(entity) {
                break;
            }
            cursor = params
                .parent_query
                .get(entity)
                // NOLINT: Bevy Query::get returns Err at the hierarchy root (no ChildOf); mapping to `None` correctly terminates the upward parent walk.
                .ok()
                .map(|child_of| child_of.0);
        }

        // 2. Empty body drag: only when the body background itself is topmost.
        if let Ok((entity, _, _, _, interaction, _, _, _)) = params.node_query.get(topmost)
            && *interaction == Interaction::Pressed
        {
            return Some(entity);
        }
        return None;
    }

    // Fallback (no picking data, e.g. headless tests): legacy Interaction-only.
    for (_, interaction, parent) in params.header_query.iter() {
        if *interaction == Interaction::Pressed {
            return Some(parent.0);
        }
    }
    for (entity, _, _, _, interaction, _, _, _) in params.node_query.iter() {
        if *interaction == Interaction::Pressed {
            return Some(entity);
        }
    }
    None
}

/// Checks if a node header or body is hovered (or pressed).
#[must_use]
pub fn check_node_hover(params: &GraphInteractions) -> Option<Entity> {
    for (_, interaction, parent) in params.header_query.iter() {
        if *interaction == Interaction::Hovered || *interaction == Interaction::Pressed {
            return Some(parent.0);
        }
    }
    for (entity, _, _, _, interaction, _, _, _) in params.node_query.iter() {
        if *interaction == Interaction::Hovered || *interaction == Interaction::Pressed {
            return Some(entity);
        }
    }
    None
}

/// Handles dragging of a node, updating its position (physics or absolute).
///
/// Uses screen-space cursor delta divided by zoom level to produce the correct
/// UI-layout-space delta. This avoids the amplification that occurs when the
/// graph is panned far from origin and the inverse `GlobalTransform` magnifies
/// the delta.
pub fn handle_node_drag(params: &mut GraphInteractions, entity: Entity) {
    // Compute delta from screen-space cursor movement, scaled by zoom.
    // Screen delta is in pixels; dividing by zoom gives UI-layout-space pixels.
    let screen_delta = params.state.cursor_pos - params.state.drag_last_screen_pos;
    let zoom = params.state.zoom_level;
    let safe_zoom = if zoom.abs() < 0.001 { 1.0 } else { zoom };
    let delta = screen_delta / safe_zoom;

    if delta == Vec2::ZERO {
        return;
    }

    let multi_drag =
        params.selected_query.contains(entity) && params.selected_query.iter().nth(1).is_some();
    if multi_drag {
        for (node_ent, mut node, _, _, _, physics, nid, _) in &mut params.node_query {
            if !params.selected_query.contains(node_ent) {
                continue;
            }
            let next_pos = if let Some(mut physics) = physics {
                physics.target_position += delta;
                physics.current_position += delta;
                physics.velocity = Vec2::ZERO;
                node.left = Val::Px(physics.current_position.x);
                node.top = Val::Px(physics.current_position.y);
                physics.current_position
            } else {
                let mut nx = 0.0;
                let mut ny = 0.0;
                if let Val::Px(ref mut x) = node.left {
                    *x += delta.x;
                    nx = *x;
                }
                if let Val::Px(ref mut y) = node.top {
                    *y += delta.y;
                    ny = *y;
                }
                Vec2::new(nx, ny)
            };
            if let Some(nd) = params.tonarack_state.nodes.get_mut(&nid.0) {
                nd.position = next_pos;
            }
        }
        params.state.drag_last_screen_pos = params.state.cursor_pos;
        return;
    }

    if let Ok((_, mut node, _, _, _, physics, _, _)) = params.node_query.get_mut(entity) {
        if let Some(mut physics) = physics {
            // Hard Grab: Move both current and target.
            physics.target_position += delta;
            physics.current_position += delta;
            physics.velocity = Vec2::ZERO; // Reset velocity to avoid spring fighting.

            // Write visual position directly: physics early-outs when settled
            // (which a hard grab produces), so the UI node must be synced here.
            node.left = Val::Px(physics.current_position.x);
            node.top = Val::Px(physics.current_position.y);
        } else {
            // Fallback for nodes without physics.
            if let Val::Px(ref mut x) = node.left {
                *x += delta.x;
            }
            if let Val::Px(ref mut y) = node.top {
                *y += delta.y;
            }
        }
    }

    // Update last screen position for next frame's delta computation.
    params.state.drag_last_screen_pos = params.state.cursor_pos;
}
