use bevy::prelude::*;

use crate::{
    audio::{backend::AudioBackend, graph::DataValue},
    core::{events::AppEvent, state::TonaRackState},
};

/// Processes user interaction events and updates the central state.
pub fn handle_app_events(
    mut commands: Commands,
    mut events: MessageReader<AppEvent>,
    mut state: ResMut<TonaRackState>,
    mut graph: ResMut<crate::audio::graph::AudioGraph>,
    backend: Res<AudioBackend>,
    sync_state: Option<Res<crate::audio::backend::SyncState>>,
    q_timeline: Query<
        Entity,
        With<vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState>,
    >,
) {
    use crate::audio::graph::NodeId;
    for event in events.read() {
        match event {
            AppEvent::TrackFreezeToggle {
                track_id,
                freeze: _,
            } => {
                handle_track_freeze(&mut commands, &q_timeline, *track_id);
            }
            AppEvent::ParameterChange {
                node_id,
                param_name,
                value,
            } => {
                handle_parameter_change(
                    NodeId(*node_id),
                    param_name,
                    *value,
                    &mut state,
                    &backend,
                    sync_state.as_deref(),
                );
            }
            AppEvent::ParameterStringChange {
                node_id,
                param_name,
                value,
            } => {
                handle_parameter_string_change(
                    &mut commands,
                    NodeId(*node_id),
                    param_name,
                    value,
                    &mut state,
                    &backend,
                    sync_state.as_deref(),
                );
            }
            AppEvent::WireConnection {
                src_node,
                src_port,
                dst_node,
                dst_port,
            } => {
                handle_wire_connection(
                    NodeId(*src_node),
                    src_port,
                    NodeId(*dst_node),
                    dst_port,
                    &mut state,
                    &mut graph,
                );
            }
            AppEvent::WireDisconnection {
                src_node,
                src_port,
                dst_node,
                dst_port,
            } => {
                handle_wire_disconnection(
                    NodeId(*src_node),
                    src_port,
                    NodeId(*dst_node),
                    dst_port,
                    &mut state,
                    &mut graph,
                );
            }
            _ => {}
        }
    }
}

fn handle_track_freeze(
    commands: &mut Commands,
    q_timeline: &Query<
        Entity,
        With<vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState>,
    >,
    track_id: usize,
) {
    if let Some(timeline_ent) = q_timeline.iter().next() {
        commands.entity(timeline_ent).trigger(move |entity| {
            vut_audio::widgets::arrangement_timeline::events::FreezeTrack {
                track_index: track_id,
                target: entity,
            }
        });
    }
}

fn handle_parameter_change(
    node_id: crate::audio::graph::NodeId,
    param_name: &str,
    value: f32,
    state: &mut ResMut<TonaRackState>,
    backend: &Res<AudioBackend>,
    sync_state: Option<&crate::audio::backend::SyncState>,
) {
    let param_idx = if let Some(node_data) = state.nodes.get_mut(&node_id.0) {
        let idx = node_data.state.parameter_index(param_name);
        if let Some(fast_idx) = idx {
            node_data.state.set_parameter_fast(fast_idx, value);
        } else {
            node_data
                .state
                .set_parameter(param_name, DataValue::Control(value));
        }
        debug!(
            "State updated: Node {:?} param '{}' -> {}",
            node_id, param_name, value
        );
        idx
    } else {
        warn!(
            "Attempted to update parameter on non-existent node: {:?}",
            node_id
        );
        None
    };

    let should_send = if let Some(sync) = sync_state {
        sync.spawned_nodes.contains(&node_id)
    } else {
        true
    };

    if should_send {
        let cmd = match param_idx {
            Some(idx) => {
                crate::audio::backend::AudioCommand::UpdateParamIndexed(node_id.into(), idx, value)
            }
            None => crate::audio::backend::AudioCommand::UpdateParam(
                node_id.into(),
                param_name.to_string().into(),
                value,
            ),
        };
        if let Err(e) = backend.command_sender.try_send(cmd) {
            error!("Failed to send parameter update (queue full?): {:?}", e);
        }
    }
}

