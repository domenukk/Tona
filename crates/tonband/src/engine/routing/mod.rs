mod buffers;
pub(crate) mod midi_fanin;
#[cfg(test)]
mod tests;

pub use midi_fanin::MultiMidiFanIn;

use super::{AudioThreadState, Vec};
use crate::graph::DataType;

const PRIMARY_PORT_INDEX: usize = 0;

/// Returns the index of the first port supporting `data_type`, falling back to
/// port 0 (the node's first port) when none match.
///
/// Falling back to the primary port is the established convention for implicit
/// wiring: if a node exposes no port of the requested type we still connect to
/// its first port rather than silently dropping the wire.
#[must_use]
fn first_port_index_of_type(ports: &[crate::graph::PortDefinition], data_type: DataType) -> usize {
    match ports.iter().position(|p| p.data_types.contains(&data_type)) {
        Some(idx) => idx,
        None => PRIMARY_PORT_INDEX,
    }
}

impl AudioThreadState {
    pub(crate) fn get_routing_back_edges(&self) -> hashbrown::HashSet<(usize, usize)> {
        fn is_cyclic_dfs(
            node: usize,
            adj: &hashbrown::HashMap<usize, Vec<usize>>,
            visited: &mut hashbrown::HashSet<usize>,
            rec_stack: &mut hashbrown::HashSet<usize>,
            back_edges: &mut hashbrown::HashSet<(usize, usize)>,
        ) {
            visited.insert(node);
            rec_stack.insert(node);

            if let Some(neighbors) = adj.get(&node) {
                for &neighbor in neighbors {
                    if !visited.contains(&neighbor) {
                        is_cyclic_dfs(neighbor, adj, visited, rec_stack, back_edges);
                    } else if rec_stack.contains(&neighbor) {
                        back_edges.insert((node, neighbor));
                    }
                }
            }
            rec_stack.remove(&node);
        }

        let mut adj: hashbrown::HashMap<usize, Vec<usize>> = hashbrown::HashMap::new();

        for (&track_id, routing) in &self.track_input_routings {
            if let crate::track::TrackInputRouting::TrackBus(source) = routing {
                adj.entry(*source).or_default().push(track_id);
            }
            if let crate::track::TrackInputRouting::MidiTrackBus(source) = routing {
                adj.entry(*source).or_default().push(track_id);
            }
        }
        for (&track_id, routing) in &self.track_output_routings {
            if let crate::track::TrackOutputRouting::SubBus(target_track) = routing {
                adj.entry(track_id).or_default().push(*target_track);
            }
        }
        for (&track_id, sends) in &self.track_sends {
            for send in sends {
                if let Some(&target_track) = self.node_to_track_id.get(&send.target_node) {
                    adj.entry(track_id).or_default().push(target_track);
                }
            }
        }

        let mut visited = hashbrown::HashSet::new();
        let mut rec_stack = hashbrown::HashSet::new();
        let mut back_edges = hashbrown::HashSet::new();

        let mut nodes: Vec<usize> = adj.keys().copied().collect();
        nodes.sort_unstable();

        for node in nodes {
            if !visited.contains(&node) {
                is_cyclic_dfs(node, &adj, &mut visited, &mut rec_stack, &mut back_edges);
            }
        }

        back_edges
    }

    /// Populates `self.implicit_wires_scratch` in-place with zero heap allocation once warmed.
    pub(crate) fn refresh_implicit_wires_scratch(&mut self) {
        let mut implicit_wires = core::mem::take(&mut self.implicit_wires_scratch);
        implicit_wires.clear();
        if !self.track_input_routings.is_empty()
            || !self.track_output_routings.is_empty()
            || !self.track_sends.is_empty()
        {
            self.collect_input_routing_wires(&mut implicit_wires);
            self.collect_output_routing_wires(&mut implicit_wires);
            self.collect_send_routing_wires(&mut implicit_wires);
            implicit_wires.sort_unstable_by_key(|w| {
                (w.output_node, w.output_port, w.input_node, w.input_port)
            });
        }
        self.implicit_wires_scratch = implicit_wires;
    }

