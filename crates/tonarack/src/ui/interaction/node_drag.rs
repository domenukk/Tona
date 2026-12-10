use bevy::prelude::*;

use super::{pan_zoom::check_interaction_end, params::GraphInteractions, state::InteractionMode};
use crate::{audio::graph::AudioGraph, ui::interactions::node::handle_node_drag};

pub(super) const TAP_MAX_DURATION_SECS: f64 = 0.35;
const TAP_MAX_DISTANCE_PX: f32 = 6.0;
const DOUBLE_CLICK_FOCUS_WINDOW_SECS: f64 = 0.36;
const NODE_SNAP_GRID_PX: f32 = 24.0;

pub fn handle_dragging_node(
    params: &mut GraphInteractions,
    graph: &mut AudioGraph,
    entity: Entity,
) {
    if params.touches.iter().nth(1).is_some() {
        params.state.mode = InteractionMode::Panning;
        params.state.dragging_node = None;
        params.state.drag_start_screen_pos = None;
        params.state.drag_start_time = 0.0;
        params.state.press_hold_frames = 0;
        return;
    }
    if check_interaction_end(params) {
        let elapsed = params.state.drag_start_time
            + params
                .time
                .delta_secs_f64()
                .clamp(0.0, super::pan_zoom::LONG_PRESS_MAX_FRAME_DT_SECS);
        let drag_dist = params
            .state
            .drag_start_screen_pos
            .map_or(f32::MAX, |start| start.distance(params.state.cursor_pos));
        let is_tap =
            (0.0..=TAP_MAX_DURATION_SECS).contains(&elapsed) && drag_dist <= TAP_MAX_DISTANCE_PX;

        let multi_selected =
            params.selected_query.contains(entity) && params.selected_query.iter().nth(1).is_some();

        if is_dropped_in_trash(params) {
            info!("Node dropped in Trash: {:?}", entity);
            if multi_selected && params.undo_stack.is_some() {
                params
                    .commands
                    .queue(crate::ui::selection_tools::execute_remove_selected_nodes);
            } else {
                remove_node_or_despawn(params, graph, entity);
            }
        } else if is_tap {
            stabilize_node_positions(params, None);
            if params.state.shift_deselect_on_tap == Some(entity) {
                params
                    .commands
                    .entity(entity)
                    .remove::<crate::ui::widgets::Selected>();
            } else if params
                .keyboard
                .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight])
            {
                // Shift+tap added this node to multi-selection without zooming away from overview.
            } else {
                if multi_selected {
                    for sel in params.selected_query.iter() {
                        if sel != entity {
                            params
                                .commands
                                .entity(sel)
                                .remove::<crate::ui::widgets::Selected>();
                        }
                    }
                }
                let now = params.time.elapsed_secs_f64();
                let is_double_tap = params
                    .state
                    .last_node_tap
                    .is_some_and(|(prev_ent, prev_t)| {
                        prev_ent == entity && now - prev_t <= DOUBLE_CLICK_FOCUS_WINDOW_SECS
                    });
                if is_double_tap {
                    params.state.last_node_tap = None;
                    super::pan_zoom::focus_zoom_to_node(params, entity);
                } else {
                    params.state.last_node_tap = Some((entity, now));
                }
            }
        } else {
            bevy::log::debug!("Not dropped in trash. Deleted = false");
            let snap_target = if multi_selected { None } else { Some(entity) };
            stabilize_node_positions(params, snap_target);
            commit_multi_move_undo_if_needed(params);
        }

        params.state.mode = InteractionMode::Idle;
        params.state.dragging_node = None;
        params.state.drag_start_screen_pos = None;
        params.state.drag_initial_positions.clear();
        params.state.shift_deselect_on_tap = None;
        params.state.drag_start_time = 0.0;
        params.state.press_hold_frames = 0;
    } else {
        handle_node_drag(params, entity);
        super::pan_zoom::handle_long_press_check(params);
    }
}

