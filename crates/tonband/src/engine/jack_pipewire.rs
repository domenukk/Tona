use core::fmt;

use hashbrown::HashMap;

use crate::graph::NodeId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HardwareChannelDest {
    Channels1_2,
    Channels3_4,
    Channels5_6,
    Channels7_8,
    Custom(usize, usize),
}

impl HardwareChannelDest {
    #[must_use]
    pub const fn offset(&self) -> usize {
        match self {
            Self::Channels1_2 => 0,
            Self::Channels3_4 => 2,
            Self::Channels5_6 => 4,
            Self::Channels7_8 => 6,
            Self::Custom(l, _) => *l,
        }
    }
}

/// A mapping table to explicitly route specific tracks/nodes (like Deck A, Deck B, Master)
/// to discrete hardware channels for high-end club analog mixers via Jack/PipeWire/CPAL.
#[derive(Default, Clone)]
pub struct HardwareRoutingMap {
    pub routes: HashMap<NodeId, HardwareChannelDest>,
}

impl fmt::Debug for HardwareRoutingMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HardwareRoutingMap")
            .field("routes", &self.routes.len())
            .finish()
    }
}

impl HardwareRoutingMap {
    #[must_use]
    pub fn new() -> Self {
        Self {
            routes: HashMap::new(),
        }
    }

    pub fn add_route(&mut self, node: NodeId, dest: HardwareChannelDest) {
        self.routes.insert(node, dest);
    }

    #[must_use]
    pub fn get_channel_offset(&self, node: NodeId) -> Option<usize> {
        self.routes.get(&node).map(HardwareChannelDest::offset)
    }

    pub fn remove_route(&mut self, node: NodeId) {
        self.routes.remove(&node);
    }

    pub fn clear(&mut self) {
        self.routes.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_discrete_channel_offset_mapping() {
        let mut map = HardwareRoutingMap::new();
        let node_id = NodeId::new();

        // Test default mapping
        map.add_route(node_id, HardwareChannelDest::Channels1_2);
        assert_eq!(map.get_channel_offset(node_id), Some(0));

        // Test offset changes
        map.add_route(node_id, HardwareChannelDest::Channels3_4);
        assert_eq!(map.get_channel_offset(node_id), Some(2));

        map.add_route(node_id, HardwareChannelDest::Channels5_6);
        assert_eq!(map.get_channel_offset(node_id), Some(4));

        map.add_route(node_id, HardwareChannelDest::Channels7_8);
        assert_eq!(map.get_channel_offset(node_id), Some(6));

        // Test custom mapping
        map.add_route(node_id, HardwareChannelDest::Custom(10, 11));
        assert_eq!(map.get_channel_offset(node_id), Some(10));

        // Test removal
        map.remove_route(node_id);
        assert_eq!(map.get_channel_offset(node_id), None);
    }
}
