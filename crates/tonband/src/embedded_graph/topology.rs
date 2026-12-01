//! Topology compilation, modulation wiring, PCM sample caching, and deterministic `reset()`
//! for [`super::EmbeddedModularGraph`].

use alloc::{
    borrow::Cow, boxed::Box, collections::BTreeMap, format, string::String, sync::Arc, vec::Vec,
};

use super::{
    EmbeddedModularGraph,
    catalog::{
        build_initial_fast_params, instantiate_module_node, instantiate_module_node_typed,
        node_uuid_from_u32, resolve_input_port_name, resolve_input_port_typed,
        resolve_output_port_name, resolve_output_port_typed, sanitize_sample_rate_hz,
    },
    constants::{
        ACTIVATE_MAX_FRAMES, MAX_HARDWARE_CHANNELS, MAX_MIDI_NOTE, MIDI_CHANNEL_COUNT,
        MIN_HARDWARE_CHANNELS, PORT_IN, PORT_OUT,
    },
    error::EmbeddedGraphError,
};
use crate::{
    commands::{AudioCommand, RenderWire},
    events::UnifiedEventQueue,
    graph::{
        DataType, DataValue, GraphMessage, GraphNode, NodeDefinition, NodeId, PolarityMode,
        ScalingCurve, patch::ModulationBinding,
    },
    modules::names::MODULE_ZDF_FILTER,
    persistence::{SerializedWire, compile_topology},
    scheduler::GraphScheduler,
};

#[derive(Debug, Clone)]
pub struct EmbeddedSamplePayload {
    pub root_note: u8,
    pub pcm_data: Arc<Vec<f32>>,
    pub sample_rate: f32,
    pub channels: usize,
}

#[derive(Debug, Clone)]
pub struct EmbeddedNodeEntry {
    pub uuid: NodeId,
    pub requested_type: String,
    pub canonical_module: String,
    pub definition: NodeDefinition,
    pub fast_param_names: Vec<Cow<'static, str>>,
    pub fast_param_values: Vec<f32>,
    pub fast_param_set: Vec<bool>,
    pub loaded_samples: Vec<EmbeddedSamplePayload>,
    pub active_midi_notes: [u128; MIDI_CHANNEL_COUNT],
}

fn is_non_clusterable_def(def: &NodeDefinition) -> bool {
    def.outputs.is_empty()
        || def.outputs.len() > 1
        || def.name == "Mult"
        || def.name == "MasterBus"
        || def.name == "Mixer"
        || def.name == "Visualizer"
        || def.name == "Output"
        || def.name == "CV Out"
        || def.name == "DiskWriter"
        || def.name == "SamplingRecorder"
        || def.name == "MidiOutput"
        || def.name.ends_with("Meter")
        || def.name.ends_with("Analyzer")
}

impl EmbeddedModularGraph {
    /// Spawns and activates a `ModuleRegistry` DSP node under `node_id`.
    ///
    /// # Errors
    ///
    /// Returns an error string if `module_type` is unknown or if compiling the updated topology fails.
    pub fn spawn_node(&mut self, node_id: u32, module_type: &str) -> Result<bool, String> {
        let (canonical_module, node) = instantiate_module_node(module_type)?;
        if self.nodes.contains_key(&node_id) {
            self.despawn_node(node_id);
        }
        self.insert_activated_node(node_id, module_type, canonical_module, node);
        self.rebuild_topology()?;
        Ok(true)
    }

