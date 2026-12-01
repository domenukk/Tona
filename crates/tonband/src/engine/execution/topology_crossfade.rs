//! Cycle-safe topology hot-swap crossfade planning and equal-power port blending.
//!
//! When a live graph topology changes after audio has already rendered, rewired audio ports
//! smoothly crossfade (`5 ms` equal-power `cos/sin` blend) from their outgoing source buffer
//! to their incoming source buffer. Before adding any temporary `old_src -> target` crossfade
//! dependency or `shadow_crossfade_wires` edge into [`crate::scheduler::GraphScheduler`], this
//! module verifies acyclicity against the new live non-feedback graph plus all previously
//! accepted crossfade edges. Whenever an `old_src -> target` edge would close a cycle (e.g.
//! moving a node downstream across the master bus or swapping `FxA -> FxB` into `FxB -> FxA`),
//! the cyclic dependency is rejected and converted into a click-free `PendingPortFadeIn`
//! (`old_buf_idx: None`) so the live DAG topological order is never inverted.

use alloc::vec::Vec;

use crate::{
    DataBatch, DataValue,
    engine::{
        state::{ActivePortCrossfade, AudioThreadState, PendingPortFadeIn},
        types::BufferRef,
    },
    fast_math::{round_f32, sample_rate_f32, sin_exact_f32, sincos_exact_f32},
    graph::{DataType, DenseNodeId},
};

/// Duration of equal-power topology hot-swap crossfade in seconds (`5 ms`).
const TOPOLOGY_CROSSFADE_DURATION_SECS_F32: f32 = 0.005;
/// Initial per-node adjacency capacity for cycle-safety reachability checks.
const DEFAULT_ADJ_NEIGHBOR_CAPACITY: usize = 8;
/// Initial port-pin map capacity for shadow crossfade buffer assignment.
const SHADOW_PIN_MAP_CAPACITY: usize = 4;
/// Sample value representing silence during topology crossfade blending.
const SILENT_SAMPLE_F32: f32 = 0.0;
/// Unity gain factor after crossfade completion.
const UNITY_GAIN_F32: f32 = 1.0;
/// Initial crossfade sample offset at the start of a hot-swap window.
const INITIAL_CROSSFADE_POS: usize = 0;
/// Minimum channel count fallback when normalizing channel indices.
const MIN_CHANNEL_COUNT: usize = 1;
/// Primary audio output port index inspected on master output nodes.
const PRIMARY_AUDIO_OUTPUT_PORT: usize = 0;

#[inline]
fn push_unique_dense(neighbors: &mut Vec<DenseNodeId>, target: DenseNodeId) {
    if !neighbors.contains(&target) {
        neighbors.push(target);
    }
}

/// Iterative DFS reachability check (`start ->* goal`) over a dense directed adjacency slice.
///
/// Handles `start == goal => true` with zero recursion and zero heap allocations when `stack`
/// is pre-sized.
#[inline]
pub(crate) fn can_reach_dense(
    start: DenseNodeId,
    goal: DenseNodeId,
    adj: &[Vec<DenseNodeId>],
    visited: &mut [bool],
    stack: &mut Vec<DenseNodeId>,
) -> bool {
    if start == goal {
        return true;
    }
    let n = adj.len();
    if start >= n || goal >= n || visited.len() < n {
        return false;
    }
    visited[..n].fill(false);
    stack.clear();
    visited[start] = true;
    stack.push(start);

    while let Some(curr) = stack.pop() {
        for &next in &adj[curr] {
            if next == goal {
                stack.clear();
                return true;
            }
            if next < n && !visited[next] {
                visited[next] = true;
                stack.push(next);
            }
        }
    }
    false
}

impl AudioThreadState {
    #[inline]
    fn is_audio_input_port(&self, dense_id: usize, port_idx: usize) -> bool {
        self.node_definitions
            .get(dense_id)
            .and_then(Option::as_ref)
            .and_then(|def| def.inputs.get(port_idx))
            .is_some_and(|port| {
                port.data_types.is_empty() || port.data_types.contains(&DataType::Audio)
            })
    }

    #[inline]
    fn is_audio_output_port(&self, dense_id: usize, port_idx: usize) -> bool {
        self.node_definitions
            .get(dense_id)
            .and_then(Option::as_ref)
            .and_then(|def| def.outputs.get(port_idx))
            .is_some_and(|port| {
                port.data_types.is_empty() || port.data_types.contains(&DataType::Audio)
            })
    }

    #[inline]
    fn output_port_primary_data_type(&self, dense_id: usize, port_idx: usize) -> Option<DataType> {
        let def = self.node_definitions.get(dense_id)?.as_ref()?;
        let port = def.outputs.get(port_idx)?;
        Some(port.data_types.first().copied().unwrap_or(DataType::Audio))
    }

    #[inline]
    fn is_shadowable_audio_or_control_wire(
        &self,
        src_dense: usize,
        src_port: usize,
        tgt_dense: usize,
        tgt_port: usize,
    ) -> bool {
        let Some(src_dt) = self.output_port_primary_data_type(src_dense, src_port) else {
            return false;
        };
        if !matches!(src_dt, DataType::Audio | DataType::Control) {
            return false;
        }
        self.node_definitions
            .get(tgt_dense)
            .and_then(Option::as_ref)
            .and_then(|def| def.inputs.get(tgt_port))
            .is_some_and(|port| {
                port.data_types.is_empty()
                    || port.data_types.contains(&DataType::Audio)
                    || port.data_types.contains(&DataType::Control)
            })
    }

