use bevy::prelude::*;

use super::{
    connection_rules::{
        ConnectionRejectionReason, post_connection_status_toast, validate_directed_port_types,
    },
    pan_zoom::check_interaction_end,
    params::GraphInteractions,
    state::InteractionMode,
};
use crate::{
    audio::graph::{AudioGraph, NodeId},
    ui::interactions::port::update_hovered_port,
};

/// Wire tap threshold in screen pixels.
const WIRE_TAP_THRESHOLD: f32 = 10.0;

pub fn handle_dragging_wire(
    params: &mut GraphInteractions,
    graph: &mut AudioGraph,
    source_node: NodeId,
    source_pin: String,
    source_entity: Entity,
) {
    // Update Hover Snap
    update_hovered_port(params, &source_node, &source_pin);

    let current_dist = if let Some(start_screen) = params.state.drag_start_screen_pos {
        start_screen.distance(params.state.cursor_pos)
    } else {
        params
            .state
            .drag_start_mouse
            .distance(params.state.drag_current_pos)
    };
    if current_dist >= WIRE_TAP_THRESHOLD && params.state.drag_start_screen_pos.is_some() {
        // Once the cursor has moved beyond the tap threshold during a drag,
        // latch a far sentinel so dragging away and back to the same port
        // is still recognized as a drag-and-drop replug on release.
        params.state.drag_start_screen_pos = Some(Vec2::splat(f32::MAX / 2.0));
    }

    // Check for Release
    if check_interaction_end(params) {
        // Check distance for "Tap" (Pickup vs Drag in screen pixels)
        let dist = if let Some(start_screen) = params.state.drag_start_screen_pos {
            start_screen.distance(params.state.cursor_pos)
        } else {
            params
                .state
                .drag_start_mouse
                .distance(params.state.drag_current_pos)
        };

        if dist < WIRE_TAP_THRESHOLD {
            // Tap threshold -> Entering WiringPending (Sticky)

            params.state.mode = InteractionMode::WiringPending {
                source_node,
                source_pin,
                source_entity,
            };
        } else {
            // Dragged -> Try to connect
            let connected =
                attempt_connection(params, graph, &source_node, &source_pin, source_entity);
            params.state.mode = InteractionMode::Idle;
            params.state.hovered_port = None;
            params.state.hovered_invalid_port = None;
            params.state.detached_port = None;
            params.state.just_connected = connected;
            params.state.drag_start_screen_pos = None;
        }
    }
}

pub fn handle_wiring_pending(
    params: &mut GraphInteractions,
    graph: &mut AudioGraph,
    source_node: NodeId,
    source_pin: String,
    source_entity: Entity,
) {
    if params.keyboard.just_pressed(KeyCode::Escape)
        || params.mouse_button.just_pressed(MouseButton::Right)
    {
        params.state.mode = InteractionMode::Idle;
        params.state.hovered_port = None;
        params.state.hovered_invalid_port = None;
        params.state.detached_port = None;
        params.state.drag_start_screen_pos = None;
        return;
    }

    // Allow two-finger pinch-zoom / pan on touchscreens without cancelling the picked-up cable!
    if params.touches.iter().nth(1).is_some() {
        super::pan_zoom::handle_zoom(params);
        return;
    }

    // Update Hover Snap (Crucial for Tap-to-Connect)
    update_hovered_port(params, &source_node, &source_pin);

    // Waiting for next click to complete connection.
    // If Click anywhere:
    let clicked =
        params.mouse_button.just_pressed(MouseButton::Left) || params.touches.any_just_pressed();
    if clicked {
        info!("handle_wiring_pending: Click Detected. Attempting connection...");
        // Check if valid target
        if attempt_connection(params, graph, &source_node, &source_pin, source_entity) {
            info!("handle_wiring_pending: Connected!");
            params.state.mode = InteractionMode::Idle;
            params.state.hovered_invalid_port = None;
            params.state.detached_port = None;
            params.state.just_connected = true;
        } else {
            info!("handle_wiring_pending: Connection Failed. Cancelling.");
            params.state.mode = InteractionMode::Idle;
            params.state.hovered_port = None;
            params.state.hovered_invalid_port = None;
            params.state.detached_port = None;
        }
    }
}