    /// Spawns each `(node_id, module_type)` stage in order, connects every adjacent pair from
    /// `"out"` to `"in"`, compiles the topology once, and designates the final stage as the
    /// master audio output.
    ///
    /// If validation, port resolution, or topology compilation fails, any nodes or wires created
    /// by this call are rolled back so the graph remains unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`EmbeddedGraphError`] when `stages` is empty, a `node_id` is duplicated or already
    /// exists in the graph, a `module_type` is empty or unrecognized, an adjacent pair lacks
    /// compatible `"out"` / `"in"` ports, or topology compilation fails.
    ///
    /// # Examples
    ///
    /// ```
    /// use tonband::prelude::*;
    ///
    /// let mut graph = EmbeddedModularGraph::new(48_000.0);
    /// graph.chain(&[
    ///     (1, "PolySynth"),
    ///     (2, "ZdfFilter"),
    ///     (3, "Reverb"),
    ///     (4, "MasterBus"),
    /// ])?;
    /// assert_eq!(graph.node_count(), 4);
    /// assert_eq!(graph.master_output_node(), Some(4));
    /// # Ok::<(), EmbeddedGraphError>(())
    /// ```
    pub fn chain(&mut self, stages: &[(u32, &str)]) -> Result<(), EmbeddedGraphError> {
        if stages.is_empty() {
            return Err(EmbeddedGraphError::EmptyChain);
        }
        for (idx, &(node_id, _)) in stages.iter().enumerate() {
            let repeated_in_slice = stages[..idx].iter().any(|&(prev_id, _)| prev_id == node_id);
            if repeated_in_slice || self.nodes.contains_key(&node_id) {
                return Err(EmbeddedGraphError::DuplicateNodeId { node_id });
            }
        }
        let mut instantiated = Vec::with_capacity(stages.len());
        for &(node_id, module_type) in stages {
            let (canonical_module, node) = instantiate_module_node_typed(node_id, module_type)?;
            instantiated.push((node_id, module_type, canonical_module, node));
        }

        let prev_wire_len = self.wires.len();
        let prev_master = self.master_node_id;
        let mut inserted_ids = Vec::with_capacity(instantiated.len());
        for (node_id, requested_type, canonical_module, node) in instantiated {
            self.insert_activated_node(node_id, requested_type, canonical_module, node);
            inserted_ids.push(node_id);
        }

        let mut new_wires = Vec::with_capacity(stages.len().saturating_sub(1));
        for pair in stages.windows(2) {
            let (from_node, _) = pair[0];
            let (to_node, _) = pair[1];
            match self.resolve_wire_endpoints_typed(from_node, PORT_OUT, to_node, PORT_IN) {
                Ok((src_uuid, resolved_from, tgt_uuid, resolved_to)) => {
                    new_wires.push(SerializedWire {
                        source_node: src_uuid,
                        source_port: resolved_from,
                        target_node: tgt_uuid,
                        target_port: resolved_to,
                    });
                }
                Err(err) => {
                    self.rollback_chain(&inserted_ids, prev_wire_len, prev_master);
                    return Err(err);
                }
            }
        }
        self.wires.extend(new_wires);

        if let Err(message) = self.rebuild_topology() {
            self.rollback_chain(&inserted_ids, prev_wire_len, prev_master);
            return Err(EmbeddedGraphError::Topology { message });
        }

        if let Some(&(last_id, _)) = stages.last()
            && !self.set_master_output(last_id)
        {
            self.rollback_chain(&inserted_ids, prev_wire_len, prev_master);
            return Err(EmbeddedGraphError::NodeNotFound { node_id: last_id });
        }
        Ok(())
    }

    fn insert_activated_node(
        &mut self,
        node_id: u32,
        requested_type: &str,
        canonical_module: String,
        mut node: Box<dyn GraphNode>,
    ) {
        node.activate(f64::from(self.sample_rate), ACTIVATE_MAX_FRAMES);
        let definition = node.definition();
        let (fast_param_names, fast_param_values, fast_param_set) =
            build_initial_fast_params(node.as_ref(), &definition);
        let uuid = node_uuid_from_u32(node_id);
        self.dispatch_command(AudioCommand::SpawnNode(uuid, node));
        self.nodes.insert(
            node_id,
            EmbeddedNodeEntry {
                uuid,
                requested_type: String::from(requested_type.trim()),
                canonical_module,
                definition,
                fast_param_names,
                fast_param_values,
                fast_param_set,
                loaded_samples: Vec::new(),
                active_midi_notes: [0; MIDI_CHANNEL_COUNT],
            },
        );
    }

    fn rollback_chain(
        &mut self,
        inserted_ids: &[u32],
        prev_wire_len: usize,
        prev_master: Option<u32>,
    ) {
        self.wires.truncate(prev_wire_len);
        for &node_id in inserted_ids.iter().rev() {
            if let Some(removed) = self.nodes.remove(&node_id) {
                self.dispatch_command(AudioCommand::DespawnNode(removed.uuid));
            }
        }
        self.master_node_id = prev_master;
        let master_uuid = prev_master.and_then(|id| self.nodes.get(&id).map(|e| e.uuid));
        self.dispatch_command(AudioCommand::SetMasterOutput(master_uuid));
        if let Err(err) = self.rebuild_topology() {
            crate::logging::warn!("chain rollback topology rebuild failed: {err}");
        }
    }