    #[inline]
    pub(crate) fn valid_old_master_dense_id(&self) -> Option<usize> {
        let old_m = self.committed_master_output_node?;
        if Some(old_m) == self.master_output_node {
            return None;
        }
        (self.nodes.get(old_m).is_some_and(Option::is_some)
            && self.is_audio_output_port(old_m, PRIMARY_AUDIO_OUTPUT_PORT))
        .then_some(old_m)
    }

    /// Returns the outgoing master dense node ID when a master output switch is either pending
    /// allocation (`valid_old_master_dense_id`) or actively crossfading (`active_master_crossfade_old_buf`).
    pub(crate) fn active_or_pending_old_master_dense_id(&self) -> Option<usize> {
        if let Some(old_m) = self.valid_old_master_dense_id() {
            return Some(old_m);
        }
        if self.topology_crossfade_pos < self.topology_crossfade_total_samples
            && let Some(old_buf_idx) = self.active_master_crossfade_old_buf
        {
            for (dense_id, alloc_opt) in self.node_allocations.iter().enumerate() {
                if let Some(alloc) = alloc_opt
                    && alloc.outputs.contains(&BufferRef::Audio(old_buf_idx))
                    && self.nodes.get(dense_id).is_some_and(Option::is_some)
                    && self.is_audio_output_port(dense_id, PRIMARY_AUDIO_OUTPUT_PORT)
                {
                    return Some(dense_id);
                }
            }
        }
        None
    }

    /// Clears all pending and active topology crossfade / shadow state without deallocating capacity.
    #[inline]
    pub(crate) fn clear_topology_crossfade_state(&mut self) {
        self.shadow_crossfade_wires.clear();
        self.pending_port_crossfades.clear();
        self.pending_port_fade_ins.clear();
        self.active_port_crossfades.clear();
        self.active_master_crossfade_old_buf = None;
        self.topology_crossfade_pos = INITIAL_CROSSFADE_POS;
        self.topology_crossfade_subblock_pos = INITIAL_CROSSFADE_POS;
        self.topology_crossfade_total_samples = INITIAL_CROSSFADE_POS;
    }