pub fn handle_port_click(
    params: &mut GraphInteractions,
    graph: &mut AudioGraph,
    node_id: NodeId,
    pin: String,
    entity: Entity,
) {
    info!("handle_port_click: Clicked {:?}:{}", node_id, pin);

    let input_wire = find_wire_as_input(graph, node_id, &pin);
    let output_wire = if input_wire.is_none() {
        find_wire_as_output(graph, node_id, &pin)
    } else {
        None
    };

    if let Some((src_id, src_pin)) = input_wire {
        detach_from_input_port(params, graph, node_id, &pin, src_id, &src_pin);
    } else if let Some((dst_id, dst_pin)) = output_wire {
        detach_from_output_port(params, graph, node_id, &pin, dst_id, &dst_pin);
    } else {
        info!(
            "handle_port_click: No existing wire found. Starting new wire from {:?}:{}",
            node_id, pin
        );
        params.state.detached_port = None;
        params.state.mode = InteractionMode::DraggingWire {
            source_node: node_id,
            source_pin: pin.clone(),
            source_entity: entity,
        };
        params.state.drag_start_mouse = params.state.drag_current_pos;
        params.state.drag_start_screen_pos = Some(params.state.cursor_pos);
    }

    info!(
        "handle_port_click: Complete. Mode is now {:?}",
        params.state.mode
    );
}

/// Finds a wire connected to the given node/pin as an input (target).
fn find_wire_as_input(graph: &AudioGraph, node_id: NodeId, pin: &str) -> Option<(NodeId, String)> {
    graph.wires.iter().find_map(|wire| {
        if wire.target_node == node_id && wire.target_pin == pin {
            Some((wire.source_node, wire.source_pin.clone()))
        } else {
            None
        }
    })
}

/// Finds a wire connected to the given node/pin as an output (source).
fn find_wire_as_output(graph: &AudioGraph, node_id: NodeId, pin: &str) -> Option<(NodeId, String)> {
    graph.wires.iter().find_map(|wire| {
        if wire.source_node == node_id && wire.source_pin == pin {
            Some((wire.target_node, wire.target_pin.clone()))
        } else {
            None
        }
    })
}

/// Disconnects an existing wire from an input port and starts re-dragging from the source.
fn detach_from_input_port(
    params: &mut GraphInteractions,
    graph: &mut AudioGraph,
    node_id: NodeId,
    pin: &str,
    src_id: NodeId,
    src_pin: &str,
) {
    info!(
        "handle_port_click: Detaching from Input Port. Disconnect {:?}->{:?}",
        src_id, node_id
    );
    disconnect_wire(params, graph, src_id, src_pin, node_id, pin);

    let mut source_entity = Entity::PLACEHOLDER;
    for (e, _, p, ..) in params.port_query.iter() {
        if p.node_id == src_id && p.pin_id == src_pin {
            source_entity = e;
            break;
        }
    }

    params.state.detached_port = Some((node_id, pin.to_string()));
    params.state.mode = InteractionMode::DraggingWire {
        source_node: src_id,
        source_pin: src_pin.to_string(),
        source_entity,
    };
    params.state.drag_start_mouse = params.state.drag_current_pos;
    params.state.drag_start_screen_pos = Some(params.state.cursor_pos);
}