    /// Removes `node_id` and any incident audio/MIDI wires or modulation bindings from the graph.
    pub fn despawn_node(&mut self, node_id: u32) -> bool {
        let Some(removed) = self.nodes.remove(&node_id) else {
            return false;
        };
        self.wires
            .retain(|w| w.source_node != removed.uuid && w.target_node != removed.uuid);
        self.modulations
            .retain(|m| m.source_node != removed.uuid && m.target_node != removed.uuid);
        if self.master_node_id == Some(node_id) {
            self.master_node_id = None;
            self.dispatch_command(AudioCommand::SetMasterOutput(None));
        }
        self.dispatch_command(AudioCommand::DespawnNode(removed.uuid));
        if let Err(err) = self.rebuild_topology() {
            crate::logging::warn!("despawn_node topology rebuild failed: {err}");
        }
        true
    }

    /// Connects `from_port` on `from_node` to `to_port` on `to_node` and recompiles the topology.
    ///
    /// # Errors
    ///
    /// Returns an error string if either node has not been spawned, either port name cannot be
    /// resolved, or compiling the updated topology fails.
    pub fn connect_nodes(
        &mut self,
        from_node: u32,
        from_port: &str,
        to_node: u32,
        to_port: &str,
    ) -> Result<bool, String> {
        let (src_uuid, resolved_from, tgt_uuid, resolved_to) =
            self.resolve_wire_endpoints(from_node, from_port, to_node, to_port)?;
        let duplicate = self.wires.iter().any(|w| {
            w.source_node == src_uuid
                && w.source_port == resolved_from
                && w.target_node == tgt_uuid
                && w.target_port == resolved_to
        });
        if duplicate {
            return Ok(true);
        }
        self.wires.push(SerializedWire {
            source_node: src_uuid,
            source_port: resolved_from,
            target_node: tgt_uuid,
            target_port: resolved_to,
        });
        if let Err(err) = self.rebuild_topology() {
            self.wires.pop();
            return Err(err);
        }
        Ok(true)
    }

    /// Disconnects a previously wired connection between `from_port` on `from_node` and `to_port`
    /// on `to_node`, recompiling topology if a matching wire was removed.
    ///
    /// # Errors
    ///
    /// Returns an error string if either node has not been spawned, either port name cannot be
    /// resolved, or recompiling topology fails.
    pub fn disconnect_nodes(
        &mut self,
        from_node: u32,
        from_port: &str,
        to_node: u32,
        to_port: &str,
    ) -> Result<bool, String> {
        let (src_uuid, resolved_from, tgt_uuid, resolved_to) =
            self.resolve_wire_endpoints(from_node, from_port, to_node, to_port)?;
        let prev_len = self.wires.len();
        self.wires.retain(|w| {
            !(w.source_node == src_uuid
                && w.source_port == resolved_from
                && w.target_node == tgt_uuid
                && w.target_port == resolved_to)
        });
        if self.wires.len() == prev_len {
            return Ok(false);
        }
        self.rebuild_topology()?;
        Ok(true)
    }

