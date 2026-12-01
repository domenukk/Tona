//! Cold (non-per-block) `AudioCommand` handlers extracted out of [`super::AudioThreadState::handle_command`].
//!
//! Marking these setup, topology, routing, plugin, sample-loading, and tracking-tap handlers
//! `#[cold] #[inline(never)]` prevents LLVM from coalescing their large stack temporaries
//! (notably `StreamingLinearResampler`'s `~4.1 KiB` sinc history buffer in `handle_add_tracking_tap`)
//! into the hot real-time `handle_command` prologue on Core 1.

use alloc::{borrow::Cow, boxed::Box, string::String, sync::Arc, vec::Vec};

use super::{
    super::{
        AudioCommand, AudioThreadState, ExecutionUnit, GraphMessage, GraphNode,
        InternalTrackingTap, NodeDefinition, NodeId, RenderExecutionUnit, ResolvedSendRouting,
        UndoAction,
    },
    push_to_gc_queue,
};

/// Scratch buffer length (samples) allocated per direct-to-disk tracking tap resampler.
const TRACKING_TAP_RESAMPLE_SCRATCH_LEN: usize = 4096;

/// Default stereo channel count for tracking tap resamplers.
const DEFAULT_TAP_CHANNELS: usize = 2;

/// Number of clip-launcher tracks stopped by `BackToArrangement`.
#[cfg(feature = "all_modules")]
const CLIP_LAUNCHER_STOP_TRACK_COUNT: usize = 32;

/// Compact payload forwarded from `AudioCommand::LoadSample` to [`AudioThreadState::handle_load_sample_cmd`].
pub(super) struct LoadSampleCmd {
    pub(super) node_id: NodeId,
    pub(super) note: u8,
    pub(super) data: Arc<Vec<f32>>,
    pub(super) sample_rate: Option<f32>,
    pub(super) channels: Option<usize>,
    pub(super) base_bpm: Option<f32>,
    pub(super) layer: u8,
}

