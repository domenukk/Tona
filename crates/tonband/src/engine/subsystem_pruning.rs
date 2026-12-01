//! Dead-subgraph reachability pruning based on [`RenderSubsystemMask`] and [`NodeSubsystemRole`].
//!
//! Computes the backward transitive closure from all currently active root sinks
//! (`AudioSink`, `VideoSink`, `ExternalSignalSink`, `UiTelemetrySink`, master output,
//! hardware routes, track outputs, and tracking taps). Any node that only feeds
//! disabled or manually bypassed sinks is marked `active_nodes[dense_id] = false`
//! and skipped during graph execution with zero CPU and zero buffer pool cost.

use crate::{
    engine::state::AudioThreadState,
    graph::{ModulationSource, NodeSubsystemRole, RenderSubsystemMask},
};

impl AudioThreadState {
    fn clear_active_nodes(&mut self) {
        if let Some(mut old) = self.active_nodes.take() {
            old.clear();
            if old.capacity() > self.active_nodes_scratch.capacity() {
                self.active_nodes_scratch = old;
            }
        }
    }

    fn take_active_nodes_vec(&mut self, num_nodes: usize) -> alloc::vec::Vec<bool> {
        let mut active = self
            .active_nodes
            .take()
            .unwrap_or_else(|| core::mem::take(&mut self.active_nodes_scratch));
        active.clear();
        active.resize(num_nodes, false);
        active
    }

    /// Returns `true` when `node` is a bypassed `PureProcessor` audio FX with both audio inputs
    /// and audio outputs (which forwards dry upstream audio when bypassed rather than silencing).
    fn is_bypassed_pure_audio_fx(
        &self,
        dense_id: usize,
        node: &dyn crate::graph::GraphNode,
    ) -> bool {
        if !node.is_bypassed()
            || node.is_generator()
            || node.subsystem_role() != NodeSubsystemRole::PureProcessor
        {
            return false;
        }
        if let Some(Some(def)) = self.node_definitions.get(dense_id) {
            def.inputs
                .iter()
                .any(|p| p.data_types.contains(&crate::graph::DataType::Audio))
                && def
                    .outputs
                    .iter()
                    .any(|p| p.data_types.contains(&crate::graph::DataType::Audio))
        } else {
            let def = node.definition();
            def.inputs
                .iter()
                .any(|p| p.data_types.contains(&crate::graph::DataType::Audio))
                && def
                    .outputs
                    .iter()
                    .any(|p| p.data_types.contains(&crate::graph::DataType::Audio))
        }
    }

