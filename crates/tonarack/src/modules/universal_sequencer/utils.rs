use bevy::prelude::{ChildOf, Entity, Query};

use crate::audio::graph::NodeId;

#[must_use]
pub const fn usize_to_f32(val: usize) -> f32 {
    val as f32
}

#[must_use]
pub const fn f32_to_u8(val: f32) -> u8 {
    val as u8
}

// --- Systems ---

#[must_use]
pub fn find_sequencer_node_id(
    start_entity: Entity,
    q_parent: &Query<&ChildOf>,
    q_node_id: &Query<&NodeId>,
) -> Option<NodeId> {
    let mut current = start_entity;
    // Traverse up the UI hierarchy to find the node root.
    loop {
        if let Ok(node_id) = q_node_id.get(current) {
            return Some(*node_id);
        }
        if let Ok(parent) = q_parent.get(current) {
            current = parent.0;
        } else {
            break;
        }
    }
    None
}
