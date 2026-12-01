use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::graph::NodeId;

/// A binding between a modulation source and a target parameter.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModulationBinding {
    /// The ID of the node providing the modulation signal (e.g. LFO, `EnvFollower`).
    pub source_node: NodeId,
    /// The port index of the source node.
    #[serde(default)]
    pub source_port: usize,
    /// The ID of the node whose parameter is being modulated.
    pub target_node: NodeId,
    /// The port index of the target node.
    #[serde(default)]
    pub target_port: usize,
    /// The name of the parameter being modulated.
    pub target_parameter: String,
    /// Modulation depth/amount.
    pub amount: f32,
    /// Scaling curve (Linear, Exponential, Logarithmic).
    #[serde(default)]
    pub curve: crate::graph::ScalingCurve,
    /// Polarity mode (Bipolar, Unipolar).
    #[serde(default)]
    pub polarity: crate::graph::PolarityMode,
}

/// A `Patch` represents a modular user patch, containing a signal chain ("Vines")
/// and a set of modulators ("Spiders").
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Patch {
    /// Ordered list of node IDs forming the main audio signal chain.
    /// In the UI, these are the "Fruits".
    pub signal_chain: Vec<NodeId>,

    /// List of node IDs used as modulators.
    /// In the UI, these are the "Spiders".
    pub modulators: Vec<NodeId>,

    /// Modulation connections between spiders and fruits/parameters.
    pub mod_matrix: Vec<ModulationBinding>,

    /// Hardware macro mappings for the 9 encoders.
    /// Each slot maps to a (`NodeId`, `ParameterName`) pair.
    pub macros: [Option<(NodeId, String)>; 9],

    /// Topology mode for the signal chain (true = parallel, false = series).
    #[serde(default)]
    pub parallel: bool,

    /// Filter tags for preset classification and browsing.
    #[serde(default)]
    pub tags: Vec<String>,

    /// Category for preset classification (e.g. "Lead", "Bass", "Pad", "FX").
    #[serde(default)]
    pub category: String,
}

impl Patch {
    /// Creates a new empty Patch.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a node to the signal chain (Vine).
    pub fn add_fruit(&mut self, node_id: NodeId) {
        self.signal_chain.push(node_id);
    }

    /// Removes a node from the signal chain.
    pub fn remove_fruit(&mut self, node_id: NodeId) {
        self.signal_chain.retain(|&id| id != node_id);
    }

    /// Inserts a node into the signal chain at a specific index.
    pub fn insert_fruit(&mut self, index: usize, node_id: NodeId) {
        if index <= self.signal_chain.len() {
            self.signal_chain.insert(index, node_id);
        } else {
            self.signal_chain.push(node_id);
        }
    }

    /// Swaps the position of two fruits in the chain.
    pub fn swap_fruits(&mut self, i: usize, j: usize) {
        if i < self.signal_chain.len() && j < self.signal_chain.len() {
            self.signal_chain.swap(i, j);
        }
    }

    /// Adds a modulator node (Spider).
    pub fn add_spider(&mut self, node_id: NodeId) {
        self.modulators.push(node_id);
    }

    /// Connects a modulator to a parameter with explicit curve and polarity.
    pub fn add_modulation_ext(
        &mut self,
        source: NodeId,
        target: NodeId,
        param: String,
        amount: f32,
        curve: crate::graph::ScalingCurve,
        polarity: crate::graph::PolarityMode,
    ) {
        self.mod_matrix.push(ModulationBinding {
            source_node: source,
            source_port: 0,
            target_node: target,
            target_port: 0,
            target_parameter: param,
            amount,
            curve,
            polarity,
        });
    }

    /// Connects a modulator to a parameter.
    pub fn add_modulation(&mut self, source: NodeId, target: NodeId, param: String, amount: f32) {
        self.add_modulation_ext(
            source,
            target,
            param,
            amount,
            crate::graph::ScalingCurve::Linear,
            crate::graph::PolarityMode::Bipolar,
        );
    }

    /// Binds a macro knob to a parameter.
    pub fn bind_macro(&mut self, index: usize, node_id: NodeId, parameter: String) {
        if index < 9 {
            self.macros[index] = Some((node_id, parameter));
        }
    }

    /// Removes a modulator node.
    pub fn remove_spider(&mut self, node_id: NodeId) {
        self.modulators.retain(|&id| id != node_id);
        // Also remove any modulations associated with this spider.
        self.mod_matrix.retain(|m| m.source_node != node_id);
    }

    /// Removes a specific modulation binding.
    pub fn remove_modulation(&mut self, source: NodeId, target: NodeId, param: &str) {
        self.mod_matrix.retain(|m| {
            !(m.source_node == source && m.target_node == target && m.target_parameter == param)
        });
    }