    /// Connects output `source_port` of `source_node` (e.g. an `Lfo` or `EnvelopeFollower`) to
    /// `target_param` on `target_node` with modulation depth `amount`, populating
    /// [`ModulationBinding`] inside `AudioCommand::UpdateTopology`.
    ///
    /// # Errors
    ///
    /// Returns an error string if `amount` is non-finite, either node has not been spawned,
    /// `source_port` is out of bounds, `target_param` is unknown on `target_node`, or topology
    /// compilation fails.
    pub fn connect_modulation(
        &mut self,
        source_node: u32,
        source_port: usize,
        target_node: u32,
        target_param: &str,
        amount: f32,
    ) -> Result<bool, String> {
        if !amount.is_finite() {
            return Err(String::from("Modulation amount must be finite"));
        }
        let src_entry = self
            .nodes
            .get(&source_node)
            .ok_or_else(|| format!("Modulator source node {source_node} has not been spawned"))?;
        if source_port >= src_entry.definition.outputs.len() {
            return Err(format!(
                "Source port index {source_port} out of bounds on node {source_node} ('{}', {} outputs)",
                src_entry.definition.name,
                src_entry.definition.outputs.len()
            ));
        }
        let src_uuid = src_entry.uuid;

        let param_idx = self.resolve_param_index(target_node, target_param);
        let tgt_entry = self
            .nodes
            .get(&target_node)
            .ok_or_else(|| format!("Modulation target node {target_node} has not been spawned"))?;
        if param_idx < 0 {
            return Err(format!(
                "Unknown modulation target parameter '{}' on node {target_node} ('{}')",
                target_param.trim(),
                tgt_entry.definition.name
            ));
        }
        let resolved_param = String::from(tgt_entry.fast_param_names[param_idx as usize].as_ref());
        let mut target_port_idx = 0usize;
        for (idx, port) in tgt_entry.definition.inputs.iter().enumerate() {
            if port.name.eq_ignore_ascii_case(&resolved_param) {
                target_port_idx = idx;
                break;
            }
        }
        let tgt_uuid = tgt_entry.uuid;

        if let Some(existing) = self.modulations.iter_mut().find(|m| {
            m.source_node == src_uuid
                && m.source_port == source_port
                && m.target_node == tgt_uuid
                && m.target_parameter == resolved_param
        }) {
            existing.amount = amount;
        } else {
            self.modulations.push(ModulationBinding {
                source_node: src_uuid,
                source_port,
                target_node: tgt_uuid,
                target_port: target_port_idx,
                target_parameter: resolved_param,
                amount,
                curve: ScalingCurve::Linear,
                polarity: PolarityMode::Bipolar,
            });
        }
        self.rebuild_topology()?;
        Ok(true)
    }

    /// Removes a modulation binding previously created by [`Self::connect_modulation`].
    pub fn disconnect_modulation(
        &mut self,
        source_node: u32,
        source_port: usize,
        target_node: u32,
        target_param: &str,
    ) -> bool {
        let Some(src_uuid) = self.nodes.get(&source_node).map(|e| e.uuid) else {
            return false;
        };
        let param_idx = self.resolve_param_index(target_node, target_param);
        let Some(tgt_entry) = self.nodes.get(&target_node) else {
            return false;
        };
        let resolved_name = if param_idx >= 0 {
            tgt_entry.fast_param_names[param_idx as usize].as_ref()
        } else {
            target_param.trim()
        };
        let tgt_uuid = tgt_entry.uuid;
        let prev_len = self.modulations.len();
        self.modulations.retain(|m| {
            !(m.source_node == src_uuid
                && m.source_port == source_port
                && m.target_node == tgt_uuid
                && m.target_parameter.eq_ignore_ascii_case(resolved_name))
        });
        if self.modulations.len() == prev_len {
            return false;
        }
        if let Err(err) = self.rebuild_topology() {
            crate::logging::warn!("disconnect_modulation topology rebuild failed: {err}");
        }
        true
    }

    /// Designates `node_id` as the master audio output node.
    pub fn set_master_output(&mut self, node_id: u32) -> bool {
        let Some(entry) = self.nodes.get(&node_id) else {
            return false;
        };
        let uuid = entry.uuid;
        self.master_node_id = Some(node_id);
        self.dispatch_command(AudioCommand::SetMasterOutput(Some(uuid)));
        if let Some(ref mut state) = self.state {
            state.ensure_allocations(ACTIVATE_MAX_FRAMES, true);
        }
        true
    }

