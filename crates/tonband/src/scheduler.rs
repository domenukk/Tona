use alloc::{collections::VecDeque, vec, vec::Vec};

use hashbrown::{HashMap, HashSet};

use crate::{
    graph::{ExecutionUnit, NodeId, Wire},
    logging::{debug, warn},
};

/// Scheduler for the audio graph, responsible for analyzing dependencies and determining execution order.
#[derive(Debug, Clone, Default)]
pub struct GraphScheduler {
    /// Execution order of nodes, organized by layers (levels of dependency).
    /// Nodes in the same layer can be executed in parallel.
    pub execution_order: Vec<Vec<ExecutionUnit>>,
    /// Nodes that are explicitly excluded from JIT clustering.
    pub non_clusterable: hashbrown::HashSet<NodeId>,
}

impl GraphScheduler {
    /// Creates a new empty scheduler.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns adjacency list and in-degree map for the graph.
    /// Flattens the execution order into a mapping of `NodeId` to its execution layer index.
    #[must_use]
    pub fn build_node_layer_map(execution_order: &[Vec<ExecutionUnit>]) -> HashMap<NodeId, usize> {
        let mut node_layer = HashMap::new();
        for (layer_idx, layer) in execution_order.iter().enumerate() {
            for unit in layer {
                match unit {
                    ExecutionUnit::Node(node_id) => {
                        node_layer.insert(*node_id, layer_idx);
                    }
                    ExecutionUnit::Chain(chain) => {
                        for &node_id in chain {
                            node_layer.insert(node_id, layer_idx);
                        }
                    }
                }
            }
        }
        node_layer
    }

    /// Flattens the execution order into a mapping of `NodeId` to its location `(layer_idx, unit_idx, pos_in_unit)`.
    #[must_use]
    pub fn build_node_location_map(
        execution_order: &[Vec<ExecutionUnit>],
    ) -> HashMap<NodeId, (usize, usize, usize)> {
        let mut node_info = HashMap::new();
        for (layer_idx, layer) in execution_order.iter().enumerate() {
            for (unit_idx, unit) in layer.iter().enumerate() {
                match unit {
                    ExecutionUnit::Node(node_id) => {
                        node_info.insert(*node_id, (layer_idx, unit_idx, 0));
                    }
                    ExecutionUnit::Chain(chain) => {
                        for (pos, &node_id) in chain.iter().enumerate() {
                            node_info.insert(node_id, (layer_idx, unit_idx, pos));
                        }
                    }
                }
            }
        }
        node_info
    }

    /// Determines whether a connection between two nodes is a feedback wire based on a pre-computed location map.
    #[must_use]
    pub fn is_feedback_wire_with_map<S: core::hash::BuildHasher>(
        location_map: &HashMap<NodeId, (usize, usize, usize), S>,
        src_id: &NodeId,
        tgt_id: &NodeId,
    ) -> bool {
        if let (Some(&(src_layer, src_unit, src_pos)), Some(&(tgt_layer, tgt_unit, tgt_pos))) =
            (location_map.get(src_id), location_map.get(tgt_id))
        {
            match src_layer.cmp(&tgt_layer) {
                core::cmp::Ordering::Less => false,
                core::cmp::Ordering::Greater => true,
                core::cmp::Ordering::Equal => {
                    if src_unit == tgt_unit {
                        src_pos >= tgt_pos
                    } else {
                        true
                    }
                }
            }
        } else {
            true
        }
    }

    /// Determines whether a connection between two nodes is a feedback wire based on execution order.
    #[must_use]
    pub fn is_feedback_wire(
        execution_order: &[Vec<ExecutionUnit>],
        src_id: &NodeId,
        tgt_id: &NodeId,
    ) -> bool {
        let map = Self::build_node_location_map(execution_order);
        Self::is_feedback_wire_with_map(&map, src_id, tgt_id)
    }

    #[must_use]
    pub fn build_topology_maps(
        nodes: &[NodeId],
        wires: &[Wire],
    ) -> (HashMap<NodeId, Vec<NodeId>>, HashMap<NodeId, usize>) {
        let mut adj: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        let mut in_degree: HashMap<NodeId, usize> = HashMap::new();

        for &node in nodes {
            adj.insert(node, Vec::new());
            in_degree.insert(node, 0);
        }

        for wire in wires {
            // Only consider wires where both nodes exist
            if in_degree.contains_key(&wire.input_node)
                && let Some(targets) = adj.get_mut(&wire.output_node)
            {
                let targets: &mut Vec<NodeId> = targets;
                // Avoid duplicate edges for dependency counting
                if !targets.contains(&wire.input_node) {
                    targets.push(wire.input_node);
                    if let Some(deg) = in_degree.get_mut(&wire.input_node) {
                        *deg += 1;
                    }
                }
            }
        }
        (adj, in_degree)
    }

