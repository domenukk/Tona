//! Fused linear `RenderExecutionUnit::Chain` execution on `AudioThreadPool` worker threads.
//!
//! Independent track FX chains (`Synth -> Filter -> Chorus -> Compressor -> TrackBus`) clustered
//! by [`crate::scheduler::GraphScheduler`] have zero cross-chain dependencies within a layer.
//! Running each linear chain back-to-back inside one [`ParallelTask`] keeps intermediate buffers
//! hot in L1 cache on a single worker thread while parallelizing across tracks with one barrier.

use crate::{
    AudioThreadState, DataValue, DenseNodeId, ProcessContext,
    buffer_pool::AudioBufferPool,
    engine::types::{BufferRef, MAX_PARALLEL_CHAIN_TAIL, ParallelTask},
};

/// Base scheduler weight credited per node inside a parallelizable `Chain`.
pub(crate) const PARALLEL_CHAIN_STAGE_WEIGHT: u32 = 2;

impl AudioThreadState {
    /// Returns `true` when `chain` can be fused into a single worker-thread [`ParallelTask`].
    #[must_use]
    pub(crate) fn can_parallelize_chain(&self, chain: &[DenseNodeId]) -> bool {
        if chain.is_empty() || chain.len() > 1 + MAX_PARALLEL_CHAIN_TAIL {
            return false;
        }
        #[cfg(feature = "jit")]
        if chain.len() <= 32 && self.jit_chains.contains_key(chain) {
            return false;
        }

        for (pos, &dense_id) in chain.iter().enumerate() {
            let is_some = dense_id < self.nodes.len() && self.nodes[dense_id].is_some();
            let is_faulty = dense_id < self.faulty_nodes.len() && self.faulty_nodes[dense_id];
            let is_active = self
                .active_nodes
                .as_ref()
                .is_none_or(|active| dense_id < active.len() && active[dense_id]);
            if !(is_some && !is_faulty && is_active) {
                return false;
            }
            if dense_id >= self.dense_to_id.len() {
                return false;
            }
            let node_id = self.dense_to_id[dense_id];
            let is_frozen = self
                .node_to_track_id
                .get(&node_id)
                .and_then(|tid| self.track_frozen_states.get(tid))
                .is_some_and(|&frozen| frozen);
            if is_frozen || self.has_active_engine_bypass_or_fade(dense_id) {
                return false;
            }
            if pos + 1 < chain.len()
                && self
                    .node_allocations
                    .get(dense_id)
                    .and_then(Option::as_ref)
                    .is_some_and(|a| a.output_track_id.is_some())
            {
                return false;
            }
            if pos >= 1 {
                let has_auto_ports = self
                    .node_automation_ports
                    .get(dense_id)
                    .and_then(Option::as_ref)
                    .is_some_and(|v| !v.is_empty());
                let has_param_auto = self
                    .node_parameter_automations
                    .get(dense_id)
                    .and_then(Option::as_ref)
                    .is_some_and(|v| !v.is_empty());
                let has_mods = self
                    .node_modulations
                    .get(dense_id)
                    .and_then(Option::as_ref)
                    .is_some_and(|v| !v.is_empty());
                let has_pdc = self
                    .input_delay_frames
                    .get(dense_id)
                    .and_then(Option::as_ref)
                    .is_some_and(|m| !m.is_empty());
                let has_pre_send = self
                    .node_allocations
                    .get(dense_id)
                    .and_then(Option::as_ref)
                    .is_some_and(|a| a.first_fx_track_id.is_some());
                let has_port_xfade = self.topology_crossfade_pos
                    < self.topology_crossfade_total_samples
                    && self
                        .active_port_crossfades
                        .iter()
                        .any(|xf| xf.target_dense == dense_id);
                if has_auto_ports
                    || has_param_auto
                    || has_mods
                    || has_pdc
                    || has_pre_send
                    || has_port_xfade
                {
                    return false;
                }
            }
        }
        true
    }

    /// Returns `true` when `chain` can be fused as a macro-node inside a multi-layer DAG span.
    #[must_use]
    pub(crate) fn can_parallelize_dag_chain(&self, chain: &[DenseNodeId]) -> bool {
        if !self.can_parallelize_chain(chain) {
            return false;
        }
        let head = chain[0];
        let tail = *chain.last().unwrap_or(&head);
        let head_has_track_hooks = self
            .node_allocations
            .get(head)
            .and_then(Option::as_ref)
            .is_some_and(|a| a.first_fx_track_id.is_some() || a.output_track_id.is_some());
        let tail_has_track_hooks = self
            .node_allocations
            .get(tail)
            .and_then(Option::as_ref)
            .is_some_and(|a| a.first_fx_track_id.is_some() || a.output_track_id.is_some());
        !head_has_track_hooks && !tail_has_track_hooks
    }