    /// Clears the entire rack.
    pub fn clear(&mut self) {
        self.signal_chain.clear();
        self.modulators.clear();
        self.mod_matrix.clear();
        self.macros.fill(None);
    }

    /// Finds a modulation binding for a specific target node and parameter.
    #[must_use]
    pub fn find_modulation_binding(
        &self,
        target_node: NodeId,
        target_parameter: &str,
    ) -> Option<&ModulationBinding> {
        self.mod_matrix
            .iter()
            .find(|m| m.target_node == target_node && m.target_parameter == target_parameter)
    }

    /// Checks if there are any circular dependencies in the modulation matrix.
    #[must_use]
    pub fn has_mod_cycles(&self) -> bool {
        use hashbrown::{HashMap, HashSet};

        fn dfs(
            node: crate::graph::NodeId,
            adj: &HashMap<crate::graph::NodeId, Vec<crate::graph::NodeId>>,
            visited: &mut HashSet<crate::graph::NodeId>,
            in_stack: &mut HashSet<crate::graph::NodeId>,
        ) -> bool {
            if in_stack.contains(&node) {
                return true; // Cycle detected
            }
            if visited.contains(&node) {
                return false;
            }

            visited.insert(node);
            in_stack.insert(node);

            if let Some(neighbors) = adj.get(&node) {
                for &neighbor in neighbors {
                    if dfs(neighbor, adj, visited, in_stack) {
                        return true;
                    }
                }
            }

            in_stack.remove(&node);
            false
        }

        // Build adjacency list: source -> targets
        let mut adj = HashMap::new();
        for binding in &self.mod_matrix {
            adj.entry(binding.source_node)
                .or_insert_with(Vec::new)
                .push(binding.target_node);
        }

        // DFS for cycle detection
        let mut visited = HashSet::new();
        let mut in_stack = HashSet::new();

        for &node in adj.keys() {
            if dfs(node, &adj, &mut visited, &mut in_stack) {
                return true;
            }
        }

        false
    }

    /// Generates the standard audio wires for the signal chain.
    /// This assumes all "Fruits" in the signal chain follow the (Input 0, Output 0) convention.
    /// Returns a list of wires to be added to the graph.
    #[must_use]
    pub fn generate_wires(
        &self,
        source_node: Option<NodeId>,
        output_target: Option<NodeId>,
    ) -> Vec<crate::graph::Wire> {
        let mut wires = Vec::new();

        if self.parallel {
            if let Some(src_id) = source_node {
                for &fruit_id in &self.signal_chain {
                    wires.push(crate::graph::Wire {
                        output_node: src_id,
                        output_port: 0,
                        input_node: fruit_id,
                        input_port: 0,
                    });
                }
            }
            if let Some(dst_id) = output_target {
                for &fruit_id in &self.signal_chain {
                    wires.push(crate::graph::Wire {
                        output_node: fruit_id,
                        output_port: 0,
                        input_node: dst_id,
                        input_port: 0,
                    });
                }
            }
            if self.signal_chain.is_empty()
                && let (Some(src_id), Some(dst_id)) = (source_node, output_target)
            {
                wires.push(crate::graph::Wire {
                    output_node: src_id,
                    output_port: 0,
                    input_node: dst_id,
                    input_port: 0,
                });
            }
        } else {
            let mut last_output = source_node;

            for &fruit_id in &self.signal_chain {
                if let Some(src_id) = last_output {
                    wires.push(crate::graph::Wire {
                        output_node: src_id,
                        output_port: 0, // Convention: Main audio out is port 0
                        input_node: fruit_id,
                        input_port: 0, // Convention: Main audio in is port 0
                    });
                }
                last_output = Some(fruit_id);
            }

            if let (Some(src_id), Some(dst_id)) = (last_output, output_target) {
                wires.push(crate::graph::Wire {
                    output_node: src_id,
                    output_port: 0,
                    input_node: dst_id,
                    input_port: 0,
                });
            }
        }

        wires
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::NodeId;

    #[test]
    fn test_mod_cycle_detection() {
        let mut patch = Patch::new();
        let node1 = NodeId::new();
        let node2 = NodeId::new();
        let node3 = NodeId::new();

        patch.add_modulation(node1, node2, "param1".into(), 1.0);
        patch.add_modulation(node2, node3, "param2".into(), 1.0);

        assert!(!patch.has_mod_cycles());

        patch.add_modulation(node3, node1, "param3".into(), 1.0);

        assert!(patch.has_mod_cycles());
    }

    #[test]
    fn test_mod_cycle_detection_self() {
        let mut patch = Patch::new();
        let node1 = NodeId::new();

        patch.add_modulation(node1, node1, "param1".into(), 1.0);

        assert!(patch.has_mod_cycles());
    }
}