impl AudioThreadState {
    fn reserve_input_refs_for_def(&mut self, input_count: usize) {
        #[cfg(feature = "std")]
        if crate::safety::is_in_real_time_context() {
            return;
        }
        if self.input_refs_scratch.capacity() < input_count {
            self.input_refs_scratch
                .reserve(input_count - self.input_refs_scratch.len());
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_spawn_node(&mut self, id: NodeId, mut node: Box<dyn GraphNode>) {
        const EMBEDDED_BUILD: bool = cfg!(any(target_os = "none", feature = "embedded-dsp"));
        let mut def = node.definition();
        if EMBEDDED_BUILD {
            def.compact_for_runtime();
        }
        self.reserve_input_refs_for_def(def.inputs.len());
        if let Some(&existing_dense) = self.node_id_to_dense.get(&id)
            && let Some(Some(existing_node)) = self.nodes.get_mut(existing_dense)
            && existing_node.definition().name == def.name
        {
            for param in node.parameters() {
                if let Some(val) = node.get_parameter(&param.name) {
                    existing_node.set_parameter(&param.name, val);
                }
            }
            if existing_dense < self.node_definitions.len() {
                self.node_definitions[existing_dense] = Some(def);
            }
            self.cache_fader_param_indices_for_dense(existing_dense);
            let param_count = self.nodes[existing_dense]
                .as_ref()
                .map_or(0, |n| n.parameters().len().min(u8::MAX as usize) as u8);
            if existing_dense >= self.node_param_counts.len() {
                self.node_param_counts.resize(existing_dense + 1, 0);
            }
            self.node_param_counts[existing_dense] = param_count;
            push_to_gc_queue(
                self.node_gc_queue.as_ref(),
                &mut self.deferred_drop_producer,
                self.deferred_drop_consumer.as_mut(),
                node,
            );
            return;
        }

        node.activate(self.sample_rate, crate::buffer_pool::MAX_FRAMES);

        let dense_id = if let Some(&existing_dense) = self.node_id_to_dense.get(&id)
            && existing_dense < self.nodes.len()
        {
            if let Some(old_node) = self.nodes[existing_dense].replace(node) {
                push_to_gc_queue(
                    self.node_gc_queue.as_ref(),
                    &mut self.deferred_drop_producer,
                    self.deferred_drop_consumer.as_mut(),
                    old_node,
                );
            }
            if existing_dense < self.dense_to_id.len() {
                self.dense_to_id[existing_dense] = id;
            }
            existing_dense
        } else if let Some(reused_idx) = self.nodes.iter().position(Option::is_none) {
            self.nodes[reused_idx] = Some(node);
            if reused_idx < self.dense_to_id.len() {
                self.dense_to_id[reused_idx] = id;
            } else {
                self.dense_to_id.resize(reused_idx + 1, id);
            }
            reused_idx
        } else {
            let new_idx = self.nodes.len();
            self.nodes.push(Some(node));
            self.dense_to_id.push(id);
            new_idx
        };

        self.node_id_to_dense.insert(id, dense_id);
        if dense_id >= self.node_definitions.len() {
            self.node_definitions.resize(dense_id + 1, None);
        }
        self.node_definitions[dense_id] = Some(def);
        if dense_id >= self.parameter_overrides.len() {
            self.parameter_overrides.resize(
                dense_id + 1,
                [false; crate::graph::context::MAX_NODE_PARAMS],
            );
        } else {
            self.parameter_overrides[dense_id] = [false; crate::graph::context::MAX_NODE_PARAMS];
        }
        if !EMBEDDED_BUILD || self.global_automation_mode != crate::data_model::AutomationMode::Read
        {
            if dense_id >= self.node_automation_modes.len() {
                self.node_automation_modes.resize(dense_id + 1, None);
            } else {
                self.node_automation_modes[dense_id] = None;
            }
            if dense_id >= self.param_automation_states.len() {
                self.param_automation_states.resize(
                    dense_id + 1,
                    [crate::data_model::ParamAutomationState::default();
                        crate::graph::context::MAX_NODE_PARAMS],
                );
            } else {
                self.param_automation_states[dense_id] =
                    [crate::data_model::ParamAutomationState::default();
                        crate::graph::context::MAX_NODE_PARAMS];
            }
        } else if dense_id < self.node_automation_modes.len() {
            self.node_automation_modes[dense_id] = None;
        }
        self.cache_fader_param_indices_for_dense(dense_id);
        let param_count = self.nodes[dense_id]
            .as_ref()
            .map_or(0, |n| n.parameters().len().min(u8::MAX as usize) as u8);
        if dense_id >= self.node_param_counts.len() {
            self.node_param_counts.resize(dense_id + 1, 0);
        }
        self.node_param_counts[dense_id] = param_count;
        if dense_id < self.node_silent_samples.len() {
            self.node_silent_samples[dense_id] = 0;
        }
        if dense_id < self.node_bypass_fades.len() {
            self.node_bypass_fades[dense_id] = 0.0;
        }
        if self.pending_master_output_node == Some(id) {
            self.master_output_node = Some(dense_id);
            self.pending_master_output_node = None;
        }
        if let Some(undo_q) = &self.undo_queue
            && let Err(e) = undo_q.push(UndoAction::NodeSpawned(id))
        {
            crate::logging::error!("Failed to push NodeSpawned to undo queue: {e:?}");
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_despawn_node(&mut self, id: NodeId) {
        if let Some(pending_node) = self.pending_nodes.remove(&id) {
            push_to_gc_queue(
                self.node_gc_queue.as_ref(),
                &mut self.deferred_drop_producer,
                self.deferred_drop_consumer.as_mut(),
                pending_node,
            );
            return;
        }
        if let Some(&dense_id) = self.node_id_to_dense.get(&id)
            && dense_id < self.nodes.len()
        {
            if let Some(n) = self.nodes[dense_id].take() {
                if let Some(undo_q) = &self.undo_queue {
                    if let Err(e) = undo_q.push(UndoAction::NodeDespawned(id, n)) {
                        crate::logging::error!("Failed to push NodeDespawned to undo queue: {e:?}");
                        if let UndoAction::NodeDespawned(_, returned_node) = e {
                            push_to_gc_queue(
                                self.node_gc_queue.as_ref(),
                                &mut self.deferred_drop_producer,
                                self.deferred_drop_consumer.as_mut(),
                                returned_node,
                            );
                        }
                    }
                } else {
                    push_to_gc_queue(
                        self.node_gc_queue.as_ref(),
                        &mut self.deferred_drop_producer,
                        self.deferred_drop_consumer.as_mut(),
                        n,
                    );
                }
            }
            if self.master_output_node == Some(dense_id) {
                self.master_output_node = None;
                self.arm_master_disconnect_fade();
            }
            if self.pending_master_output_node == Some(id) {
                self.pending_master_output_node = None;
            }
            self.hardware_routing.routes.remove(&id);
            self.node_to_track_id.remove(&id);
            self.track_output_nodes
                .retain(|_, &mut out_id| out_id != id);
            self.track_pre_fader_nodes
                .retain(|_, &mut pre_id| pre_id != id);
            self.track_first_fx_nodes
                .retain(|_, &mut fx_id| fx_id != id);
            self.track_input_routings.retain(|_, routing| {
                !matches!(
                    routing,
                    crate::track::TrackInputRouting::NodeOutput(nid, _) if *nid == id
                )
            });
            self.track_output_routings.retain(|_, routing| {
                !matches!(
                    routing,
                    crate::track::TrackOutputRouting::TargetNode(nid, _) if *nid == id
                )
            });
            for sends in self.track_sends.values_mut() {
                sends.retain(|s| s.target_node != id);
            }
            self.topology_wires
                .retain(|w| w.source != id && w.target != id);
            self.topology_modulations
                .retain(|m| m.source_node != id && m.target_node != id);
            if dense_id < self.node_bypass_fades.len() {
                self.node_bypass_fades[dense_id] = 1.0;
            }
            if dense_id < self.node_silent_samples.len() {
                self.node_silent_samples[dense_id] = 0;
            }
            if dense_id < self.node_definitions.len() {
                self.node_definitions[dense_id] = None;
            }
            if dense_id < self.node_allocations.len() {
                self.node_allocations[dense_id] = None;
            }
            if dense_id < self.input_delays.len()
                && let Some(mut delay_map) = self.input_delays[dense_id].take()
            {
                for (_, delay_opt) in delay_map.drain() {
                    if let Some(displaced) = delay_opt {
                        push_to_gc_queue(
                            self.delay_gc_queue.as_ref(),
                            &mut self.deferred_drop_producer,
                            self.deferred_drop_consumer.as_mut(),
                            displaced,
                        );
                    }
                }
                self.retire_deferred_drop(Box::new(delay_map));
            }
            if dense_id < self.tracking_taps.len() {
                self.tracking_taps[dense_id] = None;
            }
            if dense_id < self.faulty_nodes.len() {
                self.faulty_nodes[dense_id] = false;
            }
            if dense_id < self.input_delay_frames.len() {
                self.input_delay_frames[dense_id] = None;
            }
            if dense_id < self.path_latency_scratch.len() {
                self.path_latency_scratch[dense_id] = None;
            }
            if dense_id < self.node_automation_ports.len() {
                self.node_automation_ports[dense_id] = None;
            }
            if dense_id < self.node_parameter_automations.len() {
                self.node_parameter_automations[dense_id] = None;
            }
            if dense_id < self.node_modulations.len() {
                self.node_modulations[dense_id] = None;
            }
            if let Some(overrides) = self.parameter_overrides.get_mut(dense_id) {
                *overrides = [false; crate::graph::context::MAX_NODE_PARAMS];
            }
            if let Some(slot) = self.node_fader_param_indices.get_mut(dense_id) {
                *slot = None;
            }
            if let Some(slot) = self.node_param_counts.get_mut(dense_id) {
                *slot = 0;
            }
            if let Some(slot) = self.node_automation_modes.get_mut(dense_id) {
                *slot = None;
            }
            if let Some(states) = self.param_automation_states.get_mut(dense_id) {
                *states = [crate::data_model::ParamAutomationState::default();
                    crate::graph::context::MAX_NODE_PARAMS];
            }
            self.modulation_runtime.clear_node(dense_id);
            let removed = self.node_id_to_dense.remove(&id);
            crate::logging::debug!("DespawnNode removed mapping for {id:?}: {removed:?}");
        }
    }

    /// Processes an `UpdateTopology` command, rebuilding the execution graph.
    ///
    /// Runs on the audio thread only on user-driven graph rewiring events
    /// (adding/removing FX, changing engine mode, loading a project) — not per audio block.
    #[cold]
    #[inline(never)]
    pub(super) fn handle_update_topology(
        &mut self,
        wires: Vec<crate::commands::RenderWire>,
        execution_order: Vec<Vec<ExecutionUnit>>,
        definitions: Vec<(NodeId, NodeDefinition)>,
        modulations: Vec<crate::graph::patch::ModulationBinding>,
    ) {
        self.topology_wires = wires;
        self.topology_modulations = modulations;
        self.topology_execution_order = execution_order
            .into_iter()
            .map(|layer| {
                layer
                    .into_iter()
                    .filter_map(|u| match u {
                        ExecutionUnit::Node(id) => {
                            let Some(dense) = self.resolve_dense_id(id) else {
                                crate::logging::warn!(
                                    "UpdateTopology: NodeId {id:?} not found, skipping"
                                );
                                return None;
                            };
                            Some(RenderExecutionUnit::Node(dense))
                        }
                        ExecutionUnit::Chain(c) => {
                            let chain: Vec<_> = c
                                .into_iter()
                                .filter_map(|id| {
                                    let dense = self.resolve_dense_id(id);
                                    if dense.is_none() {
                                        crate::logging::warn!(
                                            "UpdateTopology: chain NodeId {id:?} not found, skipping"
                                        );
                                    }
                                    dense
                                })
                                .collect();
                            if chain.is_empty() {
                                None
                            } else {
                                Some(RenderExecutionUnit::Chain(chain))
                            }
                        }
                    })
                    .collect()
            })
            .collect();

        #[cfg(all(feature = "jit", feature = "std"))]
        self.update_topology_jit();

        for (id, mut def) in definitions {
            let Some(dense_id) = self.resolve_dense_id(id) else {
                crate::logging::warn!(
                    "UpdateTopology: definition for NodeId {id:?} not found, skipping"
                );
                continue;
            };
            if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
                def.compact_for_runtime();
            }
            self.reserve_input_refs_for_def(def.inputs.len());
            if dense_id >= self.node_definitions.len() {
                self.node_definitions.resize(dense_id + 1, None);
            }
            self.node_definitions[dense_id] = Some(def);
        }
    }

    #[cfg(all(feature = "jit", feature = "std"))]
    fn update_topology_jit(&mut self) {
        for (chain_key, obsolete) in self.jit_chains.drain() {
            let result =
                self.async_jit
                    .tx
                    .send(crate::jit::async_compiler::JitWorkerMessage::DropChainKey(
                        chain_key, obsolete,
                    ));
            if let Err(e) = result {
                crate::logging::error!("JIT Drop channel send failed: {e:?}");
            }
        }
        let sequence = self
            .async_jit
            .sequence_counter
            .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        for layer in &self.topology_execution_order {
            for unit in layer {
                if let RenderExecutionUnit::Chain(chain) = unit {
                    let mut chain_wrappers = Vec::new();
                    let mut valid = true;
                    for &dense_id in chain {
                        if let Some(node) = self.nodes[dense_id].as_ref() {
                            let wrap = crate::jit::get_wrapper_for_node(node.as_ref());
                            chain_wrappers.push(wrap.map(|w| w as *const () as usize));
                        } else {
                            valid = false;
                            break;
                        }
                    }
                    if valid {
                        let req = crate::jit::async_compiler::JitCompileRequest {
                            chain: chain.clone(),
                            sequence,
                            wrappers: chain_wrappers,
                        };
                        let result = self
                            .async_jit
                            .tx
                            .send(crate::jit::async_compiler::JitWorkerMessage::Compile(req));
                        if let Err(e) = result {
                            crate::logging::error!("JIT Compile channel send failed: {e:?}");
                        }
                    }
                }
            }
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_add_midi_mapping(
        &mut self,
        binding: crate::events::MidiBinding,
        mapping: crate::commands::MidiParameterMapping,
    ) {
        self.midi_mappings.entry(binding).or_default().push(mapping);
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_remove_midi_mapping(&mut self, binding: crate::events::MidiBinding) {
        let removed = self.midi_mappings.remove(&binding);
        crate::logging::debug!(
            "RemoveMidiMapping {binding:?}: removed={}",
            removed.is_some()
        );
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_load_sample_cmd(&mut self, cmd: LoadSampleCmd) {
        let LoadSampleCmd {
            node_id: id,
            note,
            data,
            sample_rate,
            channels,
            base_bpm,
            layer,
        } = cmd;
        let msg = GraphMessage::LoadSample {
            note,
            data,
            sample_rate,
            channels,
            note_range: None,
            velocity_range: None,
            base_bpm,
            layer,
        };
        if let Some(dense_id) = self.resolve_dense_id(id) {
            if let Some(node) = self.nodes.get_mut(dense_id).and_then(|o| o.as_mut()) {
                node.handle_message(msg);
            }
        } else {
            crate::logging::warn!("LoadSample: NodeId {id:?} not found");
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_load_plugin(&mut self, id: NodeId, path: String) {
        if let Some(dense_id) = self.resolve_dense_id(id) {
            if let Some(node) = self.nodes.get_mut(dense_id).and_then(|o| o.as_mut()) {
                node.handle_message(GraphMessage::LoadPlugin { path });
            }
        } else {
            crate::logging::warn!("LoadPlugin: NodeId {id:?} not found");
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_load_plugin_blob(&mut self, id: NodeId, data: Vec<u8>) {
        if let Some(dense_id) = self.resolve_dense_id(id) {
            if let Some(node) = self.nodes.get_mut(dense_id).and_then(|o| o.as_mut()) {
                node.handle_message(GraphMessage::LoadPluginBlob {
                    data: Arc::new(data),
                });
            }
        } else {
            crate::logging::warn!("LoadPluginBlob: NodeId {id:?} not found");
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_set_parameter_override(
        &mut self,
        node_id: NodeId,
        param_name: Cow<'static, str>,
        active: bool,
    ) {
        if let Some(dense_id) = self.resolve_dense_id(node_id) {
            if dense_id >= self.parameter_overrides.len() {
                self.parameter_overrides.resize(
                    dense_id + 1,
                    [false; crate::graph::context::MAX_NODE_PARAMS],
                );
            }
            // Resolve param name -> local index at command time (NOT in hot path).
            if let Some(local_idx) = self.resolve_param_local_idx(
                dense_id,
                &crate::data_model::ParameterId::Custom(param_name),
            ) && let Some(slot) = self
                .parameter_overrides
                .get_mut(dense_id)
                .and_then(|arr| arr.get_mut(local_idx as usize))
            {
                *slot = active;
            }
        } else {
            crate::logging::warn!("SetParameterOverride: NodeId {node_id:?} not found");
        }
    }

    #[cfg(feature = "all_modules")]
    #[cold]
    #[inline(never)]
    pub(super) fn handle_update_arranger(
        &mut self,
        state: Box<crate::modules::arranger::ArrangerState>,
    ) {
        let old_state = core::mem::replace(&mut self.arranger.state, state);
        push_to_gc_queue(
            self.arranger_gc_queue.as_ref(),
            &mut self.deferred_drop_producer,
            self.deferred_drop_consumer.as_mut(),
            old_state,
        );
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_add_tracking_tap(
        &mut self,
        node_id: NodeId,
        port_name: Cow<'static, str>,
        producer: crate::graph::SendProducer<f32>,
        target_rate: Option<f64>,
    ) {
        let resampler = target_rate.map(|tr| {
            crate::resample::StreamingLinearResampler::new(
                self.sample_rate,
                tr,
                DEFAULT_TAP_CHANNELS,
            )
        });
        if let Some(dense_id) = self.resolve_dense_id(node_id) {
            if dense_id >= self.tracking_taps.len() {
                self.tracking_taps.resize_with(dense_id + 1, || None);
            }
            let taps = self.tracking_taps[dense_id].get_or_insert_with(Vec::new);
            taps.push(InternalTrackingTap {
                port_name,
                producer,
                resampler,
                resample_scratch: alloc::vec![0.0; TRACKING_TAP_RESAMPLE_SCRATCH_LEN],
            });
        } else {
            crate::logging::warn!("AddTrackingTap: NodeId {node_id:?} not found");
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_remove_tracking_tap(&mut self, node_id: NodeId, port_name: &str) {
        if let Some(dense_id) = self.resolve_dense_id(node_id) {
            if dense_id < self.tracking_taps.len()
                && let Some(taps) = self.tracking_taps[dense_id].as_mut()
            {
                taps.retain(|t| t.port_name != port_name);
            }
        } else {
            crate::logging::warn!("RemoveTrackingTap: NodeId {node_id:?} not found");
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_update_track_routing(&mut self, data: crate::commands::TrackRoutingData) {
        let crate::commands::TrackRoutingData {
            track_id,
            input,
            output_node,
            output_routing,
            first_fx_node,
            sends,
        } = data;

        self.apply_track_input_routing(track_id, input);
        self.apply_track_output_routing(track_id, output_node, output_routing);
        self.apply_track_first_fx(track_id, first_fx_node);
        self.apply_track_sends(track_id, sends);

        // Feedback loop detection.
        let back_edges = self.get_routing_back_edges();
        if !back_edges.is_empty() {
            crate::logging::warn!(
                "Feedback loop detected for track {track_id}. Engaging 1-block (Z^-1) delay buffer."
            );
        }
        self.active_routing_back_edges = back_edges;
    }

    fn apply_track_input_routing(
        &mut self,
        track_id: usize,
        input: Option<crate::track::TrackInputRouting>,
    ) {
        if let Some(i) = input {
            self.track_input_routings.insert(track_id, i);
        } else {
            self.track_input_routings.remove(&track_id);
        }
    }

    fn apply_track_output_routing(
        &mut self,
        track_id: usize,
        output_node: Option<NodeId>,
        output_routing: Option<crate::track::TrackOutputRouting>,
    ) {
        if let Some(o) = output_node {
            self.track_output_nodes.insert(track_id, o);
            // Update reverse lookup for O(1) send target resolution.
            self.node_to_track_id.insert(o, track_id);
            if let Some(dense_id) = self.resolve_dense_id(o) {
                self.cache_fader_param_indices_for_dense(dense_id);
            }
        } else if let Some(old_node) = self.track_output_nodes.remove(&track_id) {
            self.node_to_track_id.remove(&old_node);
        }
        if let Some(o) = output_routing {
            self.track_output_routings.insert(track_id, o);
        } else {
            self.track_output_routings.remove(&track_id);
        }
        self.refresh_track_output_dense_cache();
    }

    fn apply_track_first_fx(&mut self, track_id: usize, first_fx_node: Option<NodeId>) {
        if let Some(f) = first_fx_node {
            self.track_first_fx_nodes.insert(track_id, f);
            // Update reverse lookup for O(1) send target resolution.
            self.node_to_track_id.insert(f, track_id);
        } else if let Some(old_node) = self.track_first_fx_nodes.remove(&track_id) {
            self.node_to_track_id.remove(&old_node);
        }
    }

    fn apply_track_sends(
        &mut self,
        track_id: usize,
        sends: Option<Vec<crate::track::SendRouting>>,
    ) {
        if let Some(s) = sends {
            let mut resolved_sends = Vec::with_capacity(s.len());
            for send in s {
                if let Some(&dense_id) = self.node_id_to_dense.get(&send.target_node)
                    && let Some(Some(def)) = self.node_definitions.get(dense_id)
                    && let Some(port_idx) =
                        def.inputs.iter().position(|p| p.name == send.target_port)
                {
                    if let Some(gain_id) = send.gain_node_id
                        && let Some(gain_dense) = self.resolve_dense_id(gain_id)
                    {
                        self.cache_fader_param_indices_for_dense(gain_dense);
                    }
                    resolved_sends.push(ResolvedSendRouting {
                        target_node: send.target_node,
                        target_port_idx: port_idx,
                        amount: send.amount,
                        post_fx: send.post_fx,
                        post_fader: send.post_fader,
                        gain_node_id: send.gain_node_id,
                    });
                } else {
                    crate::logging::warn!(
                        "Failed to resolve send target port: {} for node {:?}",
                        send.target_port,
                        send.target_node
                    );
                }
            }
            self.track_sends.insert(track_id, resolved_sends);
        } else {
            self.track_sends.remove(&track_id);
        }
    }

    /// Finds the `ClipLauncher` node's `dense_id`.
    fn find_clip_launcher_node(&self) -> Option<usize> {
        for (dense_id, _) in self.nodes.iter().enumerate() {
            if let Some(Some(def)) = self.node_definitions.get(dense_id)
                && def.name == "ClipLauncher"
            {
                return Some(dense_id);
            }
        }
        None
    }

    /// Sends a custom message to a node at `dense_id` and GC-queues the `Arc`.
    fn send_clip_launcher_message(
        &mut self,
        dense_id: usize,
        msg: impl crate::graph::CustomGraphMessage + 'static,
    ) {
        let arc: Arc<dyn crate::graph::CustomGraphMessage> = Arc::new(msg);
        let graph_msg = crate::graph::GraphMessage::Custom(arc.clone());
        if let Some(node) = self.nodes.get_mut(dense_id).and_then(|o| o.as_mut()) {
            node.handle_message(graph_msg);
            push_to_gc_queue(
                self.custom_msg_gc_queue.as_ref(),
                &mut self.deferred_drop_producer,
                self.deferred_drop_consumer.as_mut(),
                arc,
            );
        }
    }

    fn handle_play_clip(&mut self, track_index: usize, scene_index: usize) {
        crate::logging::info!("PlayClip received: track={track_index}, scene={scene_index}");
        if let Some(dense_id) = self.find_clip_launcher_node() {
            let msg = crate::modules::clip_launcher::ClipLauncherMessage::TriggerClip {
                track: track_index,
                slot: scene_index,
            };
            self.send_clip_launcher_message(dense_id, msg);
        } else {
            crate::logging::warn!("ClipLauncher node not found!");
        }
    }

    fn handle_record_clip(&mut self, track_index: usize, scene_index: usize) {
        #[cfg(feature = "all_modules")]
        self.arranger.state.set_track_override(track_index, true);
        crate::logging::info!("RecordClip received: track={track_index}, scene={scene_index}");
        if let Some(dense_id) = self.find_clip_launcher_node() {
            let msg = crate::modules::clip_launcher::ClipLauncherMessage::RecordClip {
                track: track_index,
                slot: scene_index,
            };
            self.send_clip_launcher_message(dense_id, msg);
        } else {
            crate::logging::warn!("ClipLauncher node not found!");
        }
    }

    #[cfg(feature = "all_modules")]
    #[cold]
    #[inline(never)]
    pub(super) fn handle_play_scene(&mut self, scene_index: usize) {
        crate::logging::info!("PlayScene received: scene={scene_index}");
        if let Some(dense_id) = self.find_clip_launcher_node() {
            let msg = crate::modules::clip_launcher::ClipLauncherMessage::LaunchScene {
                scene: scene_index,
            };
            self.send_clip_launcher_message(dense_id, msg);
        } else {
            crate::logging::warn!("ClipLauncher node not found!");
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_update_vca_group(&mut self, vca_group_id: usize, volume: f32, mute: bool) {
        if let Some(group) = self.vca_groups.get_mut(&vca_group_id) {
            group.volume = volume;
            group.mute = mute;
        } else {
            self.vca_groups.insert(
                vca_group_id,
                crate::track::VcaGroup {
                    id: vca_group_id,
                    name: alloc::format!("VCA {vca_group_id}"),
                    volume,
                    mute,
                },
            );
        }
    }

    /// Handles track/clip management commands.
    #[cold]
    #[inline(never)]
    pub(super) fn handle_track_management_command(&mut self, cmd: AudioCommand) {
        match cmd {
            AudioCommand::PlayClip {
                track_index,
                scene_index,
            } => {
                self.handle_play_clip(track_index, scene_index);
            }
            AudioCommand::RecordClip {
                track_index,
                scene_index,
            } => {
                self.handle_record_clip(track_index, scene_index);
            }
            AudioCommand::AssignTrackToVcaGroup {
                track_id,
                vca_group_id,
            } => {
                if let Some(group_id) = vca_group_id {
                    self.track_vca_groups.insert(track_id, group_id);
                } else {
                    self.track_vca_groups.remove(&track_id);
                }
            }
            AudioCommand::SetTrackFrozen {
                track_id,
                is_frozen,
            } => {
                self.track_frozen_states.insert(track_id, is_frozen);
            }
            AudioCommand::SetTrackFrozenCache { track_id, cache } => {
                if let Some(c) = cache {
                    self.track_frozen_caches.insert(track_id, c);
                } else {
                    self.track_frozen_caches.remove(&track_id);
                }
            }
            AudioCommand::SelectCompingTake { track_id, take_id } => {
                if let Some(tid) = take_id {
                    self.track_active_takes.insert(track_id, tid);
                } else {
                    self.track_active_takes.remove(&track_id);
                }
            }
            _ => {}
        }
    }

    /// Handles sampler/hardware pad commands and forwards applicable messages to nodes.
    #[cold]
    #[inline(never)]
    pub(super) fn handle_sampler_command(&mut self, cmd: AudioCommand) {
        let msg = match cmd {
            AudioCommand::StartRecording { pad } => GraphMessage::StartRecording {
                sample_index: pad as usize,
            },
            AudioCommand::StopRecording { trim } => GraphMessage::StopRecording { trim },
            AudioCommand::ToggleReverse { pad } => GraphMessage::ToggleReverse(pad),
            AudioCommand::ToggleSampleReverse(pad) => GraphMessage::ToggleReverse(usize::from(pad)),
            _ => return,
        };
        for (dense_id, node_opt) in self.nodes.iter_mut().enumerate() {
            if let Some(node) = node_opt
                && let Some(Some(def)) = self.node_definitions.get(dense_id)
                && matches!(def.name.as_str(), "Sampler" | "StreamingSampler")
            {
                node.handle_message(msg.clone());
            }
        }
    }

    #[cfg(feature = "all_modules")]
    #[cold]
    #[inline(never)]
    pub(super) fn handle_back_to_arrangement(&mut self) {
        self.arranger.state.clear_track_overrides();
        crate::logging::info!("BackToArrangement received");

        // Stop all clips in Clip Launcher.
        let clip_launcher_ids: Vec<usize> = self
            .node_definitions
            .iter()
            .enumerate()
            .filter_map(|(dense_id, def)| {
                def.as_ref()
                    .filter(|d| d.name == "ClipLauncher")
                    .map(|_| dense_id)
            })
            .collect();

        for dense_id in clip_launcher_ids {
            for track in 0..CLIP_LAUNCHER_STOP_TRACK_COUNT {
                let msg = crate::modules::clip_launcher::ClipLauncherMessage::StopTrack { track };
                self.send_clip_launcher_message(dense_id, msg);
            }
        }
    }

    #[cfg(feature = "all_modules")]
    #[cold]
    #[inline(never)]
    pub(super) fn handle_separate_stems(&mut self, node_id: NodeId, model_path: &str) {
        #[cfg(feature = "std")]
        if crate::safety::is_in_real_time_context() {
            crate::logging::warn!(
                "SeparateStems skipped in real-time audio context for node {node_id:?}"
            );
            return;
        }
        if let Some(dense_id) = self.node_id_to_dense.get(&node_id).copied()
            && let Some(node) = self.nodes.get_mut(dense_id).and_then(|n| n.as_mut())
            && let Some(clip_node) = node
                .as_any_mut()
                .downcast_mut::<crate::modules::AudioClipNode>()
            && let Some(audio_data) = &clip_node.sample_data
        {
            match crate::stem_separation::separate_stems(
                model_path,
                audio_data.as_slice(),
                clip_node.channels,
            ) {
                Ok(stems) => {
                    clip_node.stems = Some(stems);
                    crate::logging::info!("Stem separation successful for node {node_id:?}");
                }
                Err(e) => {
                    crate::logging::error!("Stem separation failed: {e}");
                }
            }
        }
    }
}