    /// Returns inferred wires based on current track output routings.
    #[must_use]
    pub fn get_implicit_wires(&self) -> Vec<crate::graph::Wire> {
        let mut implicit_wires = Vec::new();
        self.collect_implicit_wires_into(&mut implicit_wires);
        implicit_wires
    }

    /// Populates `implicit_wires` in-place from current track routings without reallocating when pre-sized.
    pub fn collect_implicit_wires_into(&self, implicit_wires: &mut Vec<crate::graph::Wire>) {
        implicit_wires.clear();
        self.collect_input_routing_wires(implicit_wires);
        self.collect_output_routing_wires(implicit_wires);
        self.collect_send_routing_wires(implicit_wires);
        implicit_wires
            .sort_unstable_by_key(|w| (w.output_node, w.output_port, w.input_node, w.input_port));
    }

    /// Generates implicit wires from track input routings (node-output, track-bus, midi, resample).
    fn collect_input_routing_wires(&self, wires: &mut Vec<crate::graph::Wire>) {
        for (track_id, routing) in &self.track_input_routings {
            match routing {
                crate::track::TrackInputRouting::NodeOutput(source_node, out_port_idx) => {
                    if let Some(&first_fx) = self.track_first_fx_nodes.get(track_id)
                        && let Some(&dense_fx) = self.node_id_to_dense.get(&first_fx)
                        && let Some(Some(tgt_def)) = self.node_definitions.get(dense_fx)
                    {
                        let in_port_idx =
                            first_port_index_of_type(&tgt_def.inputs, DataType::Audio);

                        wires.push(crate::graph::Wire {
                            output_node: *source_node,
                            output_port: *out_port_idx,
                            input_node: first_fx,
                            input_port: in_port_idx,
                        });
                    }
                }
                crate::track::TrackInputRouting::TrackBus(source_track_id) => {
                    self.push_bus_wire(wires, *track_id, *source_track_id, DataType::Audio);
                }
                crate::track::TrackInputRouting::MidiTrackBus(source_track_id) => {
                    self.push_bus_wire(wires, *track_id, *source_track_id, DataType::Midi);
                }
                crate::track::TrackInputRouting::ResampleBus => {
                    self.collect_resample_bus_wires(wires, *track_id);
                }
                _ => {}
            }
        }
    }

    /// Creates a wire from a source track's output node to the target track's first FX node.
    fn push_bus_wire(
        &self,
        wires: &mut Vec<crate::graph::Wire>,
        track_id: usize,
        source_track_id: usize,
        data_type: DataType,
    ) {
        if let Some(&source_node) = self.track_output_nodes.get(&source_track_id)
            && let Some(&first_fx) = self.track_first_fx_nodes.get(&track_id)
            && let Some(&dense_fx) = self.node_id_to_dense.get(&first_fx)
            && let Some(Some(tgt_def)) = self.node_definitions.get(dense_fx)
            && let Some(&dense_src) = self.node_id_to_dense.get(&source_node)
            && let Some(Some(src_def)) = self.node_definitions.get(dense_src)
        {
            let in_port_idx = first_port_index_of_type(&tgt_def.inputs, data_type);
            let out_port_idx = first_port_index_of_type(&src_def.outputs, data_type);

            wires.push(crate::graph::Wire {
                output_node: source_node,
                output_port: out_port_idx,
                input_node: first_fx,
                input_port: in_port_idx,
            });
        }
    }

