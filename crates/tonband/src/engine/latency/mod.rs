use super::{
    AudioThreadState, DenseNodeId, GraphNode, HashMap, NodeDefinition, NodeId, RenderExecutionUnit,
    Vec,
};
use crate::dsp::DelayLine;

const ZERO_LATENCY_SAMPLES: u32 = 0;
const UNCACHED_LATENCY_SAMPLES: u32 = u32::MAX;
const EMBEDDED_PDC_PREWARM_FRAMES: u32 = 64;
const HOST_PDC_PREWARM_FRAMES: u32 = 512;

impl AudioThreadState {
    /// Pre-allocates PDC scratch vectors, forward-adjacency DFS buffers, and multi-input merge
    /// [`DelayLine`] slots during non-real-time topology rebuild (`ensure_allocations(_, true)`),
    /// ensuring subsequent runtime bypass/oversample latency toggles run with zero heap ops.
    pub(crate) fn prewarm_latency_scratch_and_merge_delays(&mut self) {
        let num_nodes = self.nodes.len();
        if self.incoming_wires_scratch.len() < num_nodes {
            self.incoming_wires_scratch.resize(num_nodes, None);
        }
        if self.path_latency_scratch.len() < num_nodes {
            self.path_latency_scratch.resize(num_nodes, None);
        }
        if self.input_delay_frames.len() < num_nodes {
            self.input_delay_frames.resize(num_nodes, None);
        }
        if self.input_delays.len() < num_nodes {
            self.input_delays.resize(num_nodes, None);
        }

        let dense_cap = self.dense_to_id.len().max(num_nodes);
        if self.feedback_adj_scratch.len() < dense_cap {
            self.feedback_adj_scratch
                .resize_with(dense_cap, || Vec::with_capacity(8));
        }
        for adj in &mut self.feedback_adj_scratch {
            if adj.capacity() < 8 {
                adj.reserve(8 - adj.len());
            }
            adj.clear();
        }
        let min_stack_cap = dense_cap.saturating_mul(4).max(32);
        if self.feedback_dfs_stack_scratch.capacity() < min_stack_cap {
            self.feedback_dfs_stack_scratch
                .reserve(min_stack_cap - self.feedback_dfs_stack_scratch.len());
        }
        if self.feedback_best_lat_scratch.len() <= dense_cap {
            self.feedback_best_lat_scratch.resize(dense_cap + 1, None);
        }

        for dense_id in 0..num_nodes {
            let port_cap = self
                .node_definitions
                .get(dense_id)
                .and_then(Option::as_ref)
                .map_or(4, |d| d.inputs.len().max(4));
            let wire_vec = self.incoming_wires_scratch[dense_id]
                .get_or_insert_with(|| Vec::with_capacity(port_cap));
            if wire_vec.capacity() < port_cap {
                wire_vec.reserve(port_cap - wire_vec.len());
            }
            wire_vec.clear();
        }

        for wire in &self.topology_wires {
            if let Some(target_dense_id) = self.resolve_dense_id(wire.target)
                && target_dense_id < num_nodes
                && let Some(wire_vec) = self.incoming_wires_scratch[target_dense_id].as_mut()
            {
                wire_vec.push(wire.clone());
            }
        }

        let hw_channels = self.hardware_channels.max(1);
        let prewarm_frames = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
            EMBEDDED_PDC_PREWARM_FRAMES
        } else {
            HOST_PDC_PREWARM_FRAMES
        };
        let prewarm_cap = crate::plan_builder::pdc_delay_capacity(prewarm_frames, hw_channels);