fn handle_parameter_string_change(
    commands: &mut Commands,
    node_id: crate::audio::graph::NodeId,
    param_name: &str,
    value: &str,
    state: &mut ResMut<TonaRackState>,
    backend: &Res<AudioBackend>,
    sync_state: Option<&crate::audio::backend::SyncState>,
) {
    if let Some(node_data) = state.nodes.get_mut(&node_id.0) {
        node_data.state.set_string_parameter(param_name, value);
        debug!(
            "State updated (String): Node {:?} param '{}' -> {}",
            node_id, param_name, value
        );
    }

    #[cfg(feature = "super-nodes")]
    if matches!(param_name, "sample_path" | "ir_path") && !value.is_empty() {
        let path_str = value.to_string();
        let preview = param_name == "sample_path";
        commands.queue(move |world: &mut World| {
            if world
                .contains_resource::<bevy::ecs::message::Messages<crate::modules::sampler::LoadSampleFromPath>>()
            {
                world.write_message(crate::modules::sampler::LoadSampleFromPath {
                    node_id,
                    path: path_str,
                    trigger_preview: preview,
                });
            }
        });
    }

    if param_name == audio_engine::modules::neural_amp::PARAM_MODEL_PATH && !value.is_empty() {
        let path_str = value.to_string();
        commands.queue(move |world: &mut World| {
            if world.contains_resource::<bevy::ecs::message::Messages<
                crate::modules::neural_amp::LoadNamModelFromPath,
            >>() {
                world.write_message(crate::modules::neural_amp::LoadNamModelFromPath {
                    node_id,
                    path: path_str,
                });
            }
        });
    }

    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "wasm-plugins"
    ))]
    if param_name == "wasm_path" && !value.is_empty() {
        let path_str = value.to_string();
        commands.queue(move |world: &mut World| {
            if world.contains_resource::<bevy::ecs::message::Messages<
                crate::modules::wasm_dsp::LoadWasmFromPath,
            >>() {
                world.write_message(crate::modules::wasm_dsp::LoadWasmFromPath {
                    node_id,
                    path: path_str,
                });
            }
        });
    }

    let should_send = if let Some(sync) = sync_state {
        sync.spawned_nodes.contains(&node_id)
    } else {
        true
    };

    if should_send
        && let Err(e) = backend.command_sender.try_send(
            crate::audio::backend::AudioCommand::SetStringParameter(
                node_id.into(),
                param_name.to_string().into(),
                value.to_string(),
            ),
        )
    {
        warn!("Failed to send parameter string update: {:?}", e);
    }
}

fn handle_wire_connection(
    src_node: crate::audio::graph::NodeId,
    src_port: &str,
    dst_node: crate::audio::graph::NodeId,
    dst_port: &str,
    state: &mut ResMut<TonaRackState>,
    graph: &mut ResMut<crate::audio::graph::AudioGraph>,
) {
    let replaced = graph.add_wire_returning_replaced(crate::audio::graph::Wire {
        source_node: src_node,
        source_pin: src_port.to_string(),
        target_node: dst_node,
        target_pin: dst_port.to_string(),
    });

    for old in &replaced {
        state.wires.retain(|w| {
            !(w.source_node == old.source_node.0
                && w.source_port == old.source_pin
                && w.dest_node == old.target_node.0
                && w.dest_port == old.target_pin)
        });
    }

    state.wires.push(crate::core::state::WireData {
        source_node: src_node.0,
        source_port: src_port.to_string(),
        dest_node: dst_node.0,
        dest_port: dst_port.to_string(),
        color: LinearRgba::WHITE,
    });
    debug!(
        "State updated: Connected {:?}:{} -> {:?}:{} (replaced {})",
        src_node,
        src_port,
        dst_node,
        dst_port,
        replaced.len()
    );
}