    /// Collects wires for resample bus: all master-routed tracks feed into this track.
    fn collect_resample_bus_wires(&self, wires: &mut Vec<crate::graph::Wire>, track_id: usize) {
        if let Some(&first_fx) = self.track_first_fx_nodes.get(&track_id)
            && let Some(&dense_fx) = self.node_id_to_dense.get(&first_fx)
            && let Some(Some(tgt_def)) = self.node_definitions.get(dense_fx)
        {
            let in_port_idx = first_port_index_of_type(&tgt_def.inputs, DataType::Audio);

            for (&other_track_id, &source_node) in &self.track_output_nodes {
                if other_track_id == track_id {
                    continue;
                }
                let routing = self
                    .track_output_routings
                    .get(&other_track_id)
                    .cloned()
                    .unwrap_or(crate::track::TrackOutputRouting::MasterBus);

                if routing == crate::track::TrackOutputRouting::MasterBus
                    && let Some(&dense_src) = self.node_id_to_dense.get(&source_node)
                    && let Some(Some(src_def)) = self.node_definitions.get(dense_src)
                {
                    let out_port_idx = first_port_index_of_type(&src_def.outputs, DataType::Audio);

                    wires.push(crate::graph::Wire {
                        output_node: source_node,
                        output_port: out_port_idx,
                        input_node: first_fx,
                        input_port: in_port_idx,
                    });
                }
            }
        }
    }

    /// Generates implicit wires from track output routings to target nodes and the master bus.
    fn collect_output_routing_wires(&self, wires: &mut Vec<crate::graph::Wire>) {
        let master_node_opt = self
            .master_output_node
            .and_then(|d| self.dense_to_id.get(d).copied().map(|id| (d, id)));

        for (track_id, routing) in &self.track_output_routings {
            match routing {
                crate::track::TrackOutputRouting::MasterBus => {
                    if let (Some((master_dense, master_id)), Some(&output_node)) =
                        (master_node_opt, self.track_output_nodes.get(track_id))
                        && output_node != master_id
                    {
                        let out_port_idx = self
                            .node_id_to_dense
                            .get(&output_node)
                            .and_then(|&d| self.node_definitions.get(d))
                            .and_then(|o| o.as_ref())
                            .map_or(PRIMARY_PORT_INDEX, |def| {
                                first_port_index_of_type(&def.outputs, DataType::Audio)
                            });
                        let in_port_idx = self
                            .node_definitions
                            .get(master_dense)
                            .and_then(|o| o.as_ref())
                            .map_or(PRIMARY_PORT_INDEX, |def| {
                                first_port_index_of_type(&def.inputs, DataType::Audio)
                            });
                        wires.push(crate::graph::Wire {
                            output_node,
                            output_port: out_port_idx,
                            input_node: master_id,
                            input_port: in_port_idx,
                        });
                    }
                }
                crate::track::TrackOutputRouting::TargetNode(target_id, port_name) => {
                    if let Some(&output_node) = self.track_output_nodes.get(track_id)
                        && let Some(&dense_output_id) = self.node_id_to_dense.get(&output_node)
                        && let Some(Some(out_def)) = self.node_definitions.get(dense_output_id)
                    {
                        let out_port_idx =
                            first_port_index_of_type(&out_def.outputs, DataType::Audio);

                        if let Some(&dense_target_id) = self.node_id_to_dense.get(target_id)
                            && let Some(Some(tgt_def)) = self.node_definitions.get(dense_target_id)
                            && let Some(in_port_idx) =
                                tgt_def.inputs.iter().position(|p| p.name == *port_name)
                        {
                            wires.push(crate::graph::Wire {
                                output_node,
                                output_port: out_port_idx,
                                input_node: *target_id,
                                input_port: in_port_idx,
                            });
                        }
                    }
                }
                crate::track::TrackOutputRouting::SubBus(subbus_track_id) => {
                    self.push_bus_wire(wires, *subbus_track_id, *track_id, DataType::Audio);
                }
                crate::track::TrackOutputRouting::DirectToDisk(_) => {}
            }
        }

        if let Some((master_dense, master_id)) = master_node_opt {
            let in_port_idx = self
                .node_definitions
                .get(master_dense)
                .and_then(|o| o.as_ref())
                .map_or(PRIMARY_PORT_INDEX, |def| {
                    first_port_index_of_type(&def.inputs, DataType::Audio)
                });
            for (&track_id, &output_node) in &self.track_output_nodes {
                if !self.track_output_routings.contains_key(&track_id) && output_node != master_id {
                    let out_port_idx = self
                        .node_id_to_dense
                        .get(&output_node)
                        .and_then(|&d| self.node_definitions.get(d))
                        .and_then(|o| o.as_ref())
                        .map_or(PRIMARY_PORT_INDEX, |def| {
                            first_port_index_of_type(&def.outputs, DataType::Audio)
                        });
                    wires.push(crate::graph::Wire {
                        output_node,
                        output_port: out_port_idx,
                        input_node: master_id,
                        input_port: in_port_idx,
                    });
                }
            }
        }
    }

