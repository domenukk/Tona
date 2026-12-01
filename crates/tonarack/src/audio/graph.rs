use std::collections::HashMap;

// Re-exports from audio_engine
pub use audio_engine::{
    buffer_pool::{AudioBufferPool, PooledBuffer},
    graph::{
        AudioBuffer, CustomGraphMessage, DataBatch, DataType, DataValue, GraphMessage, GraphNode,
        GraphParameterSmoother as ParameterSmoother, NodeDefinition, ParameterDefinition,
        PortDefinition, PortType, ProcessContext, Transport,
    },
};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Unique identifier for a node in the audio graph.
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Debug,
    Component,
    Reflect,
    Serialize,
    Deserialize,
)]
pub struct NodeId(pub Uuid);

impl Default for NodeId {
    fn default() -> Self {
        Self(Uuid::new_v4())
    }
}

// Conversions
impl From<NodeId> for audio_engine::graph::NodeId {
    fn from(id: NodeId) -> Self {
        Self(id.0)
    }
}

impl From<audio_engine::graph::NodeId> for NodeId {
    fn from(id: audio_engine::graph::NodeId) -> Self {
        Self(id.0)
    }
}

impl From<Uuid> for NodeId {
    fn from(uuid: Uuid) -> Self {
        Self(uuid)
    }
}

/// Helper to allow convenient creation from string (if Uuid supports it -> unused here mostly).
/// But for tests:
impl NodeId {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug)]
/// Plugin for initializing the audio graph resources.
pub struct AudioGraphPlugin;

impl Plugin for AudioGraphPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AudioGraph>();
        app.add_message::<WireConnected>();
        app.add_message::<WireDisconnected>();
    }
}

/// Unique identifier for a pin on a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
pub struct PinId(pub Uuid);

impl Default for PinId {
    fn default() -> Self {
        Self(Uuid::new_v4())
    }
}

/// A connection between two pins.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Component, Reflect, Serialize, Deserialize)]
pub struct Wire {
    /// Source node ID.
    pub source_node: NodeId,
    /// Source pin name.
    pub source_pin: String,
    /// Target node ID.
    pub target_node: NodeId,
    /// Target pin name.
    pub target_pin: String,
}

/// Component to store a human-readable name for a node helper/part.
#[derive(Component, Reflect, Debug)]
pub struct HelperNodeName(pub String);

/// The core Audio Graph resource.
#[derive(Component, Default, Clone, Copy, Debug, Reflect)]
pub struct GraphPosition(pub Vec2);

/// The core Audio Graph resource.
#[derive(Resource, Default, Reflect, Debug)]
#[reflect(Resource)]
pub struct AudioGraph {
    /// List of all wires in the graph.
    pub wires: Vec<Wire>,
}

impl AudioGraph {
    /// Creates a new empty audio graph.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a wire to the graph, enforcing at most one cable per port (both input and output).
    /// Returns all wires that were disconnected (up to two: one sharing the source port and
    /// one sharing the target port).
    pub fn add_wire_returning_replaced(&mut self, wire: Wire) -> Vec<Wire> {
        let mut removed_wires = Vec::new();
        self.wires.retain(|w| {
            let same_target = w.target_node == wire.target_node && w.target_pin == wire.target_pin;
            let same_source = w.source_node == wire.source_node && w.source_pin == wire.source_pin;
            if same_target || same_source {
                removed_wires.push(w.clone());
                warn!(
                    "Replacing existing wire {:?}:{} -> {:?}:{} with new wire {:?}:{} -> {:?}:{}",
                    w.source_node,
                    w.source_pin,
                    w.target_node,
                    w.target_pin,
                    wire.source_node,
                    wire.source_pin,
                    wire.target_node,
                    wire.target_pin
                );
                false
            } else {
                true
            }
        });
        self.wires.push(wire);
        removed_wires
    }

    /// Adds a wire to the graph, enforcing at most one cable per port (both input and output).
    /// Returns the last wire that was disconnected, if any.
    pub fn add_wire(&mut self, wire: Wire) -> Option<Wire> {
        self.add_wire_returning_replaced(wire).pop()
    }

    /// Removes a wire connecting the specified source and target.
    pub fn remove_wire(
        &mut self,
        source: NodeId,
        source_pin: &str,
        target: NodeId,
        target_pin: &str,
    ) {
        self.wires.retain(|w| {
            !(w.source_node == source
                && w.source_pin == source_pin
                && w.target_node == target
                && w.target_pin == target_pin)
        });
    }
}

// Marker component for Graph Nodes
#[derive(Component, Reflect, Debug)]
/// Marker component for an audio node entity.
pub struct AudioNode;

#[derive(Component, Debug)]
/// Holds the DSP processor before it is transferred to the audio thread.
pub struct PendingProcessor(pub Box<dyn GraphNode>);

#[derive(Component, Clone, Default, Reflect, Debug)]
/// runtime settings/parameters for a node.
pub struct NodeSettings(pub HashMap<String, f32>);

/// Map of input pin names to data values.
pub type Inputs = HashMap<String, DataValue>;
/// Map of output pin names to data values.
pub type NodeOutputs = HashMap<String, DataValue>;

/// Component wrapper for `NodeDefinition`.
#[derive(Component, Debug, Clone, Deref, DerefMut)]
pub struct NodeDefinitionComponent(pub NodeDefinition);

#[derive(bevy::ecs::message::Message, Debug, Clone)]
pub struct WireConnected(pub Wire);

#[derive(bevy::ecs::message::Message, Debug, Clone)]
pub struct WireDisconnected(pub Wire);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_wire_returning_replaced_returns_both_source_and_target_displaced_wires() {
        let mut graph = AudioGraph::new();
        let a = NodeId::new();
        let b = NodeId::new();
        let c = NodeId::new();
        let d = NodeId::new();

        let w1 = Wire {
            source_node: a,
            source_pin: "out".into(),
            target_node: b,
            target_pin: "in".into(),
        };
        let w2 = Wire {
            source_node: c,
            source_pin: "out".into(),
            target_node: d,
            target_pin: "in".into(),
        };
        assert_eq!(graph.add_wire_returning_replaced(w1.clone()), Vec::new());
        assert_eq!(graph.add_wire_returning_replaced(w2.clone()), Vec::new());

        // Connecting a:out -> d:in conflicts with BOTH w1 (same source) and w2 (same target).
        let w3 = Wire {
            source_node: a,
            source_pin: "out".into(),
            target_node: d,
            target_pin: "in".into(),
        };
        let replaced = graph.add_wire_returning_replaced(w3.clone());
        assert_eq!(replaced.len(), 2);
        assert!(replaced.contains(&w1));
        assert!(replaced.contains(&w2));
        assert_eq!(graph.wires, vec![w3]);
    }
}