    /// Populates the fused `chain_tail` stages of `task` from `chain[1..]` using disjoint state slices.
    fn populate_chain_tail_fields(
        nodes: &mut [Option<alloc::boxed::Box<dyn crate::GraphNode>>],
        dense_to_id: &[crate::NodeId],
        node_silent_samples: &[usize],
        node_bypass_fades: &[f32],
        node_allocations: &[Option<crate::engine::NodeAllocation>],
        chain: &[DenseNodeId],
        task: &mut ParallelTask,
    ) {
        let tail_slice = &chain[1..];
        task.chain_tail_len = tail_slice.len() as u8;
        task.final_dense_id = *chain.last().unwrap_or(&chain[0]);

        for (slot_idx, &tail_dense) in tail_slice.iter().enumerate() {
            let stage = &mut task.chain_tail[slot_idx];
            stage.dense_id = tail_dense;
            stage.real_node_id = dense_to_id[tail_dense];
            stage.node = nodes[tail_dense].take();
            stage.silent_samples = match node_silent_samples.get(tail_dense) {
                Some(&s) => s,
                None => 0,
            };
            stage.bypass_fade = match node_bypass_fades.get(tail_dense) {
                Some(&f) => f,
                None => 0.0,
            };
            stage.output_refs.clear();
            stage.input_port_count = if let Some(Some(alloc)) = node_allocations.get(tail_dense) {
                stage.output_refs.extend_from_slice(&alloc.outputs);
                alloc.inputs.len().min(u16::MAX as usize) as u16
            } else {
                1
            };
        }

        if let Some(&last_dense) = chain.last()
            && last_dense != chain[0]
        {
            task.output_refs.clear();
            if let Some(Some(alloc)) = node_allocations.get(last_dense) {
                task.output_refs.extend_from_slice(&alloc.outputs);
            }
        }
    }

    /// Populates a fused [`ParallelTask`] from `chain` (`chain[0]` in head + `chain[1..]` in `chain_tail`).
    pub(crate) fn prepare_chain_into_task(
        &mut self,
        chain: &[DenseNodeId],
        frames: usize,
        task: &mut ParallelTask,
    ) -> bool {
        if chain.is_empty() || !self.prepare_node_into_task(chain[0], frames, task) {
            return false;
        }
        Self::populate_chain_tail_fields(
            &mut self.nodes,
            &self.dense_to_id,
            &self.node_silent_samples,
            &self.node_bypass_fades,
            &self.node_allocations,
            chain,
            task,
        );
        true
    }

    /// Populates a fused [`ParallelTask`] in-place inside `self.tasks_scratch[active_tasks]`.
    pub(crate) fn prepare_chain_for_parallel(
        &mut self,
        chain: &[DenseNodeId],
        frames: usize,
        active_tasks: usize,
    ) -> usize {
        if chain.is_empty() {
            return active_tasks;
        }
        let next_tasks = self.prepare_node_for_parallel(chain[0], frames, active_tasks);
        if next_tasks == active_tasks {
            return active_tasks;
        }
        let task = &mut self.tasks_scratch[active_tasks];
        Self::populate_chain_tail_fields(
            &mut self.nodes,
            &self.dense_to_id,
            &self.node_silent_samples,
            &self.node_bypass_fades,
            &self.node_allocations,
            chain,
            task,
        );
        next_tasks
    }