    /// Analyzes the graph and builds execution layers.
    pub fn analyze_graph(&mut self, nodes: &[NodeId], wires: &[Wire]) {
        self.execution_order.clear();

        if nodes.is_empty() {
            return;
        }

        let (mut adj, mut in_degree) = Self::build_topology_maps(nodes, wires);
        let optimizations = self.optimize_graph_with_maps(nodes, wires, &adj, &in_degree);
        let node_to_cluster = Self::build_cluster_map(&optimizations);

        self.run_topological_sort(nodes, &mut adj, &mut in_degree, &node_to_cluster);
        debug!("Execution Order: {:?}", self.execution_order);
    }

    /// Builds a mapping from each node to its cluster chain (if any).
    fn build_cluster_map(optimizations: &[OptimizationAction]) -> HashMap<NodeId, Vec<NodeId>> {
        let mut node_to_cluster = HashMap::new();
        for opt in optimizations {
            let OptimizationAction::ClusterChain(chain) = opt;
            for &node in chain {
                node_to_cluster.insert(node, chain.clone());
            }
        }
        node_to_cluster
    }

    /// Kahn's algorithm for layered topological sort with cycle-breaking fallback.
    fn run_topological_sort(
        &mut self,
        nodes: &[NodeId],
        adj: &mut HashMap<NodeId, Vec<NodeId>>,
        in_degree: &mut HashMap<NodeId, usize>,
        node_to_cluster: &HashMap<NodeId, Vec<NodeId>>,
    ) {
        // Seed Kahn's algorithm from the in-degree-0 roots in a STABLE order.
        // Iterating the `in_degree` HashMap enqueues roots in per-process-random
        // `hashbrown` order (its seed is randomized per process), and that order
        // propagates through the layered topological sort into `execution_order`,
        // which in turn fixes buffer liveness/reuse and floating-point summation
        // order. Because non-associative FP means order changes bit-for-bit output
        // (amplified into an audible ~2 dB LUFS swing by the reverb feedback path),
        // we MUST seed deterministically. `nodes` is the caller-provided,
        // deterministically-ordered slice that `in_degree` was built from, so it
        // contains exactly the same keys in a stable order.
        let mut queue = VecDeque::new();
        for &node in nodes {
            if in_degree.get(&node) == Some(&0) {
                queue.push_back(node);
            }
        }

        let mut visited_count = 0;
        let mut processed_nodes = HashSet::new();

        loop {
            while !queue.is_empty() {
                let mut current_layer = Vec::new();
                let layer_size = queue.len();

                for _ in 0..layer_size {
                    if let Some(u) = queue.pop_front() {
                        visited_count += 1;

                        if let Some(chain) = node_to_cluster.get(&u) {
                            if chain[0] == u {
                                current_layer.push(ExecutionUnit::Chain(chain.clone()));
                                for &node in chain {
                                    processed_nodes.insert(node);
                                }
                            }
                        } else if !processed_nodes.contains(&u) {
                            current_layer.push(ExecutionUnit::Node(u));
                            processed_nodes.insert(u);
                        }

                        if let Some(neighbors) = adj.get(&u) {
                            for &v in neighbors {
                                if let Some(d) = in_degree.get_mut(&v) {
                                    *d -= 1;
                                    if *d == 0 {
                                        queue.push_back(v);
                                    }
                                }
                            }
                        }
                    }
                }
                if !current_layer.is_empty() {
                    self.execution_order.push(current_layer);
                }
            }

            if visited_count >= nodes.len() {
                break;
            }

            if !Self::find_and_break_cycle(adj, in_degree, &mut queue, &processed_nodes) {
                let mut remaining = Vec::new();
                for &node in nodes {
                    if !processed_nodes.contains(&node) {
                        remaining.push(ExecutionUnit::Node(node));
                    }
                }
                if !remaining.is_empty() {
                    warn!(
                        "Failed to break cycle. Scheduling remaining {} nodes in final layer.",
                        remaining.len()
                    );
                    self.execution_order.push(remaining);
                }
                break;
            }
        }
    }

    /// Optimizes the graph by identifying clusters of nodes that can be merged (e.g. linear chains).
    #[must_use]
    pub fn optimize_graph(&self, nodes: &[NodeId], wires: &[Wire]) -> Vec<OptimizationAction> {
        let (adj, in_degree) = Self::build_topology_maps(nodes, wires);
        self.optimize_graph_with_maps(nodes, wires, &adj, &in_degree)
    }

