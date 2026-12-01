use serde::{Deserialize, Serialize};

use crate::graph::{NodeId, PortId};

/// Represents a connection between two nodes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct Wire {
    /// Source Node ID.
    pub output_node: NodeId,
    /// Source Port ID.
    pub output_port: PortId,
    /// Destination Node ID.
    pub input_node: NodeId,
    /// Destination Port ID.
    pub input_port: PortId,
}
