use bevy::prelude::*;

use super::{
    node_drag::handle_dragging_node,
    pan_zoom::{
        LONG_PRESS_MAX_FRAME_DT_SECS, check_interaction_end, check_pan_start, handle_edge_pan,
        handle_graph_pan, handle_long_press_check, handle_zoom, is_cursor_in_hud_zone,
        is_overlay_or_scroll_blocking, update_drag_pos,
    },
    params::GraphInteractions,
    state::InteractionMode,
    wiring::{handle_dragging_wire, handle_port_click, handle_wiring_pending},
};
use crate::{
    audio::graph::{AudioGraph, NodeId},
    ui::{
        interactions::{
            node::{check_node_click, check_node_hover, is_ui_button_blocking_graph_click},
            port::check_port_interactions,
            wire::check_wire_click,
        },
        widgets::Selected,
    },
};

pub(super) const BACKGROUND_TAP_MAX_DURATION_SECS: f64 = 0.35;
const BACKGROUND_TAP_MAX_DISTANCE_PX: f32 = 8.0;
const DOUBLE_TAP_WINDOW_SECS: f64 = 0.36;

/// Main system handling all graph interactions (clicking, dragging, wiring).
pub fn handle_interactions(mut params: GraphInteractions, mut graph: ResMut<AudioGraph>) {
    // Update Drag Pos shared logic (First, to get accurate cursor for Zoom)
    update_drag_pos(&mut params);

    handle_zoom(&mut params);

    if matches!(params.state.mode, InteractionMode::Idle) {
        handle_idle_interaction(&mut params, &mut graph);
        if !matches!(params.state.mode, InteractionMode::Idle) && !check_interaction_end(&params) {
            handle_edge_pan(&mut params);
            return;
        }
    }

    match params.state.mode.clone() {
        InteractionMode::Idle => {}
        InteractionMode::Panning => {
            if check_interaction_end(&params) {
                let elapsed = params.state.drag_start_time
                    + params
                        .time
                        .delta_secs_f64()
                        .clamp(0.0, LONG_PRESS_MAX_FRAME_DT_SECS);
                let is_tap = (0.0..=BACKGROUND_TAP_MAX_DURATION_SECS).contains(&elapsed)
                    && params.state.drag_start_screen_pos.is_some_and(|start| {
                        start.distance(params.state.cursor_pos) <= BACKGROUND_TAP_MAX_DISTANCE_PX
                    });
                if is_tap {
                    for selected_entity in params.selected_query.iter() {
                        params.commands.entity(selected_entity).remove::<Selected>();
                    }
                    let now = params.time.elapsed_secs_f64();
                    let is_double_tap = params
                        .state
                        .last_bg_tap_secs
                        .is_some_and(|prev| now - prev <= DOUBLE_TAP_WINDOW_SECS);
                    if is_double_tap {
                        params.state.last_bg_tap_secs = None;
                        super::pan_zoom::restore_overview_zoom(&mut params);
                    } else {
                        params.state.last_bg_tap_secs = Some(now);
                    }
                }
                params.state.mode = InteractionMode::Idle;
                params.state.drag_start_screen_pos = None;
                params.state.drag_start_time = 0.0;
                params.state.press_hold_frames = 0;
                params.state.long_press_frames = 0;
            } else {
                handle_graph_pan(&mut params);
                handle_long_press_check(&mut params);
            }
        }
        InteractionMode::BoxSelecting {
            start_screen,
            additive,
        } => {
            update_marquee_selection(&mut params, start_screen, additive);
            if check_interaction_end(&params) {
                let is_tap = start_screen.distance(params.state.cursor_pos)
                    <= BACKGROUND_TAP_MAX_DISTANCE_PX;
                if is_tap && !additive {
                    for selected_entity in params.selected_query.iter() {
                        params.commands.entity(selected_entity).remove::<Selected>();
                    }
                }
                params.state.mode = InteractionMode::Idle;
                params.state.marquee_base_selection.clear();
                params.state.drag_start_screen_pos = None;
                params.state.drag_start_time = 0.0;
                params.state.press_hold_frames = 0;
            }
        }
        InteractionMode::DraggingNode(entity) => {
            handle_dragging_node(&mut params, &mut graph, entity);
        }
        InteractionMode::DraggingWire {
            source_node,
            source_pin,
            source_entity,
        } => handle_dragging_wire(
            &mut params,
            &mut graph,
            source_node,
            source_pin,
            source_entity,
        ),
        InteractionMode::WiringPending {
            source_node,
            source_pin,
            source_entity,
        } => handle_wiring_pending(
            &mut params,
            &mut graph,
            source_node,
            source_pin,
            source_entity,
        ),
        InteractionMode::ManipulatingWidget(_) => {
            if check_interaction_end(&params) {
                params.state.mode = InteractionMode::Idle;
            }
        }
    }

    handle_edge_pan(&mut params);
}