    /// Executes fused `task.chain_tail[..task.chain_tail_len]` stages sequentially on the worker thread.
    pub(crate) fn execute_chain_tail_stages(
        task: &mut ParallelTask,
        frames: usize,
        context: &ProcessContext<'_>,
        local_pool: &mut AudioBufferPool,
    ) {
        let tail_len = usize::from(task.chain_tail_len);
        for stage_idx in 0..tail_len {
            let Some(mut prev_outputs) = task.outputs.take() else {
                return;
            };
            let stage = &mut task.chain_tail[stage_idx];
            let Some(mut node) = stage.node.take() else {
                prev_outputs.return_to_pool(local_pool);
                return;
            };

            let port0 = prev_outputs.take(0).unwrap_or(DataValue::None);
            prev_outputs.clear(local_pool);
            prev_outputs.push(port0);
            let target_ports = usize::from(stage.input_port_count).max(1);
            while prev_outputs.len() < target_ports {
                prev_outputs.push(DataValue::None);
            }
            let inputs = prev_outputs;

            let any_input_activity = match inputs.get(0) {
                Some(DataValue::Audio(buf)) => !buf.is_silent(),
                Some(DataValue::Midi(buf)) => !buf.as_vec().is_empty(),
                Some(DataValue::Control(c)) => c.abs() > 1e-6,
                _ => false,
            };

            let ctx = ProcessContext {
                budget_start_time: None,
                sample_rate: context.sample_rate,
                transport: context.transport,
                delta_time: context.delta_time,
                channels: context.channels,
                node_id: stage.real_node_id,
                precision: context.precision,
                status_queue: context.status_queue,
                ipc_status_queue: context.ipc_status_queue,
                auto_bypass_active: context.auto_bypass_active,
                budget_micros: context.budget_micros,
                hardware_input: context.hardware_input,
                realtime_safety_checks: context.realtime_safety_checks,
                param_slices: &crate::graph::context::EMPTY_PARAM_SLICES,
                parameters: &[],
                parameter_registry: context.parameter_registry,
                visualizer_config: context.visualizer_config,
                subsystem_mask: context.subsystem_mask,
                active_take: None,
            };

            let drain_samples =
                (node.tail_samples() as usize).saturating_add(node.latency_samples() as usize);
            let is_silent =
                !any_input_activity && node.active_voices() == 0 && !node.is_generator();
            let subsystem_disabled = !node.subsystem_role().is_enabled_in(context.subsystem_mask);
            let is_bypassed = node.is_bypassed()
                || subsystem_disabled
                || (context.auto_bypass_active && node.can_auto_bypass());
            let target_fade = if is_bypassed { 1.0 } else { 0.0 };
            let current_fade = if subsystem_disabled {
                1.0
            } else {
                stage.bypass_fade
            };
            let auto_suspend = is_silent
                && !node.is_generator()
                && node.subsystem_role() == crate::graph::NodeSubsystemRole::PureProcessor
                && stage.silent_samples >= drain_samples;

            let mut out = if (current_fade - target_fade).abs() > 0.001 && !auto_suspend {
                let out_xf = crate::engine::execution::node::crossfade_bypass_processing(
                    &mut node,
                    inputs,
                    frames,
                    &ctx,
                    local_pool,
                    target_fade,
                    current_fade,
                );
                let any_output_activity = Self::has_input_activity(&out_xf);
                stage.silent_samples = if !is_silent || any_output_activity {
                    0
                } else {
                    stage.silent_samples + frames
                };
                out_xf
            } else if is_bypassed || auto_suspend {
                let mut silent_outputs = local_pool.get_data_batch(stage.output_refs.len());
                for (i, out_ref) in stage.output_refs.iter().enumerate() {
                    let passed = if is_bypassed && i < inputs.len() {
                        match (out_ref, &inputs[i]) {
                            (BufferRef::Audio(_), DataValue::Audio(in_buf)) => {
                                Some(DataValue::Audio(in_buf.clone_with_pool(local_pool)))
                            }
                            (BufferRef::Midi(_), DataValue::Midi(in_buf)) => {
                                Some(DataValue::Midi(in_buf.clone_midi_with_pool(local_pool)))
                            }
                            (BufferRef::Control(_), DataValue::Control(c)) => {
                                Some(DataValue::Control(*c))
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    if let Some(p) = passed {
                        silent_outputs.push(p);
                    } else {
                        match out_ref {
                            BufferRef::Audio(_) => {
                                let mut buf = local_pool.get_audio_buffer(frames, context.channels);
                                buf.make_silent();
                                silent_outputs.push(DataValue::Audio(buf));
                            }
                            BufferRef::Midi(_) => {
                                silent_outputs.push(DataValue::Midi(local_pool.get_midi_buffer()));
                            }
                            BufferRef::Control(_) => {
                                silent_outputs.push(DataValue::Control(0.0));
                            }
                            _ => silent_outputs.push(DataValue::None),
                        }
                    }
                }
                inputs.return_to_pool(local_pool);
                stage.silent_samples += frames;
                silent_outputs
            } else {
                let process_start = crate::instant_now();
                let mut stage_out = node.process_buffer(inputs, frames, local_pool, &ctx);
                let duration_us = crate::instant_elapsed_us(process_start);
                for val in stage_out.iter_mut() {
                    if let DataValue::Audio(buf) = val
                        && !buf.is_silent()
                        && buf.gain().abs() <= 1.0
                        && buf.as_raw().iter().all(|&s| {
                            (s.to_bits() & crate::graph::buffers::audio_buffer::F32_ABS_BITS_MASK)
                                <= crate::graph::buffers::audio_buffer::SILENCE_THRESHOLD_BITS
                        })
                    {
                        buf.make_silent();
                    }
                }
                let any_output_activity = Self::has_input_activity(&stage_out);
                if !is_silent || any_output_activity {
                    stage.silent_samples = 0;
                } else {
                    stage.silent_samples += frames;
                }
                if let Some(queue) = ctx.status_queue {
                    queue.push(crate::status::StatusUpdate::NodeCpuUsage {
                        node_id: stage.real_node_id,
                        duration_us,
                    });
                }
                stage_out
            };

            for val in out.0.as_vec_mut().iter_mut() {
                val.sanitize_non_finite_in_batch();
            }
            stage.bypass_fade = target_fade;
            stage.node = Some(node);
            task.outputs = Some(out);
        }
    }

    /// Restores all fused `chain_tail` nodes and metadata from `task` back into `AudioThreadState`.
    pub(crate) fn restore_chain_tail_from_task(&mut self, task: &mut ParallelTask) {
        let tail_len = usize::from(task.chain_tail_len);
        for slot in task.chain_tail.iter_mut().take(tail_len) {
            let dense_id = slot.dense_id;
            let silent = slot.silent_samples;
            let fade = slot.bypass_fade;
            if let Some(n) = slot.node.take() {
                while dense_id >= self.nodes.len() {
                    self.nodes.push(None);
                }
                self.nodes[dense_id] = Some(n);
            }
            if dense_id < self.node_silent_samples.len() {
                self.node_silent_samples[dense_id] = silent;
            }
            if dense_id < self.node_bypass_fades.len() {
                self.node_bypass_fades[dense_id] = fade;
            }
        }
        task.chain_tail_len = 0;
    }

    /// Restores a task's nodes/delays and writes fail-closed silent outputs after a deadline miss.
    pub(crate) fn silence_timed_out_task(
        &mut self,
        task: &mut ParallelTask,
        frames: usize,
        channels: usize,
    ) {
        let head_dense_id = task.node_id;
        let final_dense_id = task.final_dense_id;
        if let Some(node) = task.node.take() {
            while head_dense_id >= self.nodes.len() {
                self.nodes.push(None);
            }
            self.nodes[head_dense_id] = Some(node);
        }
        if let Some(d) = task.delays.take() {
            while head_dense_id >= self.input_delays.len() {
                self.input_delays.push(None);
            }
            self.input_delays[head_dense_id] = Some(d);
        }
        if let Some(outputs) = task.outputs.take() {
            outputs.return_to_pool(&mut self.pool);
        }
        for (_idx, buf) in task.automation_to_inject.drain(..) {
            buf.recycle(&mut self.pool);
        }
        for (_idx, buf) in task.parameter_automation.drain(..) {
            buf.recycle(&mut self.pool);
        }
        if task.chain_tail_len > 0 {
            self.restore_chain_tail_from_task(task);
        }
        let silent = self.generate_silent_outputs(final_dense_id, frames, channels);
        self.handle_node_outputs(final_dense_id, silent);
    }

    /// Updates load-shedding state and diagnostics when parallel execution misses its deadline.
    pub(crate) fn record_parallel_timeout(
        &mut self,
        context: &ProcessContext,
        pending_workers: usize,
    ) {
        self.auto_bypass_active = true;
        self.last_graph_telemetry.auto_bypass_active = true;
        let budget_u32 = context.budget_micros.min(u64::from(u32::MAX)) as u32;
        self.last_process_duration_us = self.last_process_duration_us.max(budget_u32);
        if !crate::safety::is_in_real_time_context() {
            crate::logging::warn!(
                "Parallel audio execution missed deadline ({} us budget, {} pending worker(s)); emitted fail-closed silence",
                context.budget_micros,
                pending_workers
            );
        }
    }

    /// Pre-compiles and caches the multi-layer parallel DAG execution plan off the real-time
    /// thread so subsequent real-time audio callbacks execute multi-layer DAGs with zero
    /// heap allocations under `RealTimeGuard`.
    pub fn precompile_parallel_dag(&mut self) {
        if self.topology_execution_order.len() <= 1 || !self.has_multilayer_parallel_candidate() {
            return;
        }
        let fingerprint = self.compute_dag_topology_fingerprint();
        let mut plan = self.thread_pool.take_cached_dag_plan();
        let needs_rebuild = match &plan {
            Some(cached) => cached.fingerprint != fingerprint,
            None => true,
        };
        if needs_rebuild {
            if let Some(old_plan) = plan.take() {
                self.recycle_cached_dag_plan(old_plan);
            }
            plan = Some(self.build_cached_dag_plan(fingerprint));
        }
        self.thread_pool.restore_cached_dag_plan(plan);
    }

    /// Fast zero-allocation pre-check: returns `true` only when the current topology has at
    /// least two layers and at least one layer with `> 1` unit (otherwise multi-layer DAG
    /// scheduling cannot expose any cross-branch parallelism).
    #[inline]
    #[must_use]
    fn has_multilayer_parallel_candidate(&self) -> bool {
        self.topology_execution_order.len() >= 2
            && self
                .topology_execution_order
                .iter()
                .any(|layer| layer.len() > 1)
    }

    /// Ensures the cached multi-layer DAG execution plan matches the current graph topology,
    /// returning the current topology fingerprint when a multi-layer candidate exists.
    ///
    /// Performs zero heap allocations in steady state when the topology fingerprint matches,
    /// and never allocates while inside a real-time audio callback (`RealTimeGuard`).
    pub(crate) fn ensure_cached_dag_plan(&mut self) -> Option<u64> {
        if !self.has_multilayer_parallel_candidate() {
            return None;
        }
        let fingerprint = self.compute_dag_topology_fingerprint();
        let mut plan = self.thread_pool.take_cached_dag_plan();
        let matches_cached = plan
            .as_ref()
            .is_some_and(|cached| cached.fingerprint == fingerprint);
        if matches_cached {
            self.thread_pool.restore_cached_dag_plan(plan);
            return Some(fingerprint);
        }
        if crate::safety::is_in_real_time_context() {
            // Never allocate a fresh DAG cache inside a RealTimeGuard audio callback;
            // keep any previous plan untouched until rebuilt off-RT and fall back safely
            // to pre-allocated single-layer parallel dispatch for this block.
            self.thread_pool.restore_cached_dag_plan(plan);
            return None;
        }
        if let Some(old_plan) = plan.take() {
            self.recycle_cached_dag_plan(old_plan);
        }
        let rebuilt = self.build_cached_dag_plan(fingerprint);
        self.thread_pool.restore_cached_dag_plan(Some(rebuilt));
        Some(fingerprint)
    }

    /// Attempts to execute a cached multi-layer DAG span starting at `layer_idx`.
    ///
    /// Returns `Some(end_layer)` when a multi-layer DAG executed (advancing the layer loop
    /// past the entire fused span without per-layer barriers), or `None` to fall back to
    /// standard single-layer execution.
    pub(crate) fn try_execute_dag_span_at(
        &mut self,
        layer_idx: usize,
        expected_fingerprint: u64,
        frames: usize,
        context: &ProcessContext,
    ) -> Option<usize> {
        let mut plan = self.thread_pool.take_cached_dag_plan()?;
        if plan.fingerprint != expected_fingerprint {
            self.thread_pool.restore_cached_dag_plan(Some(plan));
            return None;
        }
        let span_pos = plan
            .spans
            .iter()
            .position(|span| span.start_layer == layer_idx);
        let Some(span_idx) = span_pos else {
            self.thread_pool.restore_cached_dag_plan(Some(plan));
            return None;
        };

        if !self.should_execute_dag_span(&plan.spans[span_idx]) {
            self.thread_pool.restore_cached_dag_plan(Some(plan));
            return None;
        }

        let end_layer = plan.spans[span_idx].end_layer;
        let executed = self.execute_dag_span(&mut plan.spans[span_idx], frames, context);
        self.thread_pool.restore_cached_dag_plan(Some(plan));
        executed.then_some(end_layer)
    }

    fn recycle_cached_dag_plan(&mut self, plan: crate::engine::dag_pool::CachedDagPlan) {
        for span in plan.spans {
            for task in span.tasks_scratch {
                task.inputs.return_to_pool(&mut self.pool);
                if let Some(outputs) = task.outputs {
                    outputs.return_to_pool(&mut self.pool);
                }
                for (_idx, buf) in task.automation_to_inject {
                    buf.recycle(&mut self.pool);
                }
                for (_idx, buf) in task.parameter_automation {
                    buf.recycle(&mut self.pool);
                }
            }
        }
    }

    fn compute_dag_topology_fingerprint(&self) -> u64 {
        const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
        const FNV_PRIME: u64 = 0x0100_0000_01b3;
        const TAG_NODE: u64 = 1;
        const TAG_CHAIN: u64 = 2;
        const TAG_LAYER_SEP: u64 = 0xFF;

        let mix = |h: &mut u64, val: u64| {
            *h ^= val;
            *h = h.wrapping_mul(FNV_PRIME);
        };
        let mix_buf_ref = |h: &mut u64, br: BufferRef| {
            let (tag, idx) = match br {
                BufferRef::Audio(i) => (1u64, i as u64),
                BufferRef::Feedback(i) => (2u64, i as u64),
                BufferRef::Midi(i) => (3u64, i as u64),
                BufferRef::Control(i) => (4u64, i as u64),
                BufferRef::Empty => (0u64, 0u64),
            };
            mix(h, (tag << 48) ^ idx);
        };

        let mut hash = FNV_OFFSET_BASIS;
        mix(&mut hash, self.topology_rebuild_count);
        mix(&mut hash, self.topology_execution_order.len() as u64);
        mix(&mut hash, self.nodes.len() as u64);
        mix(
            &mut hash,
            self.master_output_node.map_or(u64::MAX, |id| id as u64),
        );
        mix(&mut hash, self.track_output_nodes.len() as u64);
        mix(&mut hash, self.track_first_fx_nodes.len() as u64);
        mix(&mut hash, self.track_frozen_states.len() as u64);
        mix(&mut hash, self.track_input_routings.len() as u64);
        mix(&mut hash, self.track_output_routings.len() as u64);
        mix(&mut hash, self.active_port_crossfades.len() as u64);
        let xfade_active = self.topology_crossfade_pos < self.topology_crossfade_total_samples;
        mix(&mut hash, u64::from(xfade_active));
        mix(&mut hash, u64::from(self.transport.recording));
        #[cfg(feature = "jit")]
        mix(&mut hash, self.jit_chains.len() as u64);

        for layer in &self.topology_execution_order {
            mix(&mut hash, TAG_LAYER_SEP);
            mix(&mut hash, layer.len() as u64);
            for unit in layer {
                match unit {
                    crate::RenderExecutionUnit::Node(dense_id) => {
                        mix(&mut hash, TAG_NODE);
                        self.mix_node_fingerprint(&mut hash, *dense_id, &mix, &mix_buf_ref);
                    }
                    crate::RenderExecutionUnit::Chain(chain) => {
                        mix(&mut hash, TAG_CHAIN);
                        mix(&mut hash, chain.len() as u64);
                        for &dense_id in chain {
                            self.mix_node_fingerprint(&mut hash, dense_id, &mix, &mix_buf_ref);
                        }
                    }
                }
            }
        }
        hash
    }

    fn mix_node_fingerprint(
        &self,
        hash: &mut u64,
        dense_id: DenseNodeId,
        mix: &impl Fn(&mut u64, u64),
        mix_buf_ref: &impl Fn(&mut u64, BufferRef),
    ) {
        mix(hash, dense_id as u64);
        let is_some = dense_id < self.nodes.len() && self.nodes[dense_id].is_some();
        let is_faulty = dense_id < self.faulty_nodes.len() && self.faulty_nodes[dense_id];
        let is_active = self
            .active_nodes
            .as_ref()
            .is_none_or(|a| dense_id < a.len() && a[dense_id]);
        let flags = u64::from(is_some) | (u64::from(is_faulty) << 1) | (u64::from(is_active) << 2);
        mix(hash, flags);
        if let Some(Some(alloc)) = self.node_allocations.get(dense_id) {
            mix(hash, alloc.first_fx_track_id.map_or(u64::MAX, |t| t as u64));
            mix(hash, alloc.output_track_id.map_or(u64::MAX, |t| t as u64));
            mix(hash, alloc.inputs.len() as u64);
            for &br in &alloc.inputs {
                mix_buf_ref(hash, br);
            }
            mix(hash, alloc.outputs.len() as u64);
            for &br in &alloc.outputs {
                mix_buf_ref(hash, br);
            }
        }
        let mod_len = self
            .node_modulations
            .get(dense_id)
            .and_then(Option::as_ref)
            .map_or(0, alloc::vec::Vec::len);
        mix(hash, mod_len as u64);
    }

    fn is_unit_dag_fusable(&self, unit: &crate::RenderExecutionUnit) -> bool {
        match unit {
            crate::RenderExecutionUnit::Node(dense_id) => {
                let d = *dense_id;
                let is_some = d < self.nodes.len() && self.nodes[d].is_some();
                let is_faulty = d < self.faulty_nodes.len() && self.faulty_nodes[d];
                let is_active = self
                    .active_nodes
                    .as_ref()
                    .is_none_or(|active| d < active.len() && active[d]);
                if !(is_some && !is_faulty && is_active && d < self.dense_to_id.len()) {
                    return false;
                }
                let node_id = self.dense_to_id[d];
                let is_frozen = self
                    .node_to_track_id
                    .get(&node_id)
                    .and_then(|tid| self.track_frozen_states.get(tid))
                    .is_some_and(|&frozen| frozen);
                if is_frozen {
                    return false;
                }
                let has_track_hooks = self
                    .node_allocations
                    .get(d)
                    .and_then(Option::as_ref)
                    .is_some_and(|a| a.first_fx_track_id.is_some() || a.output_track_id.is_some());
                !has_track_hooks
            }
            crate::RenderExecutionUnit::Chain(chain) => self.can_parallelize_dag_chain(chain),
        }
    }

    fn build_cached_dag_plan(
        &mut self,
        fingerprint: u64,
    ) -> crate::engine::dag_pool::CachedDagPlan {
        let mut spans = alloc::vec::Vec::new();
        let xfade_active = self.topology_crossfade_pos < self.topology_crossfade_total_samples
            && !self.active_port_crossfades.is_empty();
        let has_track_bus_hooks =
            !self.track_input_routings.is_empty() || !self.track_output_routings.is_empty();
        if xfade_active
            || self.transport.recording
            || has_track_bus_hooks
            || self.topology_execution_order.len() < 2
        {
            return crate::engine::dag_pool::CachedDagPlan { fingerprint, spans };
        }

        let num_layers = self.topology_execution_order.len();
        let mut layer_idx = 0usize;
        while layer_idx + 1 < num_layers {
            if let Some(span) = self.try_build_dag_span_from(layer_idx) {
                let next_layer = span.end_layer;
                spans.push(span);
                layer_idx = next_layer;
            } else {
                layer_idx += 1;
            }
        }

        crate::engine::dag_pool::CachedDagPlan { fingerprint, spans }
    }

    fn try_build_dag_span_from(
        &mut self,
        start_layer: usize,
    ) -> Option<crate::engine::dag_pool::CachedGraphDag> {
        use crate::engine::dag_pool::{
            CachedGraphDag, DagIntraWire, DagSchedule, DagUnitSpec, DagWireList,
        };

        let num_layers = self.topology_execution_order.len();
        let mut units: alloc::vec::Vec<DagUnitSpec> = alloc::vec::Vec::new();
        let mut producer_by_ref: hashbrown::HashMap<(u8, usize), (usize, usize)> =
            hashbrown::HashMap::new();
        let mut produced_nodes: hashbrown::HashSet<DenseNodeId> = hashbrown::HashSet::new();
        let mut edges: alloc::vec::Vec<(usize, usize)> = alloc::vec::Vec::new();
        let mut unit_wires: alloc::vec::Vec<DagWireList> = alloc::vec::Vec::new();
        let mut has_wide_layer = false;
        let mut end_layer = start_layer;

        while end_layer < num_layers {
            let layer = &self.topology_execution_order[end_layer];
            if layer.is_empty() || !layer.iter().all(|u| self.is_unit_dag_fusable(u)) {
                break;
            }

            // Reject extending the span if any unit in this layer collides on an output BufferRef
            // or reads a port modulation sourced inside the current span.
            let mut layer_conflict = false;
            let mut layer_outputs: alloc::vec::Vec<(u8, usize)> = alloc::vec::Vec::new();
            for unit in layer {
                let (head, tail) = match unit {
                    crate::RenderExecutionUnit::Node(d) => (*d, *d),
                    crate::RenderExecutionUnit::Chain(c) => (c[0], *c.last().unwrap_or(&c[0])),
                };
                if let Some(Some(mods)) = self.node_modulations.get(head) {
                    for binding in mods {
                        if let crate::graph::ModulationSource::Port(src_d, _)
                        | crate::graph::ModulationSource::VoicePort(src_d, _) = binding.source
                            && produced_nodes.contains(&src_d)
                        {
                            layer_conflict = true;
                            break;
                        }
                    }
                }
                if layer_conflict {
                    break;
                }
                if let Some(Some(alloc)) = self.node_allocations.get(tail) {
                    for &out_ref in &alloc.outputs {
                        if let Some(key) = Self::buffer_ref_dag_key(out_ref) {
                            if producer_by_ref.contains_key(&key) || layer_outputs.contains(&key) {
                                layer_conflict = true;
                                break;
                            }
                            layer_outputs.push(key);
                        }
                    }
                }
                if layer_conflict {
                    break;
                }
            }
            if layer_conflict {
                break;
            }

            if layer.len() > 1 {
                has_wide_layer = true;
            }

            for unit in layer {
                let task_idx = units.len();
                let (spec, head, tail) = match unit {
                    crate::RenderExecutionUnit::Node(d) => (DagUnitSpec::Node(*d), *d, *d),
                    crate::RenderExecutionUnit::Chain(c) => (
                        DagUnitSpec::Chain(c.clone()),
                        c[0],
                        *c.last().unwrap_or(&c[0]),
                    ),
                };
                let mut wires = DagWireList::new();
                if let Some(Some(alloc)) = self.node_allocations.get(head) {
                    for (dst_port, &in_ref) in alloc.inputs.iter().enumerate() {
                        if let Some(key) = Self::buffer_ref_dag_key(in_ref)
                            && let Some(&(src_task, src_port)) = producer_by_ref.get(&key)
                            && src_task < task_idx
                        {
                            edges.push((src_task, task_idx));
                            wires.push(DagIntraWire {
                                dst_port,
                                src_task,
                                src_port,
                            });
                        }
                    }
                }
                if let Some(Some(alloc)) = self.node_allocations.get(tail) {
                    for (src_port, &out_ref) in alloc.outputs.iter().enumerate() {
                        if let Some(key) = Self::buffer_ref_dag_key(out_ref) {
                            producer_by_ref.insert(key, (task_idx, src_port));
                        }
                    }
                }
                match &spec {
                    DagUnitSpec::Node(d) => {
                        produced_nodes.insert(*d);
                    }
                    DagUnitSpec::Chain(c) => {
                        for &d in c {
                            produced_nodes.insert(d);
                        }
                    }
                }
                units.push(spec);
                unit_wires.push(wires);
            }

            end_layer += 1;
        }

        if end_layer - start_layer < 2 || units.len() < 3 {
            return None;
        }

        let schedule = match DagSchedule::from_edges(units.len(), &edges) {
            Ok(s) => s,
            Err(err) => {
                crate::logging::warn!(
                    "Multi-layer DAG schedule validation failed for layers {start_layer}..{end_layer}: {err}"
                );
                return None;
            }
        };
        if !has_wide_layer && schedule.roots().len() <= 1 {
            return None;
        }

        let mut tasks_scratch = alloc::vec::Vec::with_capacity(units.len());
        for _idx in 0..units.len() {
            tasks_scratch.push(ParallelTask::new_empty(self.pool.get_data_batch(0)));
        }

        Some(CachedGraphDag {
            start_layer,
            end_layer,
            units,
            unit_wires,
            schedule,
            tasks_scratch,
        })
    }

    #[inline]
    const fn buffer_ref_dag_key(br: BufferRef) -> Option<(u8, usize)> {
        match br {
            BufferRef::Audio(idx) => Some((1, idx)),
            BufferRef::Midi(idx) => Some((2, idx)),
            BufferRef::Control(idx) => Some((3, idx)),
            BufferRef::Feedback(_) | BufferRef::Empty => None,
        }
    }

    fn should_execute_dag_span(&self, span: &crate::engine::dag_pool::CachedGraphDag) -> bool {
        use crate::engine::dag_pool::DagUnitSpec;

        if !self.parallel_enabled
            || span.units.len() < 2
            || span.units.len() <= span.schedule.max_depth()
        {
            return false;
        }
        let mut total_weight = 0u32;
        for unit in &span.units {
            match unit {
                DagUnitSpec::Node(dense_id) => {
                    if self.has_active_engine_bypass_or_fade(*dense_id) {
                        return false;
                    }
                    if let Some(Some(node)) = self.nodes.get(*dense_id) {
                        let extra = if node.is_heavy() {
                            10 * node.active_voices().max(1)
                        } else {
                            0
                        };
                        total_weight = total_weight.saturating_add(1 + extra);
                    }
                }
                DagUnitSpec::Chain(chain) => {
                    if !self.can_parallelize_dag_chain(chain) {
                        return false;
                    }
                    for &dense_id in chain {
                        if let Some(Some(node)) = self.nodes.get(dense_id) {
                            let extra = if node.is_heavy() {
                                10 * node.active_voices().max(1)
                            } else {
                                0
                            };
                            total_weight =
                                total_weight.saturating_add(PARALLEL_CHAIN_STAGE_WEIGHT + extra);
                        }
                    }
                }
            }
        }
        total_weight >= crate::engine::MIN_WEIGHT_FOR_PARALLEL_LAYER
    }

    fn execute_dag_span(
        &mut self,
        span: &mut crate::engine::dag_pool::CachedGraphDag,
        frames: usize,
        context: &ProcessContext,
    ) -> bool {
        use crate::engine::{
            ParallelExecStatus,
            dag_pool::{DagUnitSpec, compute_parallel_deadline_micros},
            parallel::LOCAL_REBALANCE_WATERMARK,
        };

        let unit_count = span.units.len();
        let mut prepared_count = 0usize;
        for idx in 0..unit_count {
            let ok = match &span.units[idx] {
                DagUnitSpec::Node(dense_id) => {
                    self.prepare_node_into_task(*dense_id, frames, &mut span.tasks_scratch[idx])
                }
                DagUnitSpec::Chain(chain) => {
                    self.prepare_chain_into_task(chain, frames, &mut span.tasks_scratch[idx])
                }
            };
            if !ok {
                break;
            }
            prepared_count += 1;
        }

        if prepared_count != unit_count {
            for task in span.tasks_scratch.iter_mut().take(prepared_count) {
                self.silence_timed_out_task(task, frames, context.channels);
            }
            return false;
        }

        let deadline_micros = compute_parallel_deadline_micros(
            self.realtime_safety_checks && context.realtime_safety_checks,
            context.budget_micros,
        );
        let status = self.thread_pool.process_dag_tasks_with_deadline(
            &span.schedule,
            &mut span.tasks_scratch[..unit_count],
            &span.unit_wires[..unit_count],
            frames,
            context,
            deadline_micros,
        );

        match status {
            ParallelExecStatus::Completed => {
                for task in span.tasks_scratch.iter_mut().take(unit_count) {
                    self.commit_completed_task_output(task);
                }
            }
            ParallelExecStatus::TimedOut { pending_workers } => {
                for task in span.tasks_scratch.iter_mut().take(unit_count) {
                    self.silence_timed_out_task(task, frames, context.channels);
                }
                self.record_parallel_timeout(context, pending_workers);
            }
        }
        self.pool
            .rebalance_excess_to_global(LOCAL_REBALANCE_WATERMARK);
        true
    }
}