/// Disconnects an existing wire from an output port and starts re-dragging from the target.
fn detach_from_output_port(
    params: &mut GraphInteractions,
    graph: &mut AudioGraph,
    node_id: NodeId,
    pin: &str,
    dst_id: NodeId,
    dst_pin: &str,
) {
    info!(
        "handle_port_click: Detaching from Output Port. Disconnect {:?}->{:?}",
        node_id, dst_id
    );
    disconnect_wire(params, graph, node_id, pin, dst_id, dst_pin);

    let mut target_entity = Entity::PLACEHOLDER;
    for (e, _, p, ..) in params.port_query.iter() {
        if p.node_id == dst_id && p.pin_id == dst_pin {
            target_entity = e;
            break;
        }
    }

    params.state.detached_port = Some((node_id, pin.to_string()));
    params.state.mode = InteractionMode::DraggingWire {
        source_node: dst_id,
        source_pin: dst_pin.to_string(),
        source_entity: target_entity,
    };
    params.state.drag_start_mouse = params.state.drag_current_pos;
    params.state.drag_start_screen_pos = Some(params.state.cursor_pos);
}

/// Disconnects a wire, using undo if available, otherwise direct removal.
fn disconnect_wire(
    params: &mut GraphInteractions,
    graph: &mut AudioGraph,
    src_id: NodeId,
    src_pin: &str,
    dst_id: NodeId,
    dst_pin: &str,
) {
    if params.undo_stack.is_some() {
        let cmd = crate::ui::undo::RemoveConnectionCommand::new(
            src_id,
            src_pin.to_string(),
            dst_id,
            dst_pin.to_string(),
        );
        params.commands.queue(Box::new(move |world: &mut World| {
            world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                stack.push(cmd, world);
            });
        }));
    } else {
        crate::ui::ui_actions::remove_connection(
            graph,
            &mut params.tonarack_state,
            &src_id,
            src_pin,
            &dst_id,
            dst_pin,
        );
        let wire = crate::audio::graph::Wire {
            source_node: src_id,
            source_pin: src_pin.to_string(),
            target_node: dst_id,
            target_pin: dst_pin.to_string(),
        };
        params.commands.queue(Box::new(move |world: &mut World| {
            world.write_message(crate::audio::graph::WireDisconnected(wire));
        }));
    }
}

/// Validates source and destination port types and self-feedback eligibility against SSOT rules.
fn validate_connection_types(
    params: &GraphInteractions,
    src: &NodeId,
    src_p: &str,
    dst: &NodeId,
    dst_p: &str,
) -> Result<(), ConnectionRejectionReason> {
    let mut src_def = None;
    let mut dst_def = None;
    for (id, def) in params.definition_query.iter() {
        if id == src {
            src_def = Some(&def.0);
        }
        if id == dst {
            dst_def = Some(&def.0);
        }
    }

    if let (Some(s_def), Some(d_def)) = (src_def, dst_def) {
        let Some(s) = s_def.outputs.iter().find(|p| p.name == src_p) else {
            return Err(ConnectionRejectionReason::UnknownPort {
                pin: src_p.to_string(),
            });
        };
        let Some(d) = d_def.inputs.iter().find(|p| p.name == dst_p) else {
            return Err(ConnectionRejectionReason::UnknownPort {
                pin: dst_p.to_string(),
            });
        };
        validate_directed_port_types(*src, src_p, &s.data_types, *dst, dst_p, &d.data_types)?;
    } else if *src == *dst {
        let src_type = params
            .port_query
            .iter()
            .find_map(|(_, _, p, ..)| {
                (p.node_id == *src && p.pin_id == src_p).then_some(p.data_type)
            })
            .unwrap_or(crate::audio::graph::DataType::Control);
        let dst_type = params
            .port_query
            .iter()
            .find_map(|(_, _, p, ..)| {
                (p.node_id == *dst && p.pin_id == dst_p).then_some(p.data_type)
            })
            .unwrap_or(crate::audio::graph::DataType::Control);
        validate_directed_port_types(*src, src_p, &[src_type], *dst, dst_p, &[dst_type])?;
    }
    Ok(())
}