/// Opens the context menu at the current cursor position with the given context.
fn open_context_menu(
    params: &mut GraphInteractions,
    context: crate::ui::context_menu::MenuContext,
) {
    #[cfg(feature = "std")]
    params
        .commands
        .queue(crate::ui::top_panel::close_top_panel_dropdowns);
    if let Some(state) = params.context_menu_state.as_mut() {
        state.is_open = true;
        state.position = params.state.cursor_pos;
        state.world_position = params.state.cursor_world_pos;
        state.context = context;
        state.search_query.clear();
    }
}

/// Handles left-click interactions: port clicks, node selection, and wire deselection.
/// Returns `true` if the click was handled and no further processing is needed.
fn handle_left_click(params: &mut GraphInteractions, graph: &mut AudioGraph) -> bool {
    let cursor_world = params.state.cursor_world_pos;
    trace!(
        "Click Detected! Screen: {:?}, World: {:?}",
        params.state.cursor_pos, cursor_world
    );

    if let Some((node_id, pin, entity, pos)) = check_port_interactions(params) {
        trace!(
            "Port Clicked! Node: {:?}, Pin: {:?}, PortWorldPos: {:?}",
            node_id, pin, pos
        );
        handle_port_click(params, graph, node_id, pin, entity);
        return true;
    }
    trace!("No Port Clicked. Checking Node Click...");

    if let Some(node_entity) = check_node_click(params) {
        let is_shift = params
            .keyboard
            .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        let already_selected = params.selected_query.contains(node_entity);
        let has_multi_selection = params.selected_query.iter().nth(1).is_some();

        params.state.shift_deselect_on_tap = if is_shift && already_selected {
            Some(node_entity)
        } else {
            None
        };

        // Keep existing multi-selection intact when Shift-clicking or dragging an already-selected node.
        if !(is_shift || already_selected && has_multi_selection) {
            for selected_entity in params.selected_query.iter() {
                if selected_entity != node_entity {
                    params.commands.entity(selected_entity).remove::<Selected>();
                }
            }
        }
        if !already_selected {
            params.commands.entity(node_entity).insert(Selected);
        }

        params.state.drag_initial_positions.clear();
        for (ent, node, _, _, _, phys, nid, _) in params.node_query.iter() {
            if ent == node_entity
                || (is_shift || already_selected) && params.selected_query.contains(ent)
            {
                let pos = phys.map_or_else(
                    || {
                        let lx = match node.left {
                            Val::Px(v) => v,
                            _ => 0.0,
                        };
                        let ty = match node.top {
                            Val::Px(v) => v,
                            _ => 0.0,
                        };
                        Vec2::new(lx, ty)
                    },
                    |p| p.current_position,
                );
                params.state.drag_initial_positions.push((*nid, pos));
            }
        }

        params.state.mode = InteractionMode::DraggingNode(node_entity);
        params.state.dragging_node = Some(node_entity);
        params.state.drag_last_pos = params.state.drag_current_pos;
        params.state.drag_last_screen_pos = params.state.cursor_pos;
        params.state.drag_start_screen_pos = Some(params.state.cursor_pos);
        params.state.drag_start_time = 0.0;
        params.state.long_press_frames = 0;
        params.state.drag_start_mouse = params.state.drag_current_pos;
        params.state.press_hold_frames = 0;
        return true;
    }

    false
}

/// Handles right-click context menu for ports, nodes, wires, or global canvas (node/port before background wire).
fn handle_right_click_context_menu(params: &mut GraphInteractions) {
    trace!("Right Click Detected at {:?}", params.state.cursor_pos);

    if let Some((node_id, pin, entity, _)) = check_port_interactions(params) {
        trace!("Right Clicked on Port {:?} of Node {:?}", pin, node_id);
        open_context_menu(
            params,
            crate::ui::context_menu::MenuContext::Port {
                node_id,
                pin,
                entity,
            },
        );
        return;
    }

    if let Some(node_entity) = check_node_hover(params) {
        trace!("Right Clicked on Node {:?}", node_entity);
        if let Ok(module_type) = params.module_type_query.get(node_entity) {
            let node_id = if let Ok((_, _, _, _, _, _, nid, _)) = params.node_query.get(node_entity)
            {
                *nid
            } else {
                NodeId(uuid::Uuid::nil())
            };

            if let Some(module) = params.registry.as_ref().and_then(|r| r.get(&module_type.0)) {
                open_context_menu(
                    params,
                    crate::ui::context_menu::MenuContext::Node {
                        node_id,
                        entity: node_entity,
                        name: module.name().to_string(),
                        description: module.documentation().to_string(),
                    },
                );
                return;
            }
        }
    }

    if let Some(wire_entity) = check_wire_click(params) {
        trace!("Right Clicked on Wire {:?}", wire_entity);
        open_context_menu(
            params,
            crate::ui::context_menu::MenuContext::Wire {
                entity: wire_entity,
            },
        );
        return;
    }

    open_context_menu(params, crate::ui::context_menu::MenuContext::Global);
}