fn is_dropped_in_trash(params: &GraphInteractions) -> bool {
    let Some((trash_gt, trash_node)) = params.trash_query.iter().next() else {
        return false;
    };
    let Some(window) = params.window_query.iter().next() else {
        return false;
    };

    let trash_pos = trash_gt.translation().truncate();
    let trash_size = trash_node.size;
    let trash_min = trash_pos - trash_size / 2.0;
    let trash_max = trash_pos + trash_size / 2.0;

    let win_w = window.width();
    let win_h = window.height();
    let cursor_screen = params.state.cursor_pos;
    let cursor_world_overlay =
        Vec2::new(cursor_screen.x - win_w / 2.0, win_h / 2.0 - cursor_screen.y);

    cursor_world_overlay.x >= trash_min.x
        && cursor_world_overlay.x <= trash_max.x
        && cursor_world_overlay.y >= trash_min.y
        && cursor_world_overlay.y <= trash_max.y
}

fn remove_node_or_despawn(params: &mut GraphInteractions, graph: &mut AudioGraph, entity: Entity) {
    let node_id = match params.node_query.get(entity) {
        Ok((_, _, _, _, _, _, node_id, _)) => *node_id,
        Err(err) => {
            warn!("Despawning dragged entity {entity:?} without NodeId: {err}");
            crate::ui::despawn_with_children(&mut params.commands, entity, &params.children_query);
            return;
        }
    };

    if params.undo_stack.is_some() {
        let module_name = match params.module_type_query.get(entity) {
            Ok(comp) => comp.0.clone(),
            Err(err) => {
                debug!("Missing ModuleTypeComponent on deleted node {entity:?}: {err}");
                "Unknown".to_string()
            }
        };
        params.commands.queue(Box::new(move |world: &mut World| {
            let world_entity = world
                .get_resource::<crate::ui::editor::GraphWorldEntity>()
                .map(|r| r.0)
                .or_else(|| {
                    world
                        .query_filtered::<Entity, With<crate::ui::editor::GraphEditorWorld>>()
                        .iter(world)
                        .next()
                });
            let cmd = crate::ui::undo::RemoveNodeCommand::new(node_id, module_name, world_entity);
            world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                stack.push(cmd, world);
            });
        }));
    } else {
        crate::ui::ui_actions::remove_node(
            &mut params.commands,
            graph,
            &mut params.tonarack_state,
            &node_id,
            Some(entity),
            &params.children_query,
        );
    }
}

fn stabilize_node_positions(params: &mut GraphInteractions, snap_entity: Option<Entity>) {
    let mut new_positions = Vec::new();

    for (node_entity, _, _, _, _, phys, id, _) in &mut params.node_query {
        if let Some(mut p) = phys {
            if snap_entity == Some(node_entity) {
                p.target_position =
                    (p.current_position / NODE_SNAP_GRID_PX).round() * NODE_SNAP_GRID_PX;
            } else {
                p.target_position = p.current_position;
            }
            p.velocity = Vec2::ZERO;
            new_positions.push((id.0, p.target_position));
        }
    }

    for (uuid, pos) in new_positions {
        if let Some(node) = params.tonarack_state.nodes.get_mut(&uuid) {
            node.position = pos;
        }
    }
}

const MIN_UNDO_MOVE_DIST_PX: f32 = 1.0;

fn commit_multi_move_undo_if_needed(params: &mut GraphInteractions) {
    if params.undo_stack.is_none() || params.state.drag_initial_positions.is_empty() {
        return;
    }
    let moves: Vec<(crate::audio::graph::NodeId, Vec2, Vec2)> = params
        .state
        .drag_initial_positions
        .iter()
        .filter_map(|&(nid, old_p)| {
            let new_p = params.tonarack_state.nodes.get(&nid.0)?.position;
            (new_p.distance(old_p) >= MIN_UNDO_MOVE_DIST_PX).then_some((nid, old_p, new_p))
        })
        .collect();
    if moves.is_empty() {
        return;
    }
    let cmd = crate::ui::selection_tools::BatchMoveNodesCommand::new(moves);
    params.commands.queue(move |world: &mut World| {
        world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
            stack.push(cmd, world);
        });
    });
}
