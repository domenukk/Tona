use bevy::prelude::*;
use uuid::Uuid;

#[derive(Event, Debug)]
/// Events that drive the application state changes.
pub enum AppEvent {
    /// Toggle freeze state of a track.
    TrackFreezeToggle { track_id: usize, freeze: bool },
    /// A parameter on a node was changed.
    ParameterChange {
        /// The UUID of the node.
        node_id: Uuid,
        /// The name of the parameter.
        param_name: String,
        /// The new value.
        value: f32,
    },
    /// A string parameter on a node was changed (e.g. file path).
    ParameterStringChange {
        /// The UUID of the node.
        node_id: Uuid,
        /// The name of the parameter.
        param_name: String,
        /// The new value.
        value: String,
    },
    /// A wire was connected between two ports.
    WireConnection {
        /// Source node UUID.
        src_node: Uuid,
        /// Source port name.
        src_port: String,
        /// Destination node UUID.
        dst_node: Uuid,
        /// Destination port name.
        dst_port: String,
    },
    /// A wire was disconnected.
    WireDisconnection {
        /// Source node UUID.
        src_node: Uuid,
        /// Source port name.
        src_port: String,
        /// Destination node UUID.
        dst_node: Uuid,
        /// Destination port name.
        dst_port: String,
    },
    /// A new node was spawned.
    NodeSpawned {
        /// The UUID of the new node.
        node_id: Uuid,
        /// The type of the node (Module Name).
        node_type: String,
        // Position strategy defaults to Center or is handled by Layout system.
    },
    /// A node was moved.
    NodeMoved {
        /// The UUID of the node.
        node_id: Uuid,
        /// The new position.
        position: Vec2,
    },
    /// User started interacting with a parameter (e.g. dragging a knob).
    ParameterInteractionBegin {
        /// The UUID of the node.
        node_id: Uuid,
        /// The name of the parameter.
        param_name: String,
    },
    /// User stopped interacting with a parameter.
    ParameterInteractionEnd {
        /// The UUID of the node.
        node_id: Uuid,
        /// The name of the parameter.
        param_name: String,
    },
    /// Custom command sent to a node.
    CustomCommand {
        /// The UUID of the node.
        node_id: Uuid,
        /// The custom command.
        command: std::sync::Arc<dyn audio_engine::graph::CustomGraphMessage>,
    },
}

impl Clone for AppEvent {
    fn clone(&self) -> Self {
        match self {
            Self::TrackFreezeToggle { track_id, freeze } => Self::TrackFreezeToggle {
                track_id: *track_id,
                freeze: *freeze,
            },
            Self::ParameterChange {
                node_id,
                param_name,
                value,
            } => Self::ParameterChange {
                node_id: *node_id,
                param_name: param_name.clone(),
                value: *value,
            },
            Self::ParameterStringChange {
                node_id,
                param_name,
                value,
            } => Self::ParameterStringChange {
                node_id: *node_id,
                param_name: param_name.clone(),
                value: value.clone(),
            },
            Self::WireConnection {
                src_node,
                src_port,
                dst_node,
                dst_port,
            } => Self::WireConnection {
                src_node: *src_node,
                src_port: src_port.clone(),
                dst_node: *dst_node,
                dst_port: dst_port.clone(),
            },
            Self::WireDisconnection {
                src_node,
                src_port,
                dst_node,
                dst_port,
            } => Self::WireDisconnection {
                src_node: *src_node,
                src_port: src_port.clone(),
                dst_node: *dst_node,
                dst_port: dst_port.clone(),
            },
            Self::NodeSpawned { node_id, node_type } => Self::NodeSpawned {
                node_id: *node_id,
                node_type: node_type.clone(),
            },
            Self::NodeMoved { node_id, position } => Self::NodeMoved {
                node_id: *node_id,
                position: *position,
            },
            Self::ParameterInteractionBegin {
                node_id,
                param_name,
            } => Self::ParameterInteractionBegin {
                node_id: *node_id,
                param_name: param_name.clone(),
            },
            Self::ParameterInteractionEnd {
                node_id,
                param_name,
            } => Self::ParameterInteractionEnd {
                node_id: *node_id,
                param_name: param_name.clone(),
            },
            Self::CustomCommand { node_id, command } => Self::CustomCommand {
                node_id: *node_id,
                command: command.clone(),
            },
        }
    }
}

impl Message for AppEvent {}