        for dense_id in 0..num_nodes {
            let non_fb_count = self.incoming_wires_scratch[dense_id]
                .as_ref()
                .map_or(0, |ws| ws.iter().filter(|w| !w.feedback).count());
            if non_fb_count < 2 {
                continue;
            }
            let Some(def) = self.node_definitions.get(dense_id).and_then(Option::as_ref) else {
                continue;
            };
            let port_cap = def.inputs.len().max(4);
            let frame_map = self.input_delay_frames[dense_id]
                .get_or_insert_with(|| HashMap::with_capacity(port_cap));
            if frame_map.capacity() < port_cap {
                frame_map.reserve(port_cap - frame_map.len());
            }
            let delay_map =
                self.input_delays[dense_id].get_or_insert_with(|| HashMap::with_capacity(port_cap));
            if delay_map.capacity() < port_cap {
                delay_map.reserve(port_cap - delay_map.len());
            }
            if let Some(wires) = self.incoming_wires_scratch[dense_id].as_ref() {
                for wire in wires {
                    if !wire.feedback
                        && wire.target_port < def.inputs.len()
                        && def.inputs[wire.target_port]
                            .data_types
                            .contains(&crate::graph::DataType::Audio)
                    {
                        delay_map
                            .entry(wire.target_port)
                            .or_insert_with(|| Some(DelayLine::new(prewarm_cap)));
                    }
                }
            }
        }
    }
    /// Checks whether any active node in the current execution order reports a
    /// `latency_samples()` different from its cached latency, and if so,
    /// recalculates plugin delay compensation across the graph.
    pub(crate) fn refresh_latency_compensation_if_changed(&mut self) -> bool {
        if !self.has_node_latency_changed() {
            return false;
        }
        self.recalculate_latency_compensation();
        true
    }

    #[must_use]
    fn has_node_latency_changed(&self) -> bool {
        if self.topology_execution_order.is_empty() {
            return false;
        }
        for layer in &self.topology_execution_order {
            for unit in layer {
                match unit {
                    RenderExecutionUnit::Node(dense_id) => {
                        if self.node_latency_differs(*dense_id) {
                            return true;
                        }
                    }
                    RenderExecutionUnit::Chain(chain) => {
                        for &dense_id in chain {
                            if self.node_latency_differs(dense_id) {
                                return true;
                            }
                        }
                    }
                }
            }
        }
        false
    }

    #[inline]
    #[must_use]
    pub(crate) fn node_latency_differs(&self, dense_id: DenseNodeId) -> bool {
        let Some(Some(node)) = self.nodes.get(dense_id) else {
            return false;
        };
        let current_lat = node.latency_samples();
        let Some(&cached_lat) = self.latency_samples_cached.get(dense_id) else {
            return current_lat > 0;
        };
        if cached_lat == UNCACHED_LATENCY_SAMPLES {
            return current_lat > 0;
        }
        cached_lat != current_lat
    }

    pub(crate) fn recalculate_latency_compensation(&mut self) {
        for m in self.input_delay_frames.iter_mut().flatten() {
            m.clear();
        }
        self.path_latency_scratch.clear();
        self.latency_samples_cached.clear();
        self.latency_samples_cached
            .resize(self.nodes.len(), UNCACHED_LATENCY_SAMPLES);
        for v in self.incoming_wires_scratch.iter_mut().flatten() {
            v.clear();
        }

        let mut node_latencies = core::mem::take(&mut self.node_latencies_scratch);
        node_latencies.clear();

        // 1. Cache node latencies
        for (dense_id, node) in self.nodes.iter().enumerate() {
            if let Some(node) = node {
                let node: &dyn GraphNode = node.as_ref();
                let lat = node.latency_samples();
                self.latency_samples_cached[dense_id] = lat;
                if dense_id < self.dense_to_id.len() {
                    let id = self.dense_to_id[dense_id];
                    node_latencies.insert(id, lat);
                }
            }
        }

        // 2. Build Wire Map: Target -> Vec<RenderWire>
        for wire in &self.topology_wires {
            let Some(target_dense_id) = self.resolve_dense_id(wire.target) else {
                continue;
            };
            if target_dense_id >= self.incoming_wires_scratch.len() {
                self.incoming_wires_scratch
                    .resize(target_dense_id + 1, None);
            }
            self.incoming_wires_scratch[target_dense_id]
                .get_or_insert_with(Vec::new)
                .push(wire.clone());
        }

        let mut implicit_wires = core::mem::take(&mut self.implicit_wires_scratch);
        self.collect_implicit_wires_into(&mut implicit_wires);
        for iw in &implicit_wires {
            let Some(target_dense_id) = self.resolve_dense_id(iw.input_node) else {
                continue;
            };
            if target_dense_id >= self.incoming_wires_scratch.len() {
                self.incoming_wires_scratch
                    .resize(target_dense_id + 1, None);
            }

            // Check if this implicit wire is part of a track-level routing feedback loop
            let mut is_feedback = false;
            let mut src_track_id = None;
            let mut dst_track_id = None;

            for (&t, &out_node) in &self.track_output_nodes {
                if iw.output_node == out_node {
                    src_track_id = Some(t);
                }
                if iw.input_node == out_node {
                    dst_track_id = Some(t);
                }
            }
            for (&t, &fx_node) in &self.track_first_fx_nodes {
                if iw.output_node == fx_node {
                    src_track_id = Some(t);
                }
                if iw.input_node == fx_node {
                    dst_track_id = Some(t);
                }
            }
            if let (Some(src), Some(dst)) = (src_track_id, dst_track_id)
                && self.active_routing_back_edges.contains(&(src, dst))
            {
                is_feedback = true;
            }

            let render_wire = crate::commands::RenderWire {
                source: iw.output_node,
                source_port: iw.output_port,
                target: iw.input_node,
                target_port: iw.input_port,
                feedback: is_feedback,
            };
            self.incoming_wires_scratch[target_dense_id]
                .get_or_insert_with(Vec::new)
                .push(render_wire);
        }
        self.implicit_wires_scratch = implicit_wires;

        // 3. Propagate
        let mut ordered_dense_ids = core::mem::take(&mut self.ordered_dense_ids_scratch);
        ordered_dense_ids.clear();
        for layer in &self.topology_execution_order {
            for unit in layer {
                match unit {
                    RenderExecutionUnit::Node(id) => ordered_dense_ids.push(*id),
                    RenderExecutionUnit::Chain(c) => ordered_dense_ids.extend_from_slice(c),
                }
            }
        }

        for &dense_id in &ordered_dense_ids {
            self.propagate_latency_for_node(dense_id, &node_latencies);
        }
        self.ordered_dense_ids_scratch = ordered_dense_ids;
        self.node_latencies_scratch = node_latencies;
    }

    pub(crate) fn propagate_latency_for_node(
        &mut self,
        dense_id: DenseNodeId,
        node_latencies: &HashMap<NodeId, u32>,
    ) {
        let mut max_input_latency = 0;
        let mut uncompensated_feedback_latency = 0;

        // Check all incoming wires
        let num_wires = self
            .incoming_wires_scratch
            .get(dense_id)
            .and_then(|o: &Option<Vec<crate::commands::RenderWire>>| o.as_ref())
            .map_or(0, Vec::len);
        for wire_idx in 0..num_wires {
            let Some((is_feedback, wire_source)) = self
                .incoming_wires_scratch
                .get(dense_id)
                .and_then(|o| o.as_ref())
                .and_then(|wires| wires.get(wire_idx))
                .map(|wire| (wire.feedback, wire.source))
            else {
                continue;
            };
            if is_feedback {
                let Some(src_dense_id) = self.resolve_dense_id(wire_source) else {
                    continue;
                };
                let loop_latency =
                    self.calculate_feedback_latency(dense_id, src_dense_id, node_latencies);
                if let Some(Some(wires)) = self.incoming_wires_scratch.get_mut(dense_id)
                    && let Some(wire) = wires.get_mut(wire_idx)
                {
                    wire.source_port = loop_latency as usize;
                }
                if loop_latency > max_input_latency {
                    max_input_latency = loop_latency;
                }
                if loop_latency > uncompensated_feedback_latency {
                    uncompensated_feedback_latency = loop_latency;
                }
                continue;
            }
            let Some(src_dense_id) = self.resolve_dense_id(wire_source) else {
                continue;
            };
            let src_lat = self
                .path_latency_scratch
                .get(src_dense_id)
                .copied()
                .flatten()
                .unwrap_or(ZERO_LATENCY_SAMPLES);
            if src_lat > max_input_latency {
                max_input_latency = src_lat;
            }
        }

        if uncompensated_feedback_latency > 0 {
            crate::logging::warn!(
                "Uncompensated feedback latency: {uncompensated_feedback_latency} samples for node {dense_id}"
            );
            let id = if dense_id < self.dense_to_id.len() {
                self.dense_to_id[dense_id]
            } else {
                NodeId::new()
            };
            if let Some(queue) = &self.status_queue {
                queue.push(crate::status::StatusUpdate::UncompensatedLatency {
                    node_id: id,
                    uncompensated_samples: uncompensated_feedback_latency,
                });
            }
        }

        // Assign delays
        if let Some(Some(delay_map)) = self.input_delay_frames.get_mut(dense_id) {
            delay_map.clear();
        }
        if let Some(indices) = self
            .incoming_wires_scratch
            .get(dense_id)
            .and_then(|o: &Option<Vec<crate::commands::RenderWire>>| o.as_ref())
        {
            for wire in indices {
                if wire.feedback {
                    continue;
                }
                let Some(src_dense_id) = self.resolve_dense_id(wire.source) else {
                    continue;
                };
                let src_lat = self
                    .path_latency_scratch
                    .get(src_dense_id)
                    .copied()
                    .flatten()
                    .unwrap_or(ZERO_LATENCY_SAMPLES);
                if src_lat < max_input_latency {
                    let needed = max_input_latency - src_lat;
                    let port_idx = wire.target_port;
                    if needed > 0
                        && let Some(def) = self
                            .node_definitions
                            .get(dense_id)
                            .and_then(|o: &Option<NodeDefinition>| o.as_ref())
                        && port_idx < def.inputs.len()
                    {
                        if dense_id >= self.input_delay_frames.len() {
                            self.input_delay_frames.resize(dense_id + 1, None);
                        }
                        let delay_map = self.input_delay_frames[dense_id]
                            .get_or_insert_with(HashMap::<usize, u32>::new);
                        delay_map.insert(port_idx, needed);

                        if dense_id >= self.input_delays.len() {
                            self.input_delays.resize(dense_id + 1, None);
                        }
                        let delays = self.input_delays[dense_id]
                            .get_or_insert_with(HashMap::<usize, Option<DelayLine>>::new);
                        let hw_channels = self.hardware_channels.max(1);
                        let needed_samples = (needed as usize).saturating_mul(hw_channels);
                        let reused_in_place = match delays.get_mut(&port_idx) {
                            Some(Some(existing)) if existing.capacity() >= needed_samples => {
                                existing.set_delay_crossfaded(needed_samples as f32);
                                true
                            }
                            _ => false,
                        };
                        if !reused_in_place {
                            let min_capacity =
                                crate::plan_builder::pdc_delay_capacity(needed, hw_channels);
                            let mut delay_line = DelayLine::new(min_capacity);
                            delay_line.set_delay(needed_samples as f32);
                            if let Some(Some(displaced)) = delays.insert(port_idx, Some(delay_line))
                            {
                                crate::engine::commands::push_to_gc_queue(
                                    self.delay_gc_queue.as_ref(),
                                    &mut self.deferred_drop_producer,
                                    self.deferred_drop_consumer.as_mut(),
                                    displaced,
                                );
                            }
                        }
                    }
                }
            }
        }
        // Retain pre-allocated `DelayLine` entries in `self.input_delays[dense_id]` when a port's
        // required compensation drops to `0` (`apply_input_delays` smoothly crossfades `delay -> 0`
        // and bypasses settled zero-delay lines in O(1)), avoiding RT drops and re-allocations on
        // subsequent bypass/oversample toggles.
        let id = if dense_id < self.dense_to_id.len() {
            self.dense_to_id[dense_id]
        } else {
            return;
        };
        let my_lat = node_latencies.get(&id).map_or(0, |&lat| lat);

        if dense_id >= self.path_latency_scratch.len() {
            self.path_latency_scratch.resize(dense_id + 1, None);
        }
        self.path_latency_scratch[dense_id] = Some(max_input_latency + my_lat);
    }

    fn calculate_feedback_latency(
        &mut self,
        start_dense_id: DenseNodeId,
        end_dense_id: DenseNodeId,
        node_latencies: &HashMap<NodeId, u32>,
    ) -> u32 {
        // Reuse pre-allocated forward-adjacency, DFS stack, and best-latency scratch buffers (`0` RT allocs).
        let num_nodes = self.dense_to_id.len();
        if self.feedback_adj_scratch.len() < num_nodes {
            self.feedback_adj_scratch
                .resize_with(num_nodes, || Vec::with_capacity(8));
        }
        for adj in &mut self.feedback_adj_scratch[..num_nodes] {
            adj.clear();
        }
        for i in 0..self.topology_wires.len() {
            let wire = &self.topology_wires[i];
            if wire.feedback {
                continue;
            }
            let Some(&src_dense_id) = self.node_id_to_dense.get(&wire.source) else {
                continue;
            };
            let Some(&target_dense_id) = self.node_id_to_dense.get(&wire.target) else {
                continue;
            };
            if src_dense_id < num_nodes {
                self.feedback_adj_scratch[src_dense_id].push(target_dense_id);
            }
        }

        let mut max_latency = 0;
        self.feedback_dfs_stack_scratch.clear();
        self.feedback_dfs_stack_scratch
            .push((start_dense_id, 0u32, 0usize));

        if self.feedback_best_lat_scratch.len() <= num_nodes {
            self.feedback_best_lat_scratch.resize(num_nodes + 1, None);
        }
        self.feedback_best_lat_scratch[..=num_nodes].fill(None);

        while let Some((curr, current_latency, depth)) = self.feedback_dfs_stack_scratch.pop() {
            if depth > num_nodes {
                continue;
            }
            let id = if curr < self.dense_to_id.len() {
                self.dense_to_id[curr]
            } else {
                continue;
            };
            let node_lat = node_latencies.get(&id).map_or(0, |&lat| lat);
            let next_latency = current_latency + node_lat;

            if curr == end_dense_id {
                if next_latency > max_latency {
                    max_latency = next_latency;
                }
                continue;
            }

            if curr < self.feedback_best_lat_scratch.len() {
                if let Some(prev_best) = self.feedback_best_lat_scratch[curr]
                    && next_latency <= prev_best
                {
                    continue;
                }
                self.feedback_best_lat_scratch[curr] = Some(next_latency);
            }

            if curr < num_nodes {
                let adj_len = self.feedback_adj_scratch[curr].len();
                for adj_idx in 0..adj_len {
                    let target_dense_id = self.feedback_adj_scratch[curr][adj_idx];
                    self.feedback_dfs_stack_scratch.push((
                        target_dense_id,
                        next_latency,
                        depth + 1,
                    ));
                }
            }
        }
        max_latency
    }
}

#[cfg(test)]
mod tests;