    /// Same as `optimize_graph` but accepts pre-built topology maps to avoid redundant work.
    fn optimize_graph_with_maps(
        &self,
        nodes: &[NodeId],
        wires: &[Wire],
        adj: &HashMap<NodeId, Vec<NodeId>>,
        in_degree: &HashMap<NodeId, usize>,
    ) -> Vec<OptimizationAction> {
        let mut clusters = Vec::new();
        let mut processed = HashSet::new();

        for &node in nodes {
            if processed.contains(&node) || self.non_clusterable.contains(&node) {
                continue;
            }

            let mut chain = vec![node];
            let mut current = node;

            loop {
                if let Some(targets) = adj.get(&current) {
                    let targets: &Vec<NodeId> = targets;
                    if targets.len() == 1 {
                        let next = targets[0];

                        // A ClusterChain pipes output port 0 of `current` directly into input port 0
                        // of `next`. Verify that all edges between `current` and `next` connect port 0 -> port 0.
                        let mut matching_wires = 0;
                        let mut port_zero_wire = false;
                        for w in wires {
                            if w.output_node == current && w.input_node == next {
                                matching_wires += 1;
                                if w.output_port == 0 && w.input_port == 0 {
                                    port_zero_wire = true;
                                }
                            }
                        }
                        let is_valid_chain_wire = matching_wires == 1 && port_zero_wire;

                        if is_valid_chain_wire
                            && let Some(&deg) = in_degree.get(&next)
                            && deg == 1
                            && !processed.contains(&next)
                            && !chain.contains(&next)
                            && !self.non_clusterable.contains(&next)
                        {
                            chain.push(next);
                            current = next;
                            continue;
                        }
                    }
                }
                break;
            }

            if chain.len() > 1 {
                for &n in &chain {
                    processed.insert(n);
                }
                clusters.push(OptimizationAction::ClusterChain(chain));
            }
        }

        if !clusters.is_empty() {
            debug!(
                "Identified {} ClusterChains for optimization.",
                clusters.len()
            );
        }

        clusters
    }

    fn find_and_break_cycle(
        adj: &mut HashMap<NodeId, Vec<NodeId>>,
        in_degree: &mut HashMap<NodeId, usize>,
        queue: &mut VecDeque<NodeId>,
        processed_nodes: &HashSet<NodeId>,
    ) -> bool {
        let mut nodes: Vec<NodeId> = in_degree.keys().copied().collect();
        nodes.sort_unstable();

        for &start in &nodes {
            let deg = in_degree[&start];
            if deg == 0 || processed_nodes.contains(&start) {
                continue;
            }

            let mut visited = HashSet::new();
            let mut on_stack = HashSet::new();
            let mut path = Vec::new();

            if Self::dfs_find_cycle(
                start,
                adj,
                in_degree,
                &mut visited,
                &mut on_stack,
                &mut path,
            ) && let Some((u, v)) = Self::extract_cycle_edge(&path)
            {
                debug!("Breaking cycle at edge {u:?} -> {v:?}");

                // Remove the edge from adj to prevent double decrement
                if let Some(neighbors) = adj.get_mut(&u) {
                    neighbors.retain(|&n| n != v);
                }

                if let Some(deg) = in_degree.get_mut(&v) {
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push_back(v);
                    }
                    return true;
                }
            }
        }