pub fn handle_idle_interaction(params: &mut GraphInteractions, graph: &mut AudioGraph) {
    if is_overlay_or_scroll_blocking(params) || params.touches.iter().nth(1).is_some() {
        return;
    }

    if params.state.just_connected {
        params.state.just_connected = false;
        return;
    }

    let left_or_touch_pressed =
        params.mouse_button.just_pressed(MouseButton::Left) || params.touches.any_just_pressed();
    let right_pressed = params.mouse_button.just_pressed(MouseButton::Right);

    // Block clicks/right-clicks over fixed HUD zones (TopPanel, FileBrowser, Keys, Minimap, ZoomHUD, SelectionBar).
    if (left_or_touch_pressed || right_pressed)
        && is_cursor_in_hud_zone(params, params.state.cursor_pos)
    {
        return;
    }

    // Never let a click on an interactive UI button (e.g. CollapseToggle `-`/`+`,
    // node micro-action pills, or HUD buttons) fall through into wire selection,
    // port pickup, node drag, or canvas pan.
    if left_or_touch_pressed && is_ui_button_blocking_graph_click(params) {
        return;
    }

    // 1. Handle left click on ports and nodes first (before background wires), yielding to Space+Left-Drag pan.
    let space_pan_pressed = params
        .keyboard
        .pressed(crate::ui::keybindings::CANVAS_PAN_MODIFIER_KEY)
        && params.mouse_button.just_pressed(MouseButton::Left);
    if left_or_touch_pressed && !space_pan_pressed && handle_left_click(params, graph) {
        params.state.selected_wire = None;
        return;
    }

    // 2. Check wire click (select wire without simultaneously triggering canvas pan or marquee).
    if left_or_touch_pressed && !space_pan_pressed {
        if let Some(wire_entity) = check_wire_click(params) {
            params.state.selected_wire = Some(wire_entity);
            return;
        }
        params.state.selected_wire = None;
    }

    // 3. Marquee box-select (Shift+Left-Drag or active BoxSelect tool) or Canvas Pan start
    if check_pan_start(params) {
        let is_middle = params.mouse_button.just_pressed(MouseButton::Middle) || space_pan_pressed;
        let is_shift = params
            .keyboard
            .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        let box_tool =
            crate::ui::theme::CanvasToolMode::resolve(params.tool_and_theme.0.as_deref())
                .is_box_select();
        if !is_middle && (is_shift || box_tool) {
            params.state.marquee_base_selection = if is_shift {
                params.selected_query.iter().collect()
            } else {
                for ent in params.selected_query.iter() {
                    params.commands.entity(ent).remove::<Selected>();
                }
                Vec::new()
            };
            params.state.mode = InteractionMode::BoxSelecting {
                start_screen: params.state.cursor_pos,
                additive: is_shift,
            };
            params.state.drag_start_screen_pos = Some(params.state.cursor_pos);
            params.state.drag_start_time = 0.0;
            params.state.long_press_frames = 0;
            params.state.press_hold_frames = 0;
            return;
        }
        params.state.mode = InteractionMode::Panning;
        params.state.drag_start_time = 0.0;
        params.state.long_press_frames = 0;
        params.state.drag_start_mouse = params.state.drag_current_pos;
        params.state.drag_last_pos = params.state.drag_current_pos;
        params.state.drag_start_screen_pos = Some(params.state.cursor_pos);
        params.state.press_hold_frames = 0;
        return;
    }

    // 4. Context menu (right click)
    if params.mouse_button.just_pressed(MouseButton::Right) {
        handle_right_click_context_menu(params);
    }
}

const FALLBACK_MARQUEE_NODE_SIZE: Vec2 = Vec2::new(200.0, 110.0);
const MIN_MARQUEE_ZOOM: f32 = 0.05;