    /// Identifies rewired audio ports and outgoing shadow wires before buffer assignment,
    /// rejecting any crossfade or shadow edge that would close a cycle with the live non-feedback
    /// graph (or with previously accepted crossfade edges).
    pub(crate) fn prepare_topology_crossfade_before_wire_assign(&mut self) {
        self.clear_topology_crossfade_state();

        if !self.has_rendered_audio {
            return;
        }

        let num_nodes = self.nodes.len().max(self.dense_to_id.len());
        let mut adj = core::mem::take(&mut self.feedback_adj_scratch);
        if adj.len() < num_nodes {
            adj.resize_with(num_nodes, || {
                Vec::with_capacity(DEFAULT_ADJ_NEIGHBOR_CAPACITY)
            });
        }
        for neighbors in &mut adj[..num_nodes] {
            neighbors.clear();
        }

        for w in &self.topology_wires {
            if !w.feedback
                && let (Some(src_d), Some(tgt_d)) = (
                    self.resolve_dense_id(w.source),
                    self.resolve_dense_id(w.target),
                )
                && src_d < num_nodes
                && tgt_d < num_nodes
            {
                push_unique_dense(&mut adj[src_d], tgt_d);
            }
        }

        let mut implicit_wires = core::mem::take(&mut self.implicit_wires_scratch);
        self.collect_implicit_wires_into(&mut implicit_wires);
        for w in &implicit_wires {
            if let (Some(src_d), Some(tgt_d)) = (
                self.resolve_dense_id(w.output_node),
                self.resolve_dense_id(w.input_node),
            ) && src_d < num_nodes
                && tgt_d < num_nodes
            {
                push_unique_dense(&mut adj[src_d], tgt_d);
            }
        }
        self.implicit_wires_scratch = implicit_wires;

        for m in &self.topology_modulations {
            if let (Some(src_d), Some(tgt_d)) = (
                self.resolve_dense_id(m.source_node),
                self.resolve_dense_id(m.target_node),
            ) && src_d < num_nodes
                && tgt_d < num_nodes
            {
                push_unique_dense(&mut adj[src_d], tgt_d);
            }
        }

        let mut visited = core::mem::take(&mut self.crossfade_visited_scratch);
        if visited.len() < num_nodes {
            visited.resize(num_nodes, false);
        }
        let mut stack = core::mem::take(&mut self.ordered_dense_ids_scratch);
        stack.clear();

        for w_new in &self.topology_wires {
            if w_new.feedback {
                continue;
            }
            if let Some(w_old) = self.committed_topology_wires.iter().find(|w| {
                !w.feedback && w.target == w_new.target && w.target_port == w_new.target_port
            }) && (w_old.source, w_old.source_port) != (w_new.source, w_new.source_port)
                && let (Some(tgt_d), Some(old_src_d), Some(new_src_d)) = (
                    self.resolve_dense_id(w_new.target),
                    self.resolve_dense_id(w_old.source),
                    self.resolve_dense_id(w_new.source),
                )
                && tgt_d < num_nodes
                && old_src_d < num_nodes
                && new_src_d < num_nodes
                && self.nodes.get(old_src_d).is_some_and(Option::is_some)
                && self.is_audio_input_port(tgt_d, w_new.target_port)
                && self.is_audio_output_port(old_src_d, w_old.source_port)
                && self.is_audio_output_port(new_src_d, w_new.source_port)
            {
                let target_port = w_new.target_port;
                let forms_cycle = old_src_d == tgt_d
                    || can_reach_dense(
                        tgt_d,
                        old_src_d,
                        &adj[..num_nodes],
                        &mut visited[..num_nodes],
                        &mut stack,
                    );
                if forms_cycle {
                    let already_tracked = self
                        .pending_port_crossfades
                        .iter()
                        .any(|&(td, tp, ..)| td == tgt_d && tp == target_port)
                        || self
                            .pending_port_fade_ins
                            .iter()
                            .any(|f| f.target_dense == tgt_d && f.target_port == target_port);
                    if !already_tracked {
                        self.pending_port_fade_ins.push(PendingPortFadeIn {
                            target_dense: tgt_d,
                            target_port,
                        });
                    }
                } else {
                    self.pending_port_fade_ins
                        .retain(|f| !(f.target_dense == tgt_d && f.target_port == target_port));
                    self.pending_port_crossfades.push((
                        tgt_d,
                        target_port,
                        old_src_d,
                        w_old.source_port,
                        new_src_d,
                        w_new.source_port,
                    ));
                    push_unique_dense(&mut adj[old_src_d], tgt_d);
                }
            }
        }

        let valid_old_master = self.valid_old_master_dense_id();
        if !self.pending_port_crossfades.is_empty() || valid_old_master.is_some() {
            let mut new_live = core::mem::take(&mut self.has_outgoing_scratch);
            new_live.clear();
            new_live.resize(num_nodes, false);
            if let Some(m_dense) = self.master_output_node.filter(|&d| d < num_nodes) {
                new_live[m_dense] = true;
            }
            for &route_id in self.hardware_routing.routes.keys() {
                if let Some(d) = self.resolve_dense_id(route_id).filter(|&d| d < num_nodes) {
                    new_live[d] = true;
                }
            }
            for &track_out_id in self.track_output_nodes.values() {
                if let Some(d) = self
                    .resolve_dense_id(track_out_id)
                    .filter(|&d| d < num_nodes)
                {
                    new_live[d] = true;
                }
            }
            loop {
                let mut changed = false;
                for w in &self.topology_wires {
                    if !w.feedback
                        && let (Some(src_d), Some(tgt_d)) = (
                            self.resolve_dense_id(w.source),
                            self.resolve_dense_id(w.target),
                        )
                        && tgt_d < num_nodes
                        && src_d < num_nodes
                        && new_live[tgt_d]
                        && !new_live[src_d]
                    {
                        new_live[src_d] = true;
                        changed = true;
                    }
                }
                for w in &self.implicit_wires_scratch {
                    if let (Some(src_d), Some(tgt_d)) = (
                        self.resolve_dense_id(w.output_node),
                        self.resolve_dense_id(w.input_node),
                    ) && tgt_d < num_nodes
                        && src_d < num_nodes
                        && new_live[tgt_d]
                        && !new_live[src_d]
                    {
                        new_live[src_d] = true;
                        changed = true;
                    }
                }
                for m in &self.topology_modulations {
                    if let (Some(src_d), Some(tgt_d)) = (
                        self.resolve_dense_id(m.source_node),
                        self.resolve_dense_id(m.target_node),
                    ) && tgt_d < num_nodes
                        && src_d < num_nodes
                        && new_live[tgt_d]
                        && !new_live[src_d]
                    {
                        new_live[src_d] = true;
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }

            let mut shadow_needed = core::mem::take(&mut self.active_nodes_scratch);
            shadow_needed.clear();
            shadow_needed.resize(num_nodes, false);
            for &(_, _, old_src_d, _, _, _) in &self.pending_port_crossfades {
                if old_src_d < num_nodes && !new_live[old_src_d] {
                    shadow_needed[old_src_d] = true;
                }
            }
            if let Some(old_m) = valid_old_master.filter(|&d| d < num_nodes && !new_live[d]) {
                shadow_needed[old_m] = true;
            }
            loop {
                let mut changed = false;
                for w_old in &self.committed_topology_wires {
                    if !w_old.feedback
                        && let (Some(src_d), Some(tgt_d)) = (
                            self.resolve_dense_id(w_old.source),
                            self.resolve_dense_id(w_old.target),
                        )
                        && tgt_d < num_nodes
                        && src_d < num_nodes
                        && shadow_needed[tgt_d]
                        && !new_live[src_d]
                        && !shadow_needed[src_d]
                        && self.nodes.get(src_d).is_some_and(Option::is_some)
                        && self.nodes.get(tgt_d).is_some_and(Option::is_some)
                        && self.is_shadowable_audio_or_control_wire(
                            src_d,
                            w_old.source_port,
                            tgt_d,
                            w_old.target_port,
                        )
                    {
                        shadow_needed[src_d] = true;
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }

            for w_old in &self.committed_topology_wires {
                if !w_old.feedback
                    && let (Some(src_d), Some(tgt_d)) = (
                        self.resolve_dense_id(w_old.source),
                        self.resolve_dense_id(w_old.target),
                    )
                    && src_d < num_nodes
                    && tgt_d < num_nodes
                    && shadow_needed[tgt_d]
                    && self.nodes.get(src_d).is_some_and(Option::is_some)
                    && self.nodes.get(tgt_d).is_some_and(Option::is_some)
                    && self.is_shadowable_audio_or_control_wire(
                        src_d,
                        w_old.source_port,
                        tgt_d,
                        w_old.target_port,
                    )
                    && !self
                        .topology_wires
                        .iter()
                        .any(|w| w.target == w_old.target && w.target_port == w_old.target_port)
                    && !self
                        .implicit_wires_scratch
                        .iter()
                        .any(|w| w.input_node == w_old.target && w.input_port == w_old.target_port)
                {
                    if src_d == tgt_d
                        || can_reach_dense(
                            tgt_d,
                            src_d,
                            &adj[..num_nodes],
                            &mut visited[..num_nodes],
                            &mut stack,
                        )
                    {
                        continue;
                    }
                    push_unique_dense(&mut adj[src_d], tgt_d);
                    self.shadow_crossfade_wires.push(w_old.clone());
                }
            }

            self.has_outgoing_scratch = new_live;
            self.active_nodes_scratch = shadow_needed;
        }

        self.feedback_adj_scratch = adj;
        self.crossfade_visited_scratch = visited;
        self.ordered_dense_ids_scratch = stack;
    }

    pub(crate) fn assign_shadow_crossfade_buffers(
        &mut self,
        audio_counter: &mut usize,
        control_counter: &mut usize,
    ) {
        if !self.has_rendered_audio {
            return;
        }

        for i in 0..self.shadow_crossfade_wires.len() {
            let wire = self.shadow_crossfade_wires[i].clone();
            let (Some(src_d), Some(tgt_d)) = (
                self.resolve_dense_id(wire.source),
                self.resolve_dense_id(wire.target),
            ) else {
                continue;
            };
            let src_dt = self
                .output_port_primary_data_type(src_d, wire.source_port)
                .unwrap_or(DataType::Audio);
            if src_d >= self.pin_buffer_map_scratch.len() {
                self.pin_buffer_map_scratch.resize(src_d + 1, None);
            }
            let src_map = self.pin_buffer_map_scratch[src_d]
                .get_or_insert_with(|| hashbrown::HashMap::with_capacity(SHADOW_PIN_MAP_CAPACITY));
            let buf_ref = *src_map.entry((true, wire.source_port)).or_insert_with(|| {
                if src_dt == DataType::Control {
                    let idx = *control_counter;
                    *control_counter += 1;
                    BufferRef::Control(idx)
                } else {
                    let idx = *audio_counter;
                    *audio_counter += 1;
                    BufferRef::Audio(idx)
                }
            });

            if tgt_d >= self.pin_buffer_map_scratch.len() {
                self.pin_buffer_map_scratch.resize(tgt_d + 1, None);
            }
            let tgt_map = self.pin_buffer_map_scratch[tgt_d]
                .get_or_insert_with(|| hashbrown::HashMap::with_capacity(SHADOW_PIN_MAP_CAPACITY));
            tgt_map.entry((false, wire.target_port)).or_insert(buf_ref);
        }

        for i in 0..self.pending_port_crossfades.len() {
            let (_, _, old_src_d, old_src_port, _, _) = self.pending_port_crossfades[i];
            if old_src_d >= self.pin_buffer_map_scratch.len() {
                self.pin_buffer_map_scratch.resize(old_src_d + 1, None);
            }
            let src_map = self.pin_buffer_map_scratch[old_src_d]
                .get_or_insert_with(|| hashbrown::HashMap::with_capacity(SHADOW_PIN_MAP_CAPACITY));
            src_map.entry((true, old_src_port)).or_insert_with(|| {
                let idx = *audio_counter;
                *audio_counter += 1;
                BufferRef::Audio(idx)
            });
        }

        if let Some(old_master_d) = self.valid_old_master_dense_id() {
            if old_master_d >= self.pin_buffer_map_scratch.len() {
                self.pin_buffer_map_scratch.resize(old_master_d + 1, None);
            }
            let src_map = self.pin_buffer_map_scratch[old_master_d]
                .get_or_insert_with(|| hashbrown::HashMap::with_capacity(SHADOW_PIN_MAP_CAPACITY));
            src_map.entry((true, 0)).or_insert_with(|| {
                let idx = *audio_counter;
                *audio_counter += 1;
                BufferRef::Audio(idx)
            });
        }
    }

    pub(crate) fn finalize_topology_crossfade_allocations(&mut self) {
        if self.has_rendered_audio {
            for &(tgt_d, tgt_port, old_src_d, old_src_port, _, _) in &self.pending_port_crossfades {
                let old_buf_idx = self
                    .node_allocations
                    .get(old_src_d)
                    .and_then(Option::as_ref)
                    .and_then(|alloc| alloc.outputs.get(old_src_port))
                    .and_then(|out_ref| match *out_ref {
                        BufferRef::Audio(idx) => Some(idx),
                        _ => None,
                    });
                self.active_port_crossfades.push(ActivePortCrossfade {
                    target_dense: tgt_d,
                    target_port: tgt_port,
                    old_buf_idx,
                });
            }
            for &fade_in in &self.pending_port_fade_ins {
                self.active_port_crossfades.push(ActivePortCrossfade {
                    target_dense: fade_in.target_dense,
                    target_port: fade_in.target_port,
                    old_buf_idx: None,
                });
            }
            if self.active_port_crossfades.is_empty()
                && let Some(old_master_d) = self.valid_old_master_dense_id()
                && let Some(Some(alloc)) = self.node_allocations.get(old_master_d)
                && let Some(&BufferRef::Audio(old_idx)) = alloc.outputs.first()
            {
                self.active_master_crossfade_old_buf = Some(old_idx);
            }
            if !self.active_port_crossfades.is_empty()
                || self.active_master_crossfade_old_buf.is_some()
            {
                self.topology_crossfade_total_samples = (round_f32(
                    TOPOLOGY_CROSSFADE_DURATION_SECS_F32 * sample_rate_f32(self.sample_rate),
                ) as usize)
                    .max(1);
                self.topology_crossfade_pos = 0;
                self.topology_crossfade_subblock_pos = 0;
            }
        }
        self.committed_topology_wires
            .clone_from(&self.topology_wires);
        self.committed_master_output_node = self.master_output_node;
    }

    pub(crate) fn apply_port_crossfades_to_batch(
        &mut self,
        dense_id: usize,
        input_batch: &mut DataBatch,
    ) {
        let total = self.topology_crossfade_total_samples.max(1) as f32;
        let pos0 = self.topology_crossfade_subblock_pos;
        for idx in 0..self.active_port_crossfades.len() {
            let xfade = self.active_port_crossfades[idx];
            if xfade.target_dense != dense_id {
                continue;
            }
            let old_opt = if let Some(old_buf_idx) = xfade.old_buf_idx {
                let old_val = self.resolve_audio_input(old_buf_idx);
                if let DataValue::Audio(old_buf) = old_val {
                    Some(old_buf)
                } else {
                    old_val.recycle(&mut self.pool);
                    None
                }
            } else {
                None
            };
            if let Some(DataValue::Audio(new_buf)) = input_batch.get_mut(xfade.target_port) {
                let new_was_silent = new_buf.is_silent();
                let old_is_silent = old_opt.as_ref().is_none_or(|old_buf| {
                    old_buf.is_silent() || old_buf.gain() == SILENT_SAMPLE_F32
                });
                new_buf.bake_gain();
                if !(new_was_silent && old_is_silent) {
                    if new_was_silent
                        && let Some(ref old_buf) = old_opt
                        && new_buf.frames() == INITIAL_CROSSFADE_POS
                        && old_buf.frames() > INITIAL_CROSSFADE_POS
                    {
                        let replacement = self.pool.get_audio_buffer(
                            old_buf.frames(),
                            old_buf.channels().max(MIN_CHANNEL_COUNT),
                        );
                        let previous = core::mem::replace(new_buf, replacement);
                        self.pool.return_audio_buffer(previous);
                    }
                    let frames = new_buf.frames();
                    let new_ch = new_buf.channels().max(MIN_CHANNEL_COUNT);
                    let new_raw = new_buf.as_raw_mut();
                    if let Some(ref old_buf) = old_opt {
                        Self::blend_old_into_new_port_buffer(
                            new_raw,
                            frames,
                            new_ch,
                            new_was_silent,
                            old_buf,
                            pos0,
                            self.topology_crossfade_total_samples,
                        );
                    } else {
                        for f in 0..frames {
                            let step = pos0 + f;
                            if step >= self.topology_crossfade_total_samples {
                                break;
                            }
                            let alpha = (step as f32) / total;
                            let g_new = sin_exact_f32(core::f32::consts::FRAC_PI_2 * alpha);
                            for c in 0..new_ch {
                                let i = f * new_ch + c;
                                if i < new_raw.len() {
                                    new_raw[i] *= g_new;
                                }
                            }
                        }
                    }
                }
            }
            if let Some(old_buf) = old_opt {
                self.pool.return_audio_buffer(old_buf);
            }
        }
    }

    fn blend_old_into_new_port_buffer(
        new_raw: &mut [f32],
        frames: usize,
        new_ch: usize,
        new_was_silent: bool,
        old_buf: &crate::graph::AudioBuffer,
        pos0: usize,
        total_samples: usize,
    ) {
        let total = total_samples.max(MIN_CHANNEL_COUNT) as f32;
        let old_silent = old_buf.is_silent();
        let old_gain = if old_silent {
            SILENT_SAMPLE_F32
        } else {
            old_buf.gain()
        };
        let old_ch = old_buf.channels().max(MIN_CHANNEL_COUNT);
        let old_raw = old_buf.as_raw();
        for f in 0..frames {
            let step = pos0 + f;
            let (g_old, g_new) = if step >= total_samples {
                (SILENT_SAMPLE_F32, UNITY_GAIN_F32)
            } else {
                let alpha = (step as f32) / total;
                let angle = core::f32::consts::FRAC_PI_2 * alpha;
                let (s, c) = sincos_exact_f32(angle);
                (c, s)
            };
            for c in 0..new_ch {
                let s_old = if old_silent {
                    SILENT_SAMPLE_F32
                } else {
                    let oc = c.min(old_ch - 1);
                    old_raw
                        .get(f * old_ch + oc)
                        .copied()
                        .unwrap_or(SILENT_SAMPLE_F32)
                        * old_gain
                };
                let i = f * new_ch + c;
                if i < new_raw.len() {
                    let s_new = if new_was_silent {
                        SILENT_SAMPLE_F32
                    } else {
                        new_raw[i]
                    };
                    new_raw[i] = g_old * s_old + g_new * s_new;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{boxed::Box, string::String, vec, vec::Vec};
    use core::cell::RefCell;

    use crate::{
        commands::{AudioCommand, RenderWire},
        engine::{state::AudioThreadState, types::CommandReceiver},
        fast_math::sin_exact_f32,
        graph::{
            AudioBufferPool, DataBatch, DataType, DataValue, DenseNodeId, ExecutionUnit, GraphNode,
            NodeDefinition, NodeId, PortDefinition, PortType, ProcessContext, RenderExecutionUnit,
        },
    };

    const TEST_SAMPLE_RATE_HZ: f64 = 48_000.0;
    const TEST_CHANNELS: usize = 2;
    const TEST_BLOCK_FRAMES: usize = 64;
    const TEST_BLOCK_SAMPLES: usize = TEST_BLOCK_FRAMES * TEST_CHANNELS;
    const MIN_AUDIBLE_RMS: f32 = 0.05;
    const TRIAL_COUNT: usize = 20;

    #[derive(Debug)]
    struct TestSineGen {
        phase: f32,
        freq_hz: f32,
        amplitude: f32,
    }

    impl TestSineGen {
        const fn new(freq_hz: f32, amplitude: f32) -> Self {
            Self {
                phase: 0.0,
                freq_hz,
                amplitude,
            }
        }
    }

    impl GraphNode for TestSineGen {
        crate::impl_graph_node_as_any!();

        fn definition(&self) -> NodeDefinition {
            NodeDefinition {
                name: String::from("TestSineGen"),
                inputs: Vec::new(),
                outputs: vec![PortDefinition::new(
                    "out",
                    vec![DataType::Audio],
                    PortType::Optional,
                    "",
                )],
            }
        }

        fn is_generator(&self) -> bool {
            true
        }

        fn process_buffer(
            &mut self,
            inputs: DataBatch,
            frames: usize,
            pool: &mut AudioBufferPool,
            context: &ProcessContext,
        ) -> DataBatch {
            let channels = context.channels.max(1);
            let sr = (context.sample_rate as f32).max(1.0);
            let phase_inc = core::f32::consts::TAU * self.freq_hz / sr;
            let mut buf = pool.get_audio_buffer(frames, channels);
            let raw = buf.as_raw_mut();
            for f in 0..frames {
                let s = sin_exact_f32(self.phase) * self.amplitude;
                self.phase += phase_inc;
                if self.phase >= core::f32::consts::TAU {
                    self.phase -= core::f32::consts::TAU;
                }
                for c in 0..channels {
                    raw[f * channels + c] = s;
                }
            }
            inputs.return_to_pool(pool);
            let mut out = DataBatch::with_capacity_and_pool(1, pool);
            out.push_with_pool(DataValue::Audio(buf), pool);
            out
        }
    }

    #[derive(Debug)]
    struct TestGainStage {
        name: &'static str,
        gain: f32,
    }

    impl TestGainStage {
        const fn new(name: &'static str, gain: f32) -> Self {
            Self { name, gain }
        }
    }

    impl GraphNode for TestGainStage {
        crate::impl_graph_node_as_any!();

        fn definition(&self) -> NodeDefinition {
            NodeDefinition {
                name: String::from(self.name),
                inputs: vec![PortDefinition::new(
                    "in",
                    vec![DataType::Audio],
                    PortType::Optional,
                    "",
                )],
                outputs: vec![PortDefinition::new(
                    "out",
                    vec![DataType::Audio],
                    PortType::Optional,
                    "",
                )],
            }
        }

        fn process_buffer(
            &mut self,
            inputs: DataBatch,
            frames: usize,
            pool: &mut AudioBufferPool,
            context: &ProcessContext,
        ) -> DataBatch {
            let channels = context.channels.max(1);
            let mut buf = pool.get_audio_buffer(frames, channels);
            if let Some(DataValue::Audio(in_buf)) = inputs.get(0)
                && !in_buf.is_silent()
            {
                let in_ch = in_buf.channels().max(1);
                let in_raw = in_buf.as_raw();
                let out_raw = buf.as_raw_mut();
                for f in 0..frames {
                    for c in 0..channels {
                        let ic = c.min(in_ch - 1);
                        let v = in_raw.get(f * in_ch + ic).copied().unwrap_or(0.0);
                        out_raw[f * channels + c] = v * self.gain;
                    }
                }
            } else {
                buf.make_silent();
            }
            inputs.return_to_pool(pool);
            let mut out = DataBatch::with_capacity_and_pool(1, pool);
            out.push_with_pool(DataValue::Audio(buf), pool);
            out
        }
    }

    #[derive(Debug)]
    struct QueueReceiver {
        cmds: RefCell<Vec<AudioCommand>>,
    }

    impl QueueReceiver {
        const fn new(cmds: Vec<AudioCommand>) -> Self {
            Self {
                cmds: RefCell::new(cmds),
            }
        }

        fn push(&self, cmd: AudioCommand) {
            self.cmds.borrow_mut().push(cmd);
        }
    }

    impl CommandReceiver for QueueReceiver {
        fn try_receive(&self) -> Option<AudioCommand> {
            let mut q = self.cmds.borrow_mut();
            if q.is_empty() {
                None
            } else {
                Some(q.remove(0))
            }
        }
    }

    fn rms_f32(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
        libm::sqrtf(sum_sq / (samples.len() as f32))
    }

    /// Generates `N` fresh `NodeId`s permuted by `trial` so even monotonic `no_std` builds
    /// test every relative `NodeId` ordering alongside random `std` v4 UUIDs.
    fn fresh_permuted_node_ids<const N: usize>(trial: usize) -> [NodeId; N] {
        let mut raw = [NodeId::default(); N];
        for slot in &mut raw {
            *slot = NodeId::new();
        }
        let mut permuted = [NodeId::default(); N];
        for i in 0..N {
            let step = (2 * (trial % N) + 1).max(1);
            let src_idx = (i * step + trial) % N;
            // Ensure bijection even when gcd(step, N) > 1 by falling back to cyclic rotation.
            permuted[i] = if shares_common_factor(N, step) {
                raw[(i + trial) % N]
            } else {
                raw[src_idx]
            };
        }
        permuted
    }

    const fn shares_common_factor(mut a: usize, mut b: usize) -> bool {
        while b != 0 {
            let r = a % b;
            a = b;
            b = r;
        }
        a != 1
    }

    fn dense_location(
        order: &[Vec<RenderExecutionUnit>],
        target: DenseNodeId,
    ) -> Option<(usize, usize, usize)> {
        for (layer_idx, layer) in order.iter().enumerate() {
            for (unit_idx, unit) in layer.iter().enumerate() {
                match unit {
                    RenderExecutionUnit::Node(d) if *d == target => {
                        return Some((layer_idx, unit_idx, 0));
                    }
                    RenderExecutionUnit::Chain(chain) => {
                        if let Some(pos) = chain.iter().position(|&d| d == target) {
                            return Some((layer_idx, unit_idx, pos));
                        }
                    }
                    RenderExecutionUnit::Node(_) => {}
                }
            }
        }
        None
    }

    fn assert_all_live_wires_topological(state: &AudioThreadState, trial: usize, block: usize) {
        for w in &state.topology_wires {
            if w.feedback {
                continue;
            }
            let u = state.resolve_dense_id(w.source).expect("wire source dense");
            let v = state.resolve_dense_id(w.target).expect("wire target dense");
            let (lu, uu, pu) =
                dense_location(&state.topology_execution_order, u).expect("u scheduled");
            let (lv, uv, pv) =
                dense_location(&state.topology_execution_order, v).expect("v scheduled");
            let strictly_ordered = lu < lv || (lu == lv && uu == uv && pu < pv);
            assert!(
                strictly_ordered,
                "trial {trial} block {block}: live wire ({u} -> {v}) inverted in topology_execution_order: u=({lu},{uu},{pu}), v=({lv},{uv},{pv}), order={:?}",
                state.topology_execution_order
            );
        }
    }

    fn build_chain_topology(chain: &[NodeId], defs: &[(NodeId, NodeDefinition)]) -> AudioCommand {
        let mut wires = Vec::with_capacity(chain.len().saturating_sub(1));
        for pair in chain.windows(2) {
            wires.push(RenderWire {
                source: pair[0],
                source_port: 0,
                target: pair[1],
                target_port: 0,
                feedback: false,
            });
        }
        let execution_order = chain
            .iter()
            .copied()
            .map(|id| vec![ExecutionUnit::Node(id)])
            .collect();
        AudioCommand::UpdateTopology {
            wires,
            execution_order,
            definitions: defs.to_vec(),
            modulations: Vec::new(),
        }
    }

    #[test]
    fn test_topology_crossfade_node_moved_downstream_never_inverts_master_chain() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        for trial in 0..TRIAL_COUNT {
            let mut state = AudioThreadState::new(TEST_CHANNELS, TEST_SAMPLE_RATE_HZ);
            state.pool.ensure_warm(64);
            state.realtime_safety_checks = false;

            let [
                gen_id,
                moving_id,
                mixer_id,
                stage1_id,
                stage2_id,
                stage3_id,
                out_id,
            ] = fresh_permuted_node_ids::<7>(trial);

            let gen_node = Box::new(TestSineGen::new(220.0, 0.5));
            let moving_node = Box::new(TestGainStage::new("MovingLooper", 1.0));
            let mixer_node = Box::new(TestGainStage::new("Mixer", 1.0));
            let stage1_node = Box::new(TestGainStage::new("Stage1", 1.0));
            let stage2_node = Box::new(TestGainStage::new("Stage2", 1.0));
            let stage3_node = Box::new(TestGainStage::new("Stage3", 1.0));
            let out_node = Box::new(TestGainStage::new("OutputBus", 1.0));

            let defs = vec![
                (gen_id, gen_node.definition()),
                (moving_id, moving_node.definition()),
                (mixer_id, mixer_node.definition()),
                (stage1_id, stage1_node.definition()),
                (stage2_id, stage2_node.definition()),
                (stage3_id, stage3_node.definition()),
                (out_id, out_node.definition()),
            ];

            let rx = QueueReceiver::new(vec![
                AudioCommand::SpawnNode(gen_id, gen_node),
                AudioCommand::SpawnNode(moving_id, moving_node),
                AudioCommand::SpawnNode(mixer_id, mixer_node),
                AudioCommand::SpawnNode(stage1_id, stage1_node),
                AudioCommand::SpawnNode(stage2_id, stage2_node),
                AudioCommand::SpawnNode(stage3_id, stage3_node),
                AudioCommand::SpawnNode(out_id, out_node),
                AudioCommand::SetMasterOutput(Some(out_id)),
                build_chain_topology(
                    &[
                        gen_id, moving_id, mixer_id, stage1_id, stage2_id, stage3_id, out_id,
                    ],
                    &defs,
                ),
            ]);

            let mut out = [0.0_f32; TEST_BLOCK_SAMPLES];
            for blk in 0..4 {
                state.process(&mut out, None, &rx);
                let rms = rms_f32(&out);
                assert!(
                    rms > MIN_AUDIBLE_RMS,
                    "trial {trial} pre-swap block {blk}: expected audible RMS > {MIN_AUDIBLE_RMS}, got {rms}"
                );
            }
            assert!(state.has_rendered_audio);

            // Move `MovingNode` downstream of `Stage3` (mirrors switching LiveLooper from Track 1 to Master Bus).
            rx.push(build_chain_topology(
                &[
                    gen_id, mixer_id, stage1_id, stage2_id, stage3_id, moving_id, out_id,
                ],
                &defs,
            ));

            for blk in 0..10 {
                state.process(&mut out, None, &rx);
                assert_all_live_wires_topological(&state, trial, blk);
                let rms = rms_f32(&out);
                assert!(
                    rms > MIN_AUDIBLE_RMS,
                    "trial {trial} post-swap block {blk}: master chain silenced (RMS={rms:.6} <= {MIN_AUDIBLE_RMS})"
                );
            }
        }
    }

    #[test]
    fn test_topology_crossfade_swapped_fx_order_never_cycles_or_silences() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        for trial in 0..TRIAL_COUNT {
            let mut state = AudioThreadState::new(TEST_CHANNELS, TEST_SAMPLE_RATE_HZ);
            state.pool.ensure_warm(64);
            state.realtime_safety_checks = false;

            let [gen_id, fx_a_id, fx_b_id, mixer_id] = fresh_permuted_node_ids::<4>(trial);

            let gen_node = Box::new(TestSineGen::new(330.0, 0.5));
            let fx_a = Box::new(TestGainStage::new("FxA", 0.9));
            let fx_b = Box::new(TestGainStage::new("FxB", 0.9));
            let mixer = Box::new(TestGainStage::new("Mixer", 1.0));

            let defs = vec![
                (gen_id, gen_node.definition()),
                (fx_a_id, fx_a.definition()),
                (fx_b_id, fx_b.definition()),
                (mixer_id, mixer.definition()),
            ];

            let rx = QueueReceiver::new(vec![
                AudioCommand::SpawnNode(gen_id, gen_node),
                AudioCommand::SpawnNode(fx_a_id, fx_a),
                AudioCommand::SpawnNode(fx_b_id, fx_b),
                AudioCommand::SpawnNode(mixer_id, mixer),
                AudioCommand::SetMasterOutput(Some(mixer_id)),
                build_chain_topology(&[gen_id, fx_a_id, fx_b_id, mixer_id], &defs),
            ]);

            let mut out = [0.0_f32; TEST_BLOCK_SAMPLES];
            for blk in 0..4 {
                state.process(&mut out, None, &rx);
                let rms = rms_f32(&out);
                assert!(
                    rms > MIN_AUDIBLE_RMS,
                    "trial {trial} pre-swap block {blk}: expected RMS > {MIN_AUDIBLE_RMS}, got {rms}"
                );
            }

            // Hot-swap `Gen -> FxA -> FxB -> Mixer` into `Gen -> FxB -> FxA -> Mixer` while playing.
            rx.push(build_chain_topology(
                &[gen_id, fx_b_id, fx_a_id, mixer_id],
                &defs,
            ));

            for blk in 0..10 {
                state.process(&mut out, None, &rx);
                assert_all_live_wires_topological(&state, trial, blk);
                let rms = rms_f32(&out);
                assert!(
                    rms > MIN_AUDIBLE_RMS,
                    "trial {trial} post-swap block {blk}: swapped FX order silenced output (RMS={rms:.6} <= {MIN_AUDIBLE_RMS})"
                );
            }
        }
    }
}