    /// Generates implicit wires from track sends.
    fn collect_send_routing_wires(&self, wires: &mut Vec<crate::graph::Wire>) {
        for (track_id, sends) in &self.track_sends {
            for send in sends {
                let source_node_opt = if send.post_fx {
                    self.track_output_nodes.get(track_id).copied()
                } else {
                    self.track_first_fx_nodes.get(track_id).copied()
                };

                if let Some(output_node) = source_node_opt
                    && let Some(&dense_output_id) = self.node_id_to_dense.get(&output_node)
                    && let Some(Some(out_def)) = self.node_definitions.get(dense_output_id)
                {
                    let out_port_idx = first_port_index_of_type(&out_def.outputs, DataType::Audio);

                    wires.push(crate::graph::Wire {
                        output_node,
                        output_port: out_port_idx,
                        input_node: send.target_node,
                        input_port: send.target_port_idx,
                    });
                }
            }
        }
    }

    pub(crate) fn populate_sequencer_modulations(&mut self) {
        for (seq_dense_id, node) in self.nodes.iter().enumerate() {
            if let Some(node) = node
                && let Some(seq) = node
                    .as_any()
                    .downcast_ref::<crate::modules::sequencer::SequencerNode>()
            {
                for (i, track) in seq.sequence_data.tracks.iter().enumerate() {
                    for (mapping_opt, port_idx) in [
                        (&track.cv1_mapping, i * 3 + 1),
                        (&track.cv2_mapping, i * 3 + 2),
                    ] {
                        let Some(m) = mapping_opt else {
                            continue;
                        };
                        let Some(target_dense_id) = self.resolve_dense_id(m.target_node) else {
                            continue;
                        };
                        if target_dense_id >= self.node_modulations.len() {
                            self.node_modulations.resize(target_dense_id + 1, None);
                        }
                        if let Some(local_idx) =
                            self.resolve_param_local_idx(target_dense_id, &m.target_param)
                        {
                            self.node_modulations[target_dense_id]
                                .get_or_insert_with(Vec::new)
                                .push(crate::graph::CompiledNodeModulation {
                                    target_param_idx: local_idx,
                                    source: crate::graph::ModulationSource::Port(
                                        seq_dense_id,
                                        port_idx,
                                    ),
                                    amount: 1.0,
                                    curve: crate::graph::ScalingCurve::Linear,
                                    polarity: crate::graph::PolarityMode::Bipolar,
                                });
                        }
                    }
                }
            }
        }

        for binding in &self.topology_modulations {
            let Some(target_dense_id) = self.resolve_dense_id(binding.target_node) else {
                continue;
            };
            if target_dense_id >= self.node_modulations.len() {
                self.node_modulations.resize(target_dense_id + 1, None);
            }
            let target_param_id = crate::data_model::arranger::ParameterId::Custom(
                alloc::borrow::Cow::Owned(binding.target_parameter.clone()),
            );
            if let Some(local_idx) = self.resolve_param_local_idx(target_dense_id, &target_param_id)
            {
                let Some(source_dense) = self.resolve_dense_id(binding.source_node) else {
                    continue;
                };
                self.node_modulations[target_dense_id]
                    .get_or_insert_with(Vec::new)
                    .push(crate::graph::CompiledNodeModulation {
                        target_param_idx: local_idx,
                        source: crate::graph::ModulationSource::Port(
                            source_dense,
                            binding.source_port,
                        ),
                        amount: binding.amount,
                        curve: binding.curve,
                        polarity: binding.polarity,
                    });
            }
        }
    }
}