        false
    }

    fn dfs_find_cycle(
        u: NodeId,
        adj: &HashMap<NodeId, Vec<NodeId>>,
        in_degree: &HashMap<NodeId, usize>,
        visited: &mut HashSet<NodeId>,
        on_stack: &mut HashSet<NodeId>,
        path: &mut Vec<NodeId>,
    ) -> bool {
        visited.insert(u);
        on_stack.insert(u);
        path.push(u);

        if let Some(neighbors) = adj.get(&u) {
            for &v in neighbors {
                // NOLINT: a neighbor absent from in_degree is an untracked node with in-degree 0.
                if in_degree.get(&v).copied().unwrap_or(0) == 0 {
                    continue;
                }

                if on_stack.contains(&v) {
                    path.push(v);
                    return true;
                }

                if !visited.contains(&v)
                    && Self::dfs_find_cycle(v, adj, in_degree, visited, on_stack, path)
                {
                    return true;
                }
            }
        }

        on_stack.remove(&u);
        path.pop();
        false
    }

    fn extract_cycle_edge(path: &[NodeId]) -> Option<(NodeId, NodeId)> {
        if path.len() < 2 {
            return None;
        }
        let v = path[path.len() - 1];
        for i in 0..path.len() - 1 {
            if path[i] == v {
                return Some((path[path.len() - 2], v));
            }
        }
        None
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum OptimizationAction {
    /// Merge the given nodes into a single `ClusterNode`.
    /// The nodes are strictly ordered (Linear Chain).
    ClusterChain(Vec<NodeId>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_node_layer_map() {
        let mut scheduler = GraphScheduler::new();
        let id_a = NodeId::new();
        let id_b = NodeId::new();
        let id_c = NodeId::new();

        scheduler.execution_order = vec![
            vec![ExecutionUnit::Node(id_a)],
            vec![ExecutionUnit::Chain(vec![id_b, id_c])],
        ];

        let map = GraphScheduler::build_node_layer_map(&scheduler.execution_order);

        assert_eq!(map.get(&id_a), Some(&0));
        assert_eq!(map.get(&id_b), Some(&1));
        assert_eq!(map.get(&id_c), Some(&1));
    }

    #[test]
    fn test_build_node_location_map_and_feedback() {
        let mut scheduler = GraphScheduler::new();
        let id_a = NodeId::new();
        let id_b = NodeId::new();
        let id_c = NodeId::new();
        let id_d = NodeId::new();

        scheduler.execution_order = vec![
            vec![ExecutionUnit::Node(id_a)],
            vec![
                ExecutionUnit::Chain(vec![id_b, id_c]),
                ExecutionUnit::Node(id_d),
            ],
        ];

        let loc_map = GraphScheduler::build_node_location_map(&scheduler.execution_order);

        assert_eq!(loc_map.get(&id_a), Some(&(0, 0, 0)));
        assert_eq!(loc_map.get(&id_b), Some(&(1, 0, 0)));
        assert_eq!(loc_map.get(&id_c), Some(&(1, 0, 1)));
        assert_eq!(loc_map.get(&id_d), Some(&(1, 1, 0)));

        // A -> B (forward, layer 0 to layer 1)
        assert!(!GraphScheduler::is_feedback_wire_with_map(
            &loc_map, &id_a, &id_b
        ));
        // B -> C (forward within same chain)
        assert!(!GraphScheduler::is_feedback_wire_with_map(
            &loc_map, &id_b, &id_c
        ));
        // C -> B (feedback within same chain)
        assert!(GraphScheduler::is_feedback_wire_with_map(
            &loc_map, &id_c, &id_b
        ));
        // B -> D (feedback between different units in same layer)
        assert!(GraphScheduler::is_feedback_wire_with_map(
            &loc_map, &id_b, &id_d
        ));
        // C -> A (feedback from layer 1 to layer 0)
        assert!(GraphScheduler::is_feedback_wire_with_map(
            &loc_map, &id_c, &id_a
        ));
    }

    #[test]
    fn test_cycle_handling() {
        let mut scheduler = GraphScheduler::new();
        let id_a = NodeId::new();
        let id_b = NodeId::new();
        let id_c = NodeId::new();
        let id_d = NodeId::new();

        let nodes = vec![id_a, id_b, id_c, id_d];
        let wires = vec![
            Wire {
                output_node: id_a,
                output_port: 0,
                input_node: id_b,
                input_port: 0,
            },
            Wire {
                output_node: id_b,
                output_port: 0,
                input_node: id_c,
                input_port: 0,
            },
            Wire {
                output_node: id_c,
                output_port: 0,
                input_node: id_a,
                input_port: 0,
            },
            Wire {
                output_node: id_d,
                output_port: 0,
                input_node: id_b,
                input_port: 1,
            },
        ];

        scheduler.analyze_graph(&nodes, &wires);

        // Now it should break the cycle and produce layers.
        // With optimization, it might produce fewer layers (e.g. 2 or 3).
        assert!(scheduler.execution_order.len() >= 2);

        // Verify all nodes are scheduled
        let mut scheduled_nodes = HashSet::new();
        for layer in &scheduler.execution_order {
            for unit in layer {
                match unit {
                    ExecutionUnit::Node(id) => {
                        scheduled_nodes.insert(*id);
                    }
                    ExecutionUnit::Chain(chain) => {
                        for &id in chain {
                            scheduled_nodes.insert(id);
                        }
                    }
                }
            }
        }
        assert_eq!(scheduled_nodes.len(), 4);
        assert!(scheduled_nodes.contains(&id_a));
        assert!(scheduled_nodes.contains(&id_b));
        assert!(scheduled_nodes.contains(&id_c));
        assert!(scheduled_nodes.contains(&id_d));
    }
}