pub fn attempt_connection(
    params: &mut GraphInteractions,
    graph: &mut AudioGraph,
    source: &NodeId,
    source_pin: &str,
    _: Entity,
) -> bool {
    info!("attempt_connection: Source={:?}/{:?}", source, source_pin);
    let mut is_source_input = false;
    for (_, _, port, ..) in params.port_query.iter() {
        if port.node_id == *source && port.pin_id == source_pin {
            is_source_input = port.is_input;
            break;
        }
    }
    info!("attempt_connection: is_source_input={}", is_source_input);

    let Some((target_node, target_pin)) = params.state.hovered_port.clone() else {
        if let Some(invalid) = params.state.hovered_invalid_port.take() {
            let msg = invalid.reason.ui_message();
            warn!(
                "Connection rejected ({:?}:{} -> {:?}:{}): {msg}",
                source, source_pin, invalid.node_id, invalid.pin_id
            );
            post_connection_status_toast(&mut params.commands, msg);
        } else {
            info!("attempt_connection: No hovered port!");
        }
        return false;
    };

    info!(
        "attempt_connection: Hovered Target={:?}/{:?}",
        target_node, target_pin
    );
    let (src, src_p, dst, dst_p) = if is_source_input {
        (&target_node, target_pin.as_str(), source, source_pin)
    } else {
        (source, source_pin, &target_node, target_pin.as_str())
    };

    if *src == *dst && src_p == dst_p {
        let msg = ConnectionRejectionReason::SamePort.ui_message();
        warn!("Connection rejected: {msg}");
        post_connection_status_toast(&mut params.commands, msg);
        return false;
    }

    if graph.wires.iter().any(|w| {
        w.source_node == *src
            && w.source_pin == src_p
            && w.target_node == *dst
            && w.target_pin == dst_p
    }) {
        let msg = ConnectionRejectionReason::DuplicateWire.ui_message();
        warn!("Connection rejected: {msg}");
        post_connection_status_toast(&mut params.commands, msg);
        return false;
    }

    if let Err(reason) = validate_connection_types(params, src, src_p, dst, dst_p) {
        let msg = reason.ui_message();
        warn!("Connection rejected ({src:?}:{src_p} -> {dst:?}:{dst_p}): {msg}");
        post_connection_status_toast(&mut params.commands, msg);
        return false;
    }

    info!(
        "attempt_connection: Spawning {:?}/{:?} -> {:?}/{:?}",
        src, src_p, dst, dst_p
    );

    if params.undo_stack.is_some() {
        let cmd = crate::ui::undo::AddConnectionCommand::new(
            *src,
            src_p.to_string(),
            *dst,
            dst_p.to_string(),
        );
        params.commands.queue(Box::new(move |world: &mut World| {
            world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                stack.push(cmd, world);
            });
        }));
    } else {
        let mut displaced: Vec<crate::audio::graph::Wire> = graph
            .wires
            .iter()
            .filter(|w| {
                (w.target_node == *dst && w.target_pin == dst_p)
                    || (w.source_node == *src && w.source_pin == src_p)
            })
            .cloned()
            .collect();
        if let Some(replaced) = crate::ui::ui_actions::spawn_connection(
            graph,
            &mut params.tonarack_state,
            *src,
            src_p.to_string(),
            *dst,
            dst_p.to_string(),
        ) && !displaced.contains(&replaced)
        {
            displaced.push(replaced);
        }
        for old_wire in displaced {
            params.commands.queue(Box::new(move |world: &mut World| {
                world.write_message(crate::audio::graph::WireDisconnected(old_wire));
            }));
        }
        let wire = crate::audio::graph::Wire {
            source_node: *src,
            source_pin: src_p.to_string(),
            target_node: *dst,
            target_pin: dst_p.to_string(),
        };
        params.commands.queue(Box::new(move |world: &mut World| {
            world.write_message(crate::audio::graph::WireConnected(wire));
        }));
    }
    true
}