fn handle_wire_disconnection(
    src_node: crate::audio::graph::NodeId,
    src_port: &str,
    dst_node: crate::audio::graph::NodeId,
    dst_port: &str,
    state: &mut ResMut<TonaRackState>,
    graph: &mut ResMut<crate::audio::graph::AudioGraph>,
) {
    state.wires.retain(|w| {
        !(w.source_node == src_node.0
            && w.source_port == *src_port
            && w.dest_node == dst_node.0
            && w.dest_port == *dst_port)
    });

    graph.remove_wire(src_node, src_port, dst_node, dst_port);
    debug!(
        "State updated: Disconnected {:?}:{} -> {:?}:{}",
        src_node, src_port, dst_node, dst_port
    );
}

/// Handles override events for parameter interaction.
pub fn handle_parameter_interaction_events(
    mut events: MessageReader<AppEvent>,
    backend: Res<AudioBackend>,
) {
    for event in events.read() {
        match event {
            AppEvent::ParameterInteractionBegin {
                node_id,
                param_name,
            } => {
                if let Err(e) = backend.command_sender.try_send(
                    crate::audio::backend::AudioCommand::SetParameterOverride {
                        node_id: crate::audio::graph::NodeId(*node_id).into(),
                        param_name: param_name.clone().into(),
                        active: true,
                    },
                ) {
                    warn!("Failed to send interaction begin (queue full?): {:?}", e);
                }
            }
            AppEvent::ParameterInteractionEnd {
                node_id,
                param_name,
            } => {
                if let Err(e) = backend.command_sender.try_send(
                    crate::audio::backend::AudioCommand::SetParameterOverride {
                        node_id: crate::audio::graph::NodeId(*node_id).into(),
                        param_name: param_name.clone().into(),
                        active: false,
                    },
                ) {
                    warn!("Failed to send interaction end (queue full?): {:?}", e);
                }
            }
            AppEvent::CustomCommand { node_id, command } => {
                if let Err(e) = backend.command_sender.try_send(
                    crate::audio::backend::AudioCommand::SendNodeMessage(
                        crate::audio::graph::NodeId(*node_id).into(),
                        audio_engine::graph::GraphMessage::Custom(command.clone()),
                    ),
                ) {
                    warn!("Failed to send custom command: {:?}", e);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::graph::{AudioGraph, NodeId, Wire};

    #[test]
    fn wire_connection_removes_all_displaced_wires_from_tonarack_state() {
        let mut app = App::new();
        app.add_message::<AppEvent>()
            .init_resource::<TonaRackState>()
            .init_resource::<AudioGraph>()
            .init_resource::<AudioBackend>()
            .add_systems(Update, handle_app_events);

        let a = NodeId::new();
        let b = NodeId::new();
        let c = NodeId::new();
        let d = NodeId::new();

        // Connect A:out -> B:in and C:out -> D:in
        assert!(
            app.world_mut()
                .write_message(AppEvent::WireConnection {
                    src_node: a.0,
                    src_port: "out".into(),
                    dst_node: b.0,
                    dst_port: "in".into(),
                })
                .is_some()
        );
        assert!(
            app.world_mut()
                .write_message(AppEvent::WireConnection {
                    src_node: c.0,
                    src_port: "out".into(),
                    dst_node: d.0,
                    dst_port: "in".into(),
                })
                .is_some()
        );
        app.update();

        assert_eq!(app.world().resource::<TonaRackState>().wires.len(), 2);

        // Now connect A:out -> D:in, displacing BOTH previous wires.
        assert!(
            app.world_mut()
                .write_message(AppEvent::WireConnection {
                    src_node: a.0,
                    src_port: "out".into(),
                    dst_node: d.0,
                    dst_port: "in".into(),
                })
                .is_some()
        );
        app.update();

        let state = app.world().resource::<TonaRackState>();
        let graph = app.world().resource::<AudioGraph>();
        assert_eq!(graph.wires.len(), 1);
        assert_eq!(
            state.wires.len(),
            1,
            "Both displaced wires must be removed from TonaRackState.wires"
        );
        assert_eq!(state.wires[0].source_node, a.0);
        assert_eq!(state.wires[0].dest_node, d.0);
        assert_eq!(
            graph.wires[0],
            Wire {
                source_node: a,
                source_pin: "out".into(),
                target_node: d,
                target_pin: "in".into(),
            }
        );
    }
}
