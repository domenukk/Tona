use std::net::UdpSocket;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::core::state::{TonaRackState, WireData};

#[derive(Resource, Debug)]
pub struct NetworkResource {
    pub socket: UdpSocket,
    pub target_addr: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub enum NetworkCommand {
    UpdateParameter {
        node_id: Uuid,
        param_idx: u32,
        value: f32,
    },
    AddNode {
        node_id: Uuid,
        node_type: String,
        position: Vec2,
    },
    RemoveNode {
        node_id: Uuid,
    },
    AddWire {
        wire: WireData,
    },
    RemoveWire {
        wire: WireData,
    },
    TransportSync {
        playing: bool,
        bpm: f32,
        position: f64,
    },
}

#[derive(Resource, Default, Debug)]
pub struct OutgoingNetworkCommands(pub Vec<NetworkCommand>);

#[derive(Resource, Default, Debug)]
pub struct IncomingNetworkCommands(pub Vec<NetworkCommand>);

pub fn send_commands(
    mut outgoing: ResMut<OutgoingNetworkCommands>,
    net: Option<Res<NetworkResource>>,
) {
    if let Some(net) = net {
        for command in outgoing.0.drain(..) {
            // NOLINT: serde_json::to_vec of an owned NetworkCommand cannot realistically fail; the send_to error is handled by the error! below.
            if let Ok(serialized) = serde_json::to_vec(&command)
                && let Err(e) = net.socket.send_to(&serialized, &net.target_addr)
            {
                error!("Failed to send network command: {:?}", e);
            }
        }
    } else {
        outgoing.0.clear();
    }
}

pub fn receive_commands(
    net: Option<Res<NetworkResource>>,
    mut incoming: ResMut<IncomingNetworkCommands>,
) {
    if let Some(net) = net {
        #[expect(
            clippy::large_stack_arrays,
            reason = "64 KiB max-UDP-datagram receive buffer is intentionally stack-allocated for the recv_from hot path"
        )]
        let mut buf = [0u8; 65535];
        loop {
            match net.socket.recv_from(&mut buf) {
                Ok((len, addr)) => {
                    if addr.to_string() == net.target_addr {
                        match serde_json::from_slice::<NetworkCommand>(&buf[..len]) {
                            Ok(command) => incoming.0.push(command),
                            Err(err) => {
                                warn!(
                                    "Failed to deserialize incoming network command from {addr} ({len} bytes): {err}"
                                );
                            }
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    break;
                }
                Err(e) => {
                    error!("Failed to receive network command: {:?}", e);
                    break;
                }
            }
        }
    }
}

pub fn apply_commands(
    mut commands: Commands,
    mut incoming: ResMut<IncomingNetworkCommands>,
    mut state: ResMut<TonaRackState>,
    mut audio_graph: ResMut<crate::audio::graph::AudioGraph>,
    registry: Res<crate::core::module::ModuleRegistry>,
    q_nodes: Query<(Entity, &crate::audio::graph::NodeId)>,
) {
    for command in incoming.0.drain(..) {
        match command {
            NetworkCommand::UpdateParameter {
                node_id,
                param_idx,
                value,
            } => {
                if let Some(node) = state.nodes.get_mut(&node_id) {
                    node.state.set_parameter_fast(param_idx, value);
                }
            }
            NetworkCommand::AddNode {
                node_id,
                node_type,
                position,
            } => {
                apply_add_node(
                    &mut commands,
                    &mut state,
                    &registry,
                    node_id,
                    &node_type,
                    position,
                );
            }
            NetworkCommand::RemoveNode { node_id } => {
                apply_remove_node(&mut commands, &mut state, &q_nodes, node_id);
            }
            NetworkCommand::AddWire { wire } => {
                state.wires.push(wire.clone());
                audio_graph.add_wire(crate::audio::graph::Wire {
                    source_node: crate::audio::graph::NodeId(wire.source_node),
                    source_pin: wire.source_port,
                    target_node: crate::audio::graph::NodeId(wire.dest_node),
                    target_pin: wire.dest_port,
                });
            }
            NetworkCommand::RemoveWire { wire } => {
                state.wires.retain(|w| *w != wire);
                audio_graph.remove_wire(
                    crate::audio::graph::NodeId(wire.source_node),
                    &wire.source_port,
                    crate::audio::graph::NodeId(wire.dest_node),
                    &wire.dest_port,
                );
            }
            NetworkCommand::TransportSync {
                playing,
                bpm,
                position,
            } => {
                apply_transport_sync(&mut state, playing, bpm, position);
            }
        }
    }
}

fn apply_add_node(
    commands: &mut Commands,
    state: &mut TonaRackState,
    registry: &crate::core::module::ModuleRegistry,
    node_id: Uuid,
    node_type: &str,
    position: Vec2,
) {
    if let Some(module) = registry.get(node_type) {
        let default_state = module.default_state();
        state.nodes.insert(
            node_id,
            crate::core::state::NodeData {
                state: default_state,
                position,
                metadata: crate::core::state::NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );

        crate::audio::node_factory::spawn_node(
            commands,
            registry,
            crate::audio::graph::NodeId(node_id),
            node_type,
            position,
            None,
            None::<std::collections::HashMap<String, f32>>,
        );
    } else {
        warn!("Unknown node type '{}'", node_type);
    }
}

fn apply_remove_node(
    commands: &mut Commands,
    state: &mut TonaRackState,
    q_nodes: &Query<(Entity, &crate::audio::graph::NodeId)>,
    node_id: Uuid,
) {
    state.nodes.remove(&node_id);
    state
        .wires
        .retain(|w| w.source_node != node_id && w.dest_node != node_id);

    for (entity, id) in q_nodes {
        if id.0 == node_id {
            commands.entity(entity).try_despawn();
            break;
        }
    }
}

fn apply_transport_sync(state: &mut TonaRackState, playing: bool, bpm: f32, position: f64) {
    #[cfg(feature = "all_nodes")]
    if let Some(boxed) = state.globals.get_mut("Timeline")
        && let Some(timeline_state) = boxed
            .as_any_mut()
            .downcast_mut::<audio_engine::modules::timeline::TimelineState>(
        )
    {
        timeline_state.playing = playing;
        timeline_state.current_tempo = bpm;
        timeline_state.current_position_beats = position;
    }
    #[cfg(not(feature = "all_nodes"))]
    {
        core::hint::black_box((state, playing, bpm, position));
        debug!("TransportSync ignored: all_nodes feature not enabled");
    }
}

#[derive(Debug)]
pub struct NetworkPlugin;

impl Plugin for NetworkPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<OutgoingNetworkCommands>()
            .init_resource::<IncomingNetworkCommands>()
            .add_systems(Update, (send_commands, receive_commands, apply_commands));
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;
    use crate::core::state::NodeState;

    #[test]
    fn test_command_serialization() {
        let cmd = NetworkCommand::UpdateParameter {
            node_id: Uuid::new_v4(),
            param_idx: 1,
            value: 0.5,
        };
        let serialized = serde_json::to_vec(&cmd).unwrap();
        let deserialized: NetworkCommand = serde_json::from_slice(&serialized).unwrap();

        match (cmd, deserialized) {
            (
                NetworkCommand::UpdateParameter {
                    node_id: id1,
                    param_idx: idx1,
                    value: v1,
                },
                NetworkCommand::UpdateParameter {
                    node_id: id2,
                    param_idx: idx2,
                    value: v2,
                },
            ) => {
                assert_eq!(id1, id2);
                assert_eq!(idx1, idx2);
                assert_eq!(v1, v2);
            }
            _ => panic!("Deserialization failed to match type"),
        }
    }

    #[test]
    fn test_apply_remove_node() {
        let mut app = App::new();
        app.init_resource::<TonaRackState>();
        app.init_resource::<IncomingNetworkCommands>();
        app.init_resource::<crate::audio::graph::AudioGraph>();
        app.init_resource::<crate::core::module::ModuleRegistry>();

        let node_id = Uuid::new_v4();

        // Add node to state
        {
            let mut state = app.world_mut().resource_mut::<TonaRackState>();
            state.nodes.insert(
                node_id,
                crate::core::state::NodeData {
                    state: Box::new(crate::core::data_model::SynthState::default()),
                    position: Vec2::ZERO,
                    metadata: crate::core::state::NodeMetadata::new(),
                    group_id: None,
                    name: None,
                },
            );
        }

        // Spawn entity to match
        app.world_mut()
            .spawn((crate::audio::graph::NodeId(node_id),));

        // Push command
        {
            let mut incoming = app.world_mut().resource_mut::<IncomingNetworkCommands>();
            incoming.0.push(NetworkCommand::RemoveNode { node_id });
        }

        // Run system
        app.add_systems(Update, apply_commands);
        app.update();

        // Check result
        let state = app.world().resource::<TonaRackState>();
        assert!(!state.nodes.contains_key(&node_id));

        // Check entity despawned
        let mut query = app
            .world_mut()
            .query::<(Entity, &crate::audio::graph::NodeId)>();
        let count = query.iter(app.world()).count();
        assert_eq!(count, 0);
    }

    #[cfg(feature = "all_nodes")]
    #[test]
    fn test_apply_transport_sync() {
        let mut app = App::new();
        app.init_resource::<TonaRackState>();
        app.init_resource::<IncomingNetworkCommands>();
        app.init_resource::<crate::audio::graph::AudioGraph>();
        app.init_resource::<crate::core::module::ModuleRegistry>();

        // Push command
        {
            let mut incoming = app.world_mut().resource_mut::<IncomingNetworkCommands>();
            incoming.0.push(NetworkCommand::TransportSync {
                playing: true,
                bpm: 140.0,
                position: 10.0,
            });
        }

        // Run system
        app.add_systems(Update, apply_commands);
        app.update();

        // Check result
        let state = app.world().resource::<TonaRackState>();
        let timeline_state = state.globals.get("Timeline").unwrap();
        let timeline_state = NodeState::as_any(timeline_state.as_ref())
            .downcast_ref::<audio_engine::modules::timeline::TimelineState>()
            .unwrap();
        assert!(timeline_state.playing);
        assert_eq!(timeline_state.current_tempo, 140.0);
        assert_eq!(timeline_state.current_position_beats, 10.0);
    }

    #[test]
    fn test_apply_update_parameter() {
        let mut app = App::new();
        app.init_resource::<TonaRackState>();
        app.init_resource::<IncomingNetworkCommands>();
        app.init_resource::<crate::audio::graph::AudioGraph>();
        app.init_resource::<crate::core::module::ModuleRegistry>();

        let node_id = Uuid::new_v4();

        // Add node to state
        {
            let mut state = app.world_mut().resource_mut::<TonaRackState>();
            state.nodes.insert(
                node_id,
                crate::core::state::NodeData {
                    state: Box::new(crate::core::data_model::SynthState::default()),
                    position: Vec2::ZERO,
                    metadata: crate::core::state::NodeMetadata::new(),
                    group_id: None,
                    name: None,
                },
            );
        }

        // Push command
        {
            let mut incoming = app.world_mut().resource_mut::<IncomingNetworkCommands>();
            incoming.0.push(NetworkCommand::UpdateParameter {
                node_id,
                param_idx: 0, // filter_cutoff
                value: 1000.0,
            });
        }

        // Run system
        app.add_systems(Update, apply_commands);
        app.update();

        // Check result
        let state = app.world().resource::<TonaRackState>();
        let node = state.nodes.get(&node_id).unwrap();
        let synth_state = NodeState::as_any(node.state.as_ref())
            .downcast_ref::<crate::core::data_model::SynthState>()
            .unwrap();
        assert_eq!(synth_state.params.filter_cutoff, 1000.0);
    }
}