    /// Loads interleaved `f32` PCM sample data (`1..=8` channels) onto `node_id` mapped across
    /// MIDI notes `0..=127` with pitch center `root_note`, caching the sample so [`Self::reset`]
    /// preserves all loaded zones.
    ///
    /// # Errors
    ///
    /// Returns an error string if `node_id` has not been spawned, `root_note > 127`,
    /// `pcm_interleaved` is empty, `channels` is outside `1..=8`, or `sample_rate` is invalid.
    pub fn load_sample_pcm(
        &mut self,
        node_id: u32,
        root_note: u8,
        pcm_interleaved: &[f32],
        sample_rate: f32,
        channels: usize,
    ) -> Result<bool, String> {
        if root_note > MAX_MIDI_NOTE {
            return Err(format!("Sample root_note {root_note} exceeds 127"));
        }
        if !(MIN_HARDWARE_CHANNELS..=MAX_HARDWARE_CHANNELS).contains(&channels) {
            return Err(format!(
                "Sample channel count must be within {MIN_HARDWARE_CHANNELS}..={MAX_HARDWARE_CHANNELS}, got {channels}"
            ));
        }
        if pcm_interleaved.len() < channels {
            return Err(String::from(
                "Sample PCM buffer must contain at least one frame",
            ));
        }
        if !pcm_interleaved.len().is_multiple_of(channels) {
            return Err(format!(
                "Sample PCM buffer length ({}) must be a multiple of channels ({channels})",
                pcm_interleaved.len()
            ));
        }
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return Err(format!(
                "Sample rate must be a positive finite number, got {sample_rate}"
            ));
        }
        let sanitized_sr = sanitize_sample_rate_hz(sample_rate);
        let arc_pcm = Arc::new(pcm_interleaved.to_vec());
        let entry = self
            .nodes
            .get_mut(&node_id)
            .ok_or_else(|| format!("Node {node_id} has not been spawned"))?;
        let uuid = entry.uuid;
        let payload = EmbeddedSamplePayload {
            root_note,
            pcm_data: Arc::clone(&arc_pcm),
            sample_rate: sanitized_sr,
            channels,
        };
        if let Some(existing) = entry
            .loaded_samples
            .iter_mut()
            .find(|s| s.root_note == root_note)
        {
            *existing = payload;
        } else {
            entry.loaded_samples.push(payload);
        }
        let msg = GraphMessage::LoadSample {
            note: root_note,
            data: arc_pcm,
            sample_rate: Some(sanitized_sr),
            channels: Some(channels),
            note_range: Some((0, MAX_MIDI_NOTE)),
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        };
        self.dispatch_command(AudioCommand::SendNodeMessage(uuid, msg));
        Ok(true)
    }

    /// Deterministically resets all DSP nodes, delay lines, feedback buffers, and transport
    /// counters while preserving topology, modulation bindings, parameter values, and loaded
    /// `Sampler` PCM buffers.
    pub fn reset(&mut self) {
        self.update_telemetry(0.0, 0.0, 0.0);
        self.planar_left_buf.fill(0.0);
        self.planar_right_buf.fill(0.0);
        for entry in self.nodes.values_mut() {
            entry.active_midi_notes = [0; MIDI_CHANNEL_COUNT];
        }
        let Some(mut state) = self.state.take() else {
            return;
        };
        for entry in self.nodes.values() {
            match instantiate_module_node(&entry.requested_type) {
                Ok((_, mut fresh_node)) => {
                    fresh_node.activate(f64::from(self.sample_rate), ACTIVATE_MAX_FRAMES);
                    let mut bypassed_flag = false;
                    for ((param_name, &val), &was_set) in entry
                        .fast_param_names
                        .iter()
                        .zip(&entry.fast_param_values)
                        .zip(&entry.fast_param_set)
                    {
                        if was_set {
                            fresh_node.set_parameter(param_name.as_ref(), DataValue::Control(val));
                            if param_name.as_ref() == "bypass" {
                                let byp = val >= 0.5;
                                fresh_node.set_bypass(byp);
                                fresh_node.handle_message(GraphMessage::SetBypass(byp));
                                bypassed_flag = byp;
                            }
                        }
                    }
                    for sample in &entry.loaded_samples {
                        fresh_node.handle_message(GraphMessage::LoadSample {
                            note: sample.root_note,
                            data: Arc::clone(&sample.pcm_data),
                            sample_rate: Some(sample.sample_rate),
                            channels: Some(sample.channels),
                            note_range: Some((0, MAX_MIDI_NOTE)),
                            velocity_range: None,
                            base_bpm: None,
                            layer: 0,
                        });
                    }
                    let internal = crate::AudioThreadState::node_uses_internal_smoothed_bypass(
                        fresh_node.as_ref(),
                    );
                    if let Some(&dense_id) = state.node_id_to_dense.get(&entry.uuid) {
                        if let Some(slot) = state.nodes.get_mut(dense_id) {
                            *slot = Some(fresh_node);
                        }
                        if let Some(entry_slot) = state.node_bypass_entries.get_mut(dense_id) {
                            entry_slot.rendered_once = false;
                        }
                        state.record_engine_node_bypass(
                            dense_id,
                            entry.uuid,
                            bypassed_flag && !internal,
                        );
                    }
                }
                Err(err) => {
                    crate::logging::warn!("reset node fallback: {err}");
                    if let Some(&dense_id) = state.node_id_to_dense.get(&entry.uuid)
                        && let Some(Some(existing)) = state.nodes.get_mut(dense_id)
                    {
                        existing.reset();
                    }
                }
            }
        }
        state.command_scratch.clear();
        state.single_midi_scratch.clear();
        state.all_midi_scratch.clear();
        state.unified_event_queue = UnifiedEventQueue::new();
        state.input_delays.clear();
        state.feedback_storage.clear();
        state.node_silent_samples.fill(0);
        for (dense_id, fade) in state.node_bypass_fades.iter_mut().enumerate() {
            let keep_bypassed = state
                .node_bypass_entries
                .get(dense_id)
                .is_some_and(|e| e.bypassed);
            *fade = if keep_bypassed { 1.0 } else { 0.0 };
        }
        state.transport.position = 0.0;
        state.transport.position_samples = 0;
        state.transport.bar_beat = 0.0;
        state.ensure_allocations(ACTIVATE_MAX_FRAMES, true);
        self.state = Some(state);
    }

    /// Drains deferred garbage-collection queues outside the real-time callback.
    pub fn poll_gc(&mut self) {
        if let Some(ref mut state) = self.state {
            if let Some(gc_q) = &state.custom_msg_gc_queue {
                while gc_q.pop().is_some() {}
            }
            if let Some(gc_q) = &state.arranger_gc_queue {
                while gc_q.pop().is_some() {}
            }
            if let Some(gc_q) = &state.node_gc_queue {
                while gc_q.pop().is_some() {}
            }
        }
    }

    fn resolve_wire_endpoints_typed(
        &self,
        from_node: u32,
        from_port: &str,
        to_node: u32,
        to_port: &str,
    ) -> Result<(NodeId, String, NodeId, String), EmbeddedGraphError> {
        let src_entry = self
            .nodes
            .get(&from_node)
            .ok_or(EmbeddedGraphError::NodeNotFound { node_id: from_node })?;
        let tgt_entry = self
            .nodes
            .get(&to_node)
            .ok_or(EmbeddedGraphError::NodeNotFound { node_id: to_node })?;
        let resolved_from = resolve_output_port_typed(from_node, &src_entry.definition, from_port)?;
        let resolved_to = resolve_input_port_typed(
            to_node,
            &tgt_entry.canonical_module,
            &tgt_entry.definition,
            to_port,
        )?;
        Ok((src_entry.uuid, resolved_from, tgt_entry.uuid, resolved_to))
    }

    fn resolve_wire_endpoints(
        &self,
        from_node: u32,
        from_port: &str,
        to_node: u32,
        to_port: &str,
    ) -> Result<(NodeId, String, NodeId, String), String> {
        let src_entry = self
            .nodes
            .get(&from_node)
            .ok_or_else(|| format!("Source node {from_node} has not been spawned"))?;
        let tgt_entry = self
            .nodes
            .get(&to_node)
            .ok_or_else(|| format!("Target node {to_node} has not been spawned"))?;
        let resolved_from = resolve_output_port_name(from_node, &src_entry.definition, from_port)?;
        let resolved_to = resolve_input_port_name(
            to_node,
            &tgt_entry.canonical_module,
            &tgt_entry.definition,
            to_port,
        )?;
        Ok((src_entry.uuid, resolved_from, tgt_entry.uuid, resolved_to))
    }

    pub(crate) fn rebuild_topology(&mut self) -> Result<(), String> {
        let mut node_ids = Vec::with_capacity(self.nodes.len());
        let mut definitions = Vec::with_capacity(self.nodes.len());
        for entry in self.nodes.values() {
            node_ids.push(entry.uuid);
            definitions.push((entry.uuid, entry.definition.clone()));
        }
        let (mut compiled_wires, mut execution_order) =
            compile_topology(&node_ids, &self.wires, &definitions)?;

        if !self.modulations.is_empty() {
            let mut scheduler = GraphScheduler::default();
            for (id, def) in &definitions {
                if is_non_clusterable_def(def) {
                    scheduler.non_clusterable.insert(*id);
                }
            }
            let mut sched_wires: Vec<crate::graph::Wire> = compiled_wires
                .iter()
                .map(|rw| crate::graph::Wire {
                    output_node: rw.source,
                    output_port: rw.source_port,
                    input_node: rw.target,
                    input_port: rw.target_port,
                })
                .collect();
            for m in &self.modulations {
                scheduler.non_clusterable.insert(m.source_node);
                scheduler.non_clusterable.insert(m.target_node);
                sched_wires.push(crate::graph::Wire {
                    output_node: m.source_node,
                    output_port: m.source_port,
                    input_node: m.target_node,
                    input_port: m.target_port,
                });
            }
            scheduler.analyze_graph(&node_ids, &sched_wires);
            execution_order = scheduler.execution_order;
            let loc_map = GraphScheduler::build_node_location_map(&execution_order);
            for rw in &mut compiled_wires {
                rw.feedback =
                    GraphScheduler::is_feedback_wire_with_map(&loc_map, &rw.source, &rw.target);
            }

            // `ZdfFilterNode` implements `GraphNode` manually and reads audio-rate modulation
            // from its optional `DataType::Audio` input ports (`cutoff`, `resonance`, `drive`).
            for m in &self.modulations {
                if m.amount.abs() <= f32::EPSILON {
                    continue;
                }
                let Some(tgt_entry) = self.nodes.values().find(|e| e.uuid == m.target_node) else {
                    continue;
                };
                if tgt_entry.canonical_module != MODULE_ZDF_FILTER {
                    continue;
                }
                if let Some(port_idx) = tgt_entry.definition.inputs.iter().position(|p| {
                    p.name.eq_ignore_ascii_case(&m.target_parameter)
                        && p.data_types.contains(&DataType::Audio)
                }) {
                    let already_fed = compiled_wires
                        .iter()
                        .any(|w| w.target == m.target_node && w.target_port == port_idx);
                    if !already_fed {
                        compiled_wires.push(RenderWire {
                            source: m.source_node,
                            source_port: m.source_port,
                            target: m.target_node,
                            target_port: port_idx,
                            feedback: GraphScheduler::is_feedback_wire_with_map(
                                &loc_map,
                                &m.source_node,
                                &m.target_node,
                            ),
                        });
                    }
                }
            }
        }

        self.dispatch_command(AudioCommand::UpdateTopology {
            wires: compiled_wires,
            execution_order,
            definitions,
            modulations: self.modulations.clone(),
        });
        if let Some(ref mut state) = self.state {
            state.ensure_allocations(ACTIVATE_MAX_FRAMES, true);
        }
        Ok(())
    }

    pub(crate) fn compute_dag_latency_fallback(&self) -> u32 {
        let Some(ref state) = self.state else {
            return 0;
        };
        let mut node_lat: BTreeMap<NodeId, u32> = BTreeMap::new();
        for entry in self.nodes.values() {
            let own = state
                .node_id_to_dense
                .get(&entry.uuid)
                .and_then(|&d| state.nodes.get(d))
                .and_then(Option::as_deref)
                .map_or(0, GraphNode::latency_samples);
            node_lat.insert(entry.uuid, own);
        }
        let mut path_lat = node_lat.clone();
        for _ in 0..self.nodes.len() {
            let mut changed = false;
            for wire in &self.wires {
                if let (Some(&src_total), Some(&tgt_own)) = (
                    path_lat.get(&wire.source_node),
                    node_lat.get(&wire.target_node),
                ) {
                    let candidate = src_total.saturating_add(tgt_own);
                    if let Some(slot) = path_lat.get_mut(&wire.target_node)
                        && candidate > *slot
                    {
                        *slot = candidate;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        if let Some(lat) = self
            .master_node_id
            .and_then(|master_id| self.nodes.get(&master_id))
            .and_then(|entry| path_lat.get(&entry.uuid).copied())
        {
            return lat;
        }
        path_lat.values().fold(0_u32, |acc, &lat| acc.max(lat))
    }
}
