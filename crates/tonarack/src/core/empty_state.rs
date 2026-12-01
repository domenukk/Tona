use crate::impl_node_state;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
/// A marker struct representing an empty node state.
/// Used for modules that do not need to persist any specific configuration.
pub struct EmptyNodeState;

impl_node_state!(EmptyNodeState, "Empty");