fn update_marquee_selection(params: &mut GraphInteractions, start_screen: Vec2, additive: bool) {
    let cur = params.state.cursor_pos;
    if start_screen.distance(cur) <= BACKGROUND_TAP_MAX_DISTANCE_PX * 0.5 {
        return;
    }
    let marquee = Rect::from_corners(start_screen, cur);
    let zoom = params.state.zoom_level.max(MIN_MARQUEE_ZOOM);
    let world_pan = params
        .world_query
        .iter()
        .next()
        .map_or(Vec2::ZERO, |(n, _, _)| {
            let lx = match n.left {
                Val::Px(v) => v,
                _ => 0.0,
            };
            let ty = match n.top {
                Val::Px(v) => v,
                _ => 0.0,
            };
            Vec2::new(lx, ty)
        });

    for (ent, node, _, computed, _, phys, _, _) in params.node_query.iter() {
        let pos = phys.map_or_else(
            || {
                let lx = match node.left {
                    Val::Px(v) => v,
                    _ => 0.0,
                };
                let ty = match node.top {
                    Val::Px(v) => v,
                    _ => 0.0,
                };
                Vec2::new(lx, ty)
            },
            |p| p.current_position,
        );
        let screen_tl = (world_pan + pos) * zoom;
        let screen_size = computed.map_or(FALLBACK_MARQUEE_NODE_SIZE * zoom, |cn| {
            let logical = cn.size() * cn.inverse_scale_factor;
            if logical.x > 4.0 && logical.y > 4.0 {
                logical
            } else {
                FALLBACK_MARQUEE_NODE_SIZE * zoom
            }
        });
        let node_rect = Rect::from_corners(screen_tl, screen_tl + screen_size);
        let intersects = !marquee.intersect(node_rect).is_empty();
        let in_base = additive && params.state.marquee_base_selection.contains(&ent);
        let should_select = intersects || in_base;
        let is_sel = params.selected_query.contains(ent);
        if should_select && !is_sel {
            params.commands.entity(ent).insert(Selected);
        } else if !should_select && is_sel {
            params.commands.entity(ent).remove::<Selected>();
        }
    }
}

/// Subtle warm phosphor amber halo cast around selected module cards in Dark mode.
const DARK_SELECTED_PHOSPHOR_GLOW: Color = Color::srgba(0.961, 0.812, 0.345, 0.24);
const DARK_SELECTED_GLOW_BLUR_PX: f32 = 14.0;
const DARK_SELECTED_GLOW_SPREAD_PX: f32 = 1.5;
/// Subtle physical grounding shadow for active, non-selected module cards.
const DARK_ACTIVE_CARD_SHADOW: Color = Color::srgba(0.0, 0.0, 0.0, 0.42);
const LIGHT_ACTIVE_CARD_SHADOW: Color = Color::srgba(0.08, 0.10, 0.14, 0.14);
const LIGHT_SELECTED_CARD_SHADOW: Color = Color::srgba(0.08, 0.10, 0.14, 0.28);
const ACTIVE_CARD_SHADOW_OFFSET_Y_PX: f32 = 4.0;
const ACTIVE_CARD_SHADOW_BLUR_PX: f32 = 10.0;
const ACTIVE_CARD_SHADOW_SPREAD_PX: f32 = 0.0;

/// Updates the visual selection state of nodes honoring Dark/Light theme and `NodeBypassed`.
pub fn update_selection_visuals(mut params: GraphInteractions) {
    let mode = crate::ui::theme::WorkspaceThemeMode::resolve(params.tool_and_theme.1.as_deref());
    let palette = mode.palette();
    let is_dark = mode.is_dark();
    for (ent, mut border, is_selected, is_bypassed, shadow_opt) in &mut params.node_visual_query {
        let target = if is_bypassed {
            palette.bypassed_border
        } else if is_selected {
            palette.selected_border
        } else {
            palette.chassis_border
        };
        let expected = BorderColor::from(target);
        if *border != expected {
            *border = expected;
        }
        if is_bypassed {
            if shadow_opt.is_some() {
                params.commands.entity(ent).remove::<BoxShadow>();
            }
            continue;
        }
        let shadow_style = if is_selected && is_dark {
            ShadowStyle {
                color: DARK_SELECTED_PHOSPHOR_GLOW,
                x_offset: Val::Px(0.0),
                y_offset: Val::Px(0.0),
                spread_radius: Val::Px(DARK_SELECTED_GLOW_SPREAD_PX),
                blur_radius: Val::Px(DARK_SELECTED_GLOW_BLUR_PX),
            }
        } else {
            ShadowStyle {
                color: if is_dark {
                    DARK_ACTIVE_CARD_SHADOW
                } else if is_selected {
                    LIGHT_SELECTED_CARD_SHADOW
                } else {
                    LIGHT_ACTIVE_CARD_SHADOW
                },
                x_offset: Val::Px(0.0),
                y_offset: Val::Px(ACTIVE_CARD_SHADOW_OFFSET_Y_PX),
                spread_radius: Val::Px(ACTIVE_CARD_SHADOW_SPREAD_PX),
                blur_radius: Val::Px(ACTIVE_CARD_SHADOW_BLUR_PX),
            }
        };
        match shadow_opt {
            Some(mut existing) => {
                if existing.0.first() != Some(&shadow_style) || existing.0.len() != 1 {
                    existing.0.clear();
                    existing.0.push(shadow_style);
                }
            }
            None => {
                params
                    .commands
                    .entity(ent)
                    .insert(BoxShadow(vec![shadow_style]));
            }
        }
    }
}