    /// Recomputes `self.active_nodes` from `self.subsystem_mask`, node bypass flags,
    /// and optional `self.bounce_target_node`.
    pub fn compute_active_nodes_for_subsystems(&mut self) {
        let num_nodes = self.nodes.len();
        if num_nodes == 0 {
            self.clear_active_nodes();
            return;
        }

        // Fast-path: if bouncing a specific node in place, only its upstream closure is active.
        if let Some(target_id) = self.bounce_target_node {
            let mut active = self.take_active_nodes_vec(num_nodes);
            if let Some(&target_dense) = self.node_id_to_dense.get(&target_id)
                && target_dense < num_nodes
            {
                active[target_dense] = true;
            }
            self.propagate_backward_reachability(&mut active);
            self.active_nodes = Some(active);
            return;
        }

        let mask = self.subsystem_mask;
        let audio_enabled = mask.contains(RenderSubsystemMask::AUDIO_OUT);
        let old_master_dense = self.active_or_pending_old_master_dense_id();

        // Determine whether any sink role is disabled by `mask` or any sink node is bypassed.
        let mut has_disabled_or_bypassed_sink = mask != RenderSubsystemMask::LIVE_ALL;
        let mut has_explicit_audio_root = self.master_output_node.is_some()
            || old_master_dense.is_some()
            || !self.hardware_routing.routes.is_empty()
            || !self.track_output_nodes.is_empty();

        for (dense_id, node_opt) in self.nodes.iter().enumerate() {
            let Some(node) = node_opt.as_ref() else {
                continue;
            };
            let role = node.subsystem_role();
            if role == NodeSubsystemRole::AudioSink {
                has_explicit_audio_root = true;
            }
            if role != NodeSubsystemRole::PureProcessor
                && (!role.is_enabled_in(mask) || node.is_bypassed())
            {
                has_disabled_or_bypassed_sink = true;
            }
            if Some(dense_id) == self.master_output_node
                && (!audio_enabled
                    || (node.is_bypassed()
                        && !self.is_bypassed_pure_audio_fx(dense_id, node.as_ref())))
            {
                has_disabled_or_bypassed_sink = true;
            }
        }

        // If every subsystem is enabled and no sink is bypassed, all nodes remain active.
        if !has_disabled_or_bypassed_sink {
            self.clear_active_nodes();
            return;
        }

        let mut active = self.take_active_nodes_vec(num_nodes);
        self.refresh_implicit_wires_scratch();
        let mut has_outgoing = core::mem::take(&mut self.has_outgoing_scratch);
        has_outgoing.clear();
        has_outgoing.resize(num_nodes, false);

        for wire in &self.topology_wires {
            if !wire.feedback
                && let Some(&src_dense) = self.node_id_to_dense.get(&wire.source)
                && src_dense < num_nodes
            {
                has_outgoing[src_dense] = true;
            }
        }
        for wire in &self.implicit_wires_scratch {
            if let Some(&src_dense) = self.node_id_to_dense.get(&wire.output_node)
                && src_dense < num_nodes
            {
                has_outgoing[src_dense] = true;
            }
        }
        for m in &self.topology_modulations {
            if let Some(&src_dense) = self.node_id_to_dense.get(&m.source_node)
                && src_dense < num_nodes
            {
                has_outgoing[src_dense] = true;
            }
        }

        // 1. Seed active roots from current/outgoing master output, hardware routes, and track outputs when AUDIO_OUT is enabled.
        if audio_enabled {
            for master_dense in [self.master_output_node, old_master_dense]
                .into_iter()
                .flatten()
            {
                if master_dense < num_nodes
                    && let Some(Some(master_node)) = self.nodes.get(master_dense)
                    && master_node.subsystem_role().is_enabled_in(mask)
                    && (!master_node.is_bypassed()
                        || self.is_bypassed_pure_audio_fx(master_dense, master_node.as_ref()))
                {
                    active[master_dense] = true;
                }
            }

            for &route_node_id in self.hardware_routing.routes.keys() {
                if let Some(&dense_id) = self.node_id_to_dense.get(&route_node_id)
                    && dense_id < num_nodes
                    && let Some(Some(node)) = self.nodes.get(dense_id)
                    && node.subsystem_role().is_enabled_in(mask)
                    && !node.is_bypassed()
                {
                    active[dense_id] = true;
                }
            }

            for &track_out_id in self.track_output_nodes.values() {
                if let Some(&dense_id) = self.node_id_to_dense.get(&track_out_id)
                    && dense_id < num_nodes
                {
                    active[dense_id] = true;
                }
            }
        }

        // 2. Seed active roots from tracking taps.
        for (dense_id, taps_opt) in self.tracking_taps.iter().enumerate() {
            if dense_id < num_nodes && taps_opt.as_ref().is_some_and(|t| !t.is_empty()) {
                active[dense_id] = true;
            }
        }

        // 3. Seed active roots from nodes with explicit non-PureProcessor subsystem roles.
        for (dense_id, node_opt) in self.nodes.iter().enumerate() {
            let Some(node) = node_opt.as_ref() else {
                continue;
            };
            let role = node.subsystem_role();
            if role != NodeSubsystemRole::PureProcessor {
                if role.is_enabled_in(mask) && !node.is_bypassed() {
                    active[dense_id] = true;
                }
            } else if !has_explicit_audio_root
                && audio_enabled
                && !has_outgoing[dense_id]
                && !node.is_bypassed()
            {
                // Standalone test graphs without a MasterBus still treat terminal PureProcessors as roots.
                active[dense_id] = true;
            }
        }

        self.has_outgoing_scratch = has_outgoing;
        self.propagate_backward_reachability(&mut active);
        self.active_nodes = Some(active);
    }

    /// Propagates reachability backward across explicit wires, implicit wires, and modulations.
    fn propagate_backward_reachability(&mut self, active: &mut [bool]) {
        let num_nodes = active.len();
        self.refresh_implicit_wires_scratch();
        let mut changed = true;
        while changed {
            changed = false;
            for wire in self
                .topology_wires
                .iter()
                .chain(&self.shadow_crossfade_wires)
            {
                if let (Some(&src_dense), Some(&dst_dense)) = (
                    self.node_id_to_dense.get(&wire.source),
                    self.node_id_to_dense.get(&wire.target),
                ) && src_dense < num_nodes
                    && dst_dense < num_nodes
                    && active[dst_dense]
                    && !active[src_dense]
                {
                    active[src_dense] = true;
                    changed = true;
                }
            }

            for &(tgt_dense, _, old_src_dense, _, _, _) in &self.pending_port_crossfades {
                if tgt_dense < num_nodes
                    && old_src_dense < num_nodes
                    && active[tgt_dense]
                    && !active[old_src_dense]
                {
                    active[old_src_dense] = true;
                    changed = true;
                }
            }

            for wire in &self.implicit_wires_scratch {
                if let (Some(&src_dense), Some(&dst_dense)) = (
                    self.node_id_to_dense.get(&wire.output_node),
                    self.node_id_to_dense.get(&wire.input_node),
                ) && src_dense < num_nodes
                    && dst_dense < num_nodes
                    && active[dst_dense]
                    && !active[src_dense]
                {
                    active[src_dense] = true;
                    changed = true;
                }
            }

            for m in &self.topology_modulations {
                if let (Some(&src_dense), Some(&dst_dense)) = (
                    self.node_id_to_dense.get(&m.source_node),
                    self.node_id_to_dense.get(&m.target_node),
                ) && src_dense < num_nodes
                    && dst_dense < num_nodes
                    && active[dst_dense]
                    && !active[src_dense]
                {
                    active[src_dense] = true;
                    changed = true;
                }
            }

            for (dense_idx, node_mod) in self.node_modulations.iter().enumerate() {
                if dense_idx < num_nodes
                    && active[dense_idx]
                    && let Some(mods) = node_mod
                {
                    for mod_binding in mods {
                        if let ModulationSource::Port(src_dense, _) = mod_binding.source
                            && src_dense < num_nodes
                            && !active[src_dense]
                        {
                            active[src_dense] = true;
                            changed = true;
                        }
                    }
                }
            }
        }
    }
}
