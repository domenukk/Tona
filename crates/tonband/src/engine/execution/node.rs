use alloc::boxed::Box;

use crate::{
    DataBatch, DataValue, NodeId, ProcessContext,
    engine::{state::AudioThreadState, types::NodeLookupContext},
    graph::{GraphNode, RenderExecutionUnit},
};

/// Threshold above which a bypass-fade transition requires a per-sample wet/dry crossfade block.
const BYPASS_FADE_EPSILON: f32 = 0.001;

impl AudioThreadState {
    pub(crate) fn execute_node_processing(&mut self, frames: usize, frames_processed: usize) {
        if let Some(ref mut resample_buf) = self.master_resample_buffer {
            resample_buf.fill(0.0);
        }
        for b in self.automation_buffers_scratch.drain(..).flatten() {
            b.recycle(&mut self.pool);
        }
        #[cfg(feature = "all_modules")]
        self.automation_buffers_scratch
            .resize_with(self.arranger.state.automation_curves.len(), || None);
        self.node_bypass_fades.resize(self.nodes.len(), 0.0);
        #[cfg(not(feature = "all_modules"))]
        {
            _ = frames_processed;
        }

        #[cfg(feature = "all_modules")]
        self.prepare_automation_buffers(frames, frames_processed);

        let hardware_input = self.hardware_input.take();

        let empty_map = self
            .empty_time_sig_map
            .take()
            .unwrap_or_else(|| alloc::sync::Arc::new(alloc::vec::Vec::new()));
        let time_sig_map = core::mem::replace(&mut self.transport.time_sig_map, empty_map);
        let tempo_map = self.transport.tempo_map.take();
        let transport = crate::graph::Transport {
            tempo_map,
            time_sig_map,
            ..self.transport
        };
        let status_queue_arc = self.status_queue.take();
        let ipc_status_queue_arc = self.ipc_status_queue.take();
        let sr_f32 = crate::fast_math::sample_rate_f32(self.sample_rate);
        let delta_time = 1.0_f32 / sr_f32 * frames as f32 * transport.playback_speed;
        let budget_micros = ((frames as f32 * 1_000_000.0) / sr_f32).max(1.0) as u64;
        let context = ProcessContext {
            budget_start_time: None,
            sample_rate: self.sample_rate,
            transport: &transport,
            delta_time,
            channels: self.hardware_channels,
            node_id: crate::graph::NodeId::default(),
            precision: crate::graph::context::ProcessingPrecision::F32,
            status_queue: status_queue_arc.as_deref(),
            ipc_status_queue: ipc_status_queue_arc.as_deref(),
            auto_bypass_active: self.auto_bypass_active,
            budget_micros,
            hardware_input: hardware_input.as_ref(),
            realtime_safety_checks: self.realtime_safety_checks,
            param_slices: &crate::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: crate::graph::context::VisualizerConfig::default(),
            subsystem_mask: self.subsystem_mask,
            active_take: None,
        };

        #[cfg(feature = "aot-exports")]
        if self.try_aot_process(&context, hardware_input.as_ref(), frames) {
            self.empty_time_sig_map = Some(core::mem::replace(
                &mut self.transport.time_sig_map,
                transport.time_sig_map,
            ));
            self.transport.tempo_map = transport.tempo_map;
            self.hardware_input = hardware_input;
            self.status_queue = status_queue_arc;
            self.ipc_status_queue = ipc_status_queue_arc;
            return;
        }

        self.execute_topology_layers(frames, &context);

        self.empty_time_sig_map = Some(core::mem::replace(
            &mut self.transport.time_sig_map,
            transport.time_sig_map,
        ));
        self.transport.tempo_map = transport.tempo_map;
        self.hardware_input = hardware_input;
        self.status_queue = status_queue_arc;
        self.ipc_status_queue = ipc_status_queue_arc;
    }

    /// Fills automation scratch buffers from arranger curves.
    #[cfg(feature = "all_modules")]
    fn prepare_automation_buffers(&mut self, frames: usize, frames_processed: usize) {
        if !self.arranger.state.automation_curves.is_empty() {
            let sr_f32 = crate::fast_math::sample_rate_f32(self.sample_rate);
            let bpm = self.transport.bpm.max(1.0);
            let bps_q64 = crate::fast_math::beats_delta_q64(1, bpm, 1.0, sr_f32);
            let start_q64 = crate::fast_math::f64_to_i128_q64_soft_free(self.transport.position)
                .saturating_add(i128::from(frames_processed as i64).saturating_mul(bps_q64));
            let start_q32 = (start_q64 >> crate::fast_math::Q32_SHIFT) as i64;
            let step_q32 = (bps_q64 >> crate::fast_math::Q32_SHIFT) as i64;
            for (curve_idx, curve) in self.arranger.state.automation_curves.iter().enumerate() {
                let mut buf = self.pool.get_audio_buffer(frames, 1);
                let raw = buf.as_raw_mut();

                curve
                    .lane
                    .evaluate_block_q32(start_q32, step_q32, frames, raw);

                self.automation_buffers_scratch[curve_idx] =
                    Some(crate::graph::AutomationBuffer::new(buf.into_inner()));
            }
        }
    }

    /// Attempts ahead-of-time compiled DSP processing. Returns true if AOT was used.
    #[cfg(feature = "aot-exports")]
    fn try_aot_process(
        &mut self,
        context: &ProcessContext,
        hardware_input: Option<&crate::AudioBuffer>,
        frames: usize,
    ) -> bool {
        let Some(aot_proc) = self.aot_process else {
            return false;
        };

        let mut chosen_buf_idx = None;
        if let Some(master_id) = self.master_output_node
            && let Some(Some(alloc)) = self.node_allocations.get(master_id)
        {
            for out_ref in &alloc.outputs {
                if let crate::engine::types::BufferRef::Audio(idx) = *out_ref {
                    chosen_buf_idx = Some(idx);
                    break;
                }
            }
        }

        let Some(idx) = chosen_buf_idx else {
            return false;
        };
        let mut input_buf = self.pool.get_audio_buffer(frames, self.hardware_channels);
        if let Some(b) = hardware_input {
            input_buf.as_raw_mut().copy_from_slice(b.as_raw());
        } else {
            input_buf.make_silent();
        }

        if let Some(Some(crate::graph::DataValue::Audio(out_buf))) = self.buffers.get_mut(idx) {
            // SAFETY: FFI call to AOT compiled DSP assembly block. The source and destination pointers are guaranteed to be valid, non-overlapping slices of length `frames`.
            unsafe {
                aot_proc(
                    input_buf.as_raw().as_ptr(),
                    out_buf.as_raw_mut().as_mut_ptr(),
                    frames,
                    &raw mut self.pool,
                    context,
                );
            }
        }

        self.pool.return_audio_buffer(input_buf);
        true
    }

    /// Processes all topology layers in order, fusing qualifying multi-layer parallel
    /// subgraphs into a single dependency-counter DAG dispatch without per-layer barriers.
    fn execute_topology_layers(&mut self, frames: usize, context: &ProcessContext) {
        let allow_parallel =
            self.parallel_enabled && frames >= crate::engine::MIN_PARALLEL_BLOCK_FRAMES;

        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        let dag_fingerprint = if allow_parallel && self.topology_execution_order.len() > 1 {
            self.ensure_cached_dag_plan()
        } else {
            None
        };

        let mut layer_idx = 0usize;
        while layer_idx < self.topology_execution_order.len() {
            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            if let Some(fp) = dag_fingerprint
                && let Some(next_layer) =
                    self.try_execute_dag_span_at(layer_idx, fp, frames, context)
            {
                crate::cycle_trace::mark(crate::cycle_trace::TracePoint::ParallelWaitEnd);
                layer_idx = next_layer;
                continue;
            }

            let layer = core::mem::take(&mut self.topology_execution_order[layer_idx]);

            let use_parallel = allow_parallel && self.should_parallelize_layer(&layer);

            if use_parallel {
                #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
                {
                    self.process_layer_parallel(&layer, frames, context);
                    crate::cycle_trace::mark(crate::cycle_trace::TracePoint::ParallelWaitEnd);
                }
                #[cfg(not(all(feature = "std", not(target_arch = "wasm32"))))]
                {
                    for unit in &layer {
                        match unit {
                            RenderExecutionUnit::Node(dense_id) => {
                                let id = *dense_id;
                                let node_id = self.dense_to_id[id];
                                self.process_node_sequential_dense(id, node_id, frames, context);
                            }
                            RenderExecutionUnit::Chain(chain) => {
                                self.execute_chain_sequential(chain, frames, context);
                            }
                        }
                    }
                }
            } else {
                for unit in &layer {
                    match unit {
                        RenderExecutionUnit::Node(dense_id) => {
                            let id = *dense_id;
                            let node_id = self.dense_to_id[id];
                            self.process_node_sequential_dense(id, node_id, frames, context);
                        }
                        RenderExecutionUnit::Chain(chain) => {
                            self.execute_chain_sequential(chain, frames, context);
                        }
                    }
                }
            }
            self.topology_execution_order[layer_idx] = layer;
            layer_idx += 1;
        }
    }

    /// Determines whether a topology layer should use parallel processing.
    ///
    /// Both standalone [`RenderExecutionUnit::Node`] units and parallelizable
    /// [`RenderExecutionUnit::Chain`] units are dispatched across [`AudioThreadPool`] workers
    /// in [`Self::process_layer_parallel`], requiring at least two parallelizable units whose
    /// combined weight meets [`crate::engine::MIN_WEIGHT_FOR_PARALLEL_LAYER`].
    fn should_parallelize_layer(&self, layer: &[RenderExecutionUnit]) -> bool {
        self.parallel_enabled
            && layer.len() > 1
            && cfg!(all(feature = "std", not(target_arch = "wasm32")))
            && {
                let mut parallel_units = 0usize;
                let mut node_weight = 0u32;
                for unit in layer {
                    match unit {
                        RenderExecutionUnit::Node(dense_id) => {
                            let id = *dense_id;
                            if self.has_active_engine_bypass_or_fade(id) {
                                return false;
                            }
                            if let Some(Some(node)) = self.nodes.get(id) {
                                parallel_units += 1;
                                let extra_weight = if node.is_heavy() {
                                    10 * node.active_voices().max(1)
                                } else {
                                    0
                                };
                                node_weight += 1 + extra_weight;
                            }
                        }
                        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
                        RenderExecutionUnit::Chain(chain) => {
                            if self.can_parallelize_chain(chain) {
                                parallel_units += 1;
                                for &id in chain {
                                    if let Some(Some(node)) = self.nodes.get(id) {
                                        let extra = if node.is_heavy() {
                                            10 * node.active_voices().max(1)
                                        } else {
                                            0
                                        };
                                        node_weight += crate::engine::parallel_chains::PARALLEL_CHAIN_STAGE_WEIGHT + extra;
                                    }
                                }
                            }
                        }
                        #[cfg(not(all(feature = "std", not(target_arch = "wasm32"))))]
                        RenderExecutionUnit::Chain(_) => {}
                    }
                }
                parallel_units > 1 && node_weight >= crate::engine::MIN_WEIGHT_FOR_PARALLEL_LAYER
            }
    }

    pub fn check_and_inject_frozen_cache(
        &mut self,
        track_id: usize,
        outputs: DataBatch,
        frames: usize,
    ) -> DataBatch {
        if self
            .track_frozen_states
            .get(&track_id)
            .is_some_and(|&frozen| frozen)
            && let Some(cache) = self.track_frozen_caches.get(&track_id)
        {
            let channels = self.hardware_channels;
            let start_frame = self.transport.position_samples.max(0) as usize;
            let start_sample = start_frame * channels;
            let end_sample = start_sample + frames * channels;

            let mut buf = self.pool.get_audio_buffer(frames, channels);
            let out_slice = buf.as_raw_mut();
            if start_sample < cache.len() {
                let end = end_sample.min(cache.len());
                let copy_len = end - start_sample;
                out_slice[..copy_len].copy_from_slice(&cache[start_sample..end]);
                if copy_len < out_slice.len() {
                    out_slice[copy_len..].fill(0.0);
                }
            } else {
                out_slice.fill(0.0);
            }

            outputs.return_to_pool(&mut self.pool);
            let mut new_outputs = self.pool.get_data_batch(1);
            new_outputs.push(DataValue::Audio(buf));
            return new_outputs;
        }
        outputs
    }

    pub fn process_node_sequential(
        &mut self,
        node_id: NodeId,
        frames: usize,
        context: &ProcessContext,
    ) {
        let Some(dense_id) = self.node_id_to_dense.get(&node_id).copied() else {
            return;
        };
        self.process_node_sequential_dense(dense_id, node_id, frames, context);
    }

    pub(crate) fn process_node_sequential_dense(
        &mut self,
        dense_id: usize,
        node_id: NodeId,
        frames: usize,
        context: &ProcessContext,
    ) {
        let is_in_bounds = dense_id < self.nodes.len();
        let is_some = is_in_bounds && self.nodes[dense_id].is_some();
        let is_faulty = dense_id < self.faulty_nodes.len() && self.faulty_nodes[dense_id];
        let is_active = self
            .active_nodes
            .as_ref()
            .is_none_or(|active| dense_id < active.len() && active[dense_id]);

        if !(is_some && !is_faulty && is_active) {
            return;
        }

        let mut input_batch = self.collect_node_inputs(dense_id);
        self.apply_master_resample_routing(dense_id, frames, &mut input_batch);
        self.apply_track_bus_routing(dense_id, frames, &mut input_batch);

        let current_track_id = self
            .node_allocations
            .get(dense_id)
            .and_then(|o| o.as_ref())
            .and_then(|alloc| alloc.first_fx_track_id);
        if let Some(track_id) = current_track_id {
            self.apply_sends(track_id, &input_batch, false, frames);
        }

        self.apply_pdc_sequential(dense_id, &mut input_batch);

        let any_input_activity = Self::has_input_activity(&input_batch);

        self.apply_automation_to_inputs(dense_id, &mut input_batch);

        let outputs = self.run_node_processing(
            dense_id,
            node_id,
            frames,
            context,
            input_batch,
            any_input_activity,
        );

        self.apply_post_processing(dense_id, outputs, frames);
    }

    /// Runs node processing with bypass, silence optimization, or normal path.
    fn run_node_processing(
        &mut self,
        dense_id: usize,
        node_id: NodeId,
        frames: usize,
        context: &ProcessContext,
        input_batch: DataBatch,
        any_input_activity: bool,
    ) -> DataBatch {
        let Some(mut node) = self.nodes[dense_id].take() else {
            return input_batch;
        };
        if !node.subsystem_role().is_enabled_in(context.subsystem_mask) {
            self.node_bypass_fades[dense_id] = 1.0;
            self.nodes[dense_id] = Some(node);
            return input_batch;
        }

        let tail_samples_val = node.tail_samples();
        let drain_samples =
            (tail_samples_val as usize).saturating_add(node.latency_samples() as usize);

        // Report non-zero tail size to host DAW for offline render extension.
        if tail_samples_val > 0
            && let Some(queue) = context.status_queue
        {
            queue.push(crate::status::StatusUpdate::NodeTailSize {
                node_id,
                tail_samples: tail_samples_val,
            });
        }

        let engine_bypassed = self.is_engine_node_bypassed(dense_id, node_id);
        let is_bypassed = engine_bypassed
            || node.is_bypassed()
            || (self.auto_bypass_active && node.can_auto_bypass());
        let target_fade = if is_bypassed { 1.0 } else { 0.0 };
        let current_fade = self.node_bypass_fades[dense_id];

        let result = {
            let mut param_slices = crate::graph::context::EMPTY_PARAM_SLICES;
            {
                let lookup_ctx = NodeLookupContext {
                    automation_buffers_scratch: &self.automation_buffers_scratch,
                    node_parameter_automations: &self.node_parameter_automations,
                    node_modulations: &self.node_modulations,
                    node_id_to_dense: &self.node_id_to_dense,
                    node_allocations: &self.node_allocations,
                    buffers: &self.buffers,
                    parameter_overrides: &self.parameter_overrides,
                    status_queue: self.status_queue.as_deref(),
                    node_bypass_fades: &self.node_bypass_fades,
                };
                Self::collect_parameter_slices(
                    &lookup_ctx,
                    dense_id,
                    &mut param_slices,
                    &mut self.event_param_bufs,
                    &mut self.pool,
                    frames,
                );
            }

            let mut compat_params: [(usize, &[f32]); 32] = [(0, &[]); 32];
            let mut compat_count = 0;
            for (idx, slot) in param_slices.iter().enumerate() {
                if let Some(buf) = slot {
                    compat_params[compat_count] = (idx, buf);
                    compat_count += 1;
                }
            }

            let has_automation = compat_count > 0;
            let is_generator = node.is_generator();
            let is_silent = !any_input_activity
                && !has_automation
                && node.active_voices() == 0
                && !is_generator;

            let mut ctx = *context;
            ctx.node_id = node_id;
            ctx.param_slices = &param_slices;
            ctx.parameters = &compat_params[..compat_count];

            let auto_suspend = is_silent
                && node.subsystem_role() == crate::graph::NodeSubsystemRole::PureProcessor
                && dense_id < self.node_silent_samples.len()
                && self.node_silent_samples[dense_id] >= drain_samples;

            if (current_fade - target_fade).abs() > BYPASS_FADE_EPSILON && !auto_suspend {
                let out = crossfade_bypass_processing(
                    &mut node,
                    input_batch,
                    frames,
                    &ctx,
                    &mut self.pool,
                    target_fade,
                    current_fade,
                );
                if dense_id < self.node_silent_samples.len() {
                    let any_output_activity = Self::has_input_activity(&out);
                    if !is_silent || any_output_activity {
                        self.node_silent_samples[dense_id] = 0;
                    } else {
                        self.node_silent_samples[dense_id] += frames;
                    }
                }
                out
            } else if is_bypassed {
                if dense_id < self.node_silent_samples.len() {
                    self.node_silent_samples[dense_id] += frames;
                }
                self.build_bypass_output_batch(dense_id, input_batch, frames, context.channels)
            } else if auto_suspend {
                input_batch.return_to_pool(&mut self.pool);
                self.node_silent_samples[dense_id] += frames;
                self.generate_silent_outputs(dense_id, frames, context.channels)
            } else {
                normal_node_processing(
                    dense_id,
                    &mut node,
                    input_batch,
                    frames,
                    &ctx,
                    &mut self.pool,
                    (&mut self.node_silent_samples, is_silent),
                )
            }
        };

        self.node_bypass_fades[dense_id] = target_fade;
        self.mark_node_bypass_rendered(dense_id, node_id);
        self.nodes[dense_id] = Some(node);
        result
    }

    /// Checks if any input in the batch has non-silent audio, non-empty MIDI, or non-zero control signal.
    pub(crate) fn has_input_activity(input_batch: &DataBatch) -> bool {
        for val in input_batch.iter() {
            match val {
                DataValue::Audio(buf) if !buf.is_silent() => return true,
                DataValue::Midi(buf) if !buf.as_vec().is_empty() => return true,
                DataValue::Control(c) if c.abs() > 1e-6 => return true,
                _ => {}
            }
        }
        false
    }

    /// Applies automation curve data to node inputs.
    fn apply_automation_to_inputs(&mut self, dense_id: usize, input_batch: &mut DataBatch) {
        if dense_id < self.node_automation_ports.len()
            && let Some(ports) = self.node_automation_ports[dense_id].as_ref()
        {
            for &(p_idx, local_idx, curve_idx) in ports {
                if let Some(l_idx) = local_idx
                    && self
                        .parameter_overrides
                        .get(dense_id)
                        .and_then(|arr| arr.get(l_idx as usize))
                        .is_some_and(|&overridden| overridden)
                {
                    continue;
                }
                if let Some(Some(buf)) = self.automation_buffers_scratch.get(curve_idx) {
                    input_batch.set(
                        p_idx,
                        DataValue::Automation(buf.clone_with_pool(&mut self.pool)),
                        &mut self.pool,
                    );
                }
            }
        }
    }

    /// Builds a port-type-safe pass-through batch when a node is bypassed.
    ///
    /// Moves matching input buffers zero-copy into the declared output slots and
    /// synthesizes silent/empty defaults for any missing or type-mismatched output ports.
    pub(super) fn build_bypass_output_batch(
        &mut self,
        dense_id: usize,
        mut input_batch: DataBatch,
        frames: usize,
        channels: usize,
    ) -> DataBatch {
        let output_count = match self.node_allocations.get(dense_id) {
            Some(Some(alloc)) => alloc.outputs.len(),
            _ => 0,
        };
        if output_count == 0 {
            return input_batch;
        }

        let mut bypass_outputs = self.pool.get_data_batch(output_count);
        for port_idx in 0..output_count {
            let out_ref = self.node_allocations[dense_id]
                .as_ref()
                .map(|alloc| alloc.outputs[port_idx]);
            let mut moved = match (out_ref, input_batch.get(port_idx)) {
                (Some(crate::engine::types::BufferRef::Audio(_)), Some(DataValue::Audio(_)))
                | (Some(crate::engine::types::BufferRef::Midi(_)), Some(DataValue::Midi(_)))
                | (
                    Some(crate::engine::types::BufferRef::Control(_)),
                    Some(DataValue::Control(_)),
                ) => input_batch.take(port_idx),
                _ => None,
            };
            // Fallback for FX nodes whose primary audio input is declared after control ports
            // (e.g. `GranularNode`, `MixerNode`): forward the first connected audio input pin.
            if moved.is_none()
                && port_idx == 0
                && matches!(out_ref, Some(crate::engine::types::BufferRef::Audio(_)))
            {
                moved = self.take_primary_audio_input(dense_id, &mut input_batch);
            }

            if let Some(val) = moved {
                bypass_outputs.push(val);
            } else {
                match out_ref {
                    Some(crate::engine::types::BufferRef::Audio(_)) => {
                        let mut buf = self.pool.get_audio_buffer(frames, channels);
                        buf.make_silent();
                        bypass_outputs.push(DataValue::Audio(buf));
                    }
                    Some(crate::engine::types::BufferRef::Midi(_)) => {
                        bypass_outputs.push(DataValue::Midi(self.pool.get_midi_buffer()));
                    }
                    Some(crate::engine::types::BufferRef::Control(_)) => {
                        bypass_outputs.push(DataValue::Control(0.0));
                    }
                    _ => bypass_outputs.push(DataValue::None),
                }
            }
        }
        input_batch.return_to_pool(&mut self.pool);
        bypass_outputs
    }

    /// Takes the first connected dedicated audio input buffer for a bypassed FX node whose audio
    /// input sits at `port_idx > 0` (excluding control+audio modulation inputs).
    pub(crate) fn take_primary_audio_input(
        &self,
        dense_id: usize,
        input_batch: &mut DataBatch,
    ) -> Option<DataValue> {
        let def = self.node_definitions.get(dense_id)?.as_ref()?;
        for (in_idx, port_def) in def.inputs.iter().enumerate() {
            let is_dedicated_audio = port_def.data_types.contains(&crate::graph::DataType::Audio)
                && !port_def
                    .data_types
                    .contains(&crate::graph::DataType::Control);
            if is_dedicated_audio && matches!(input_batch.get(in_idx), Some(DataValue::Audio(_))) {
                return input_batch.take(in_idx);
            }
        }
        None
    }

    /// Generates silent output buffers for auto-suspended or timed-out nodes.
    pub(crate) fn generate_silent_outputs(
        &mut self,
        dense_id: usize,
        frames: usize,
        channels: usize,
    ) -> DataBatch {
        let mut silent_outputs = if let Some(Some(alloc)) = self.node_allocations.get(dense_id) {
            self.pool.get_data_batch(alloc.outputs.len())
        } else {
            self.pool.get_data_batch(0)
        };

        if let Some(Some(alloc)) = self.node_allocations.get(dense_id) {
            for out_buf in &alloc.outputs {
                match out_buf {
                    crate::engine::types::BufferRef::Audio(_) => {
                        let mut buf = self.pool.get_audio_buffer(frames, channels);
                        buf.make_silent();
                        silent_outputs.push(DataValue::Audio(buf));
                    }
                    crate::engine::types::BufferRef::Midi(_) => {
                        silent_outputs.push(DataValue::Midi(self.pool.get_midi_buffer()));
                    }
                    crate::engine::types::BufferRef::Control(_) => {
                        silent_outputs.push(DataValue::Control(0.0));
                    }
                    _ => silent_outputs.push(DataValue::None),
                }
            }
        }
        silent_outputs
    }

    /// Applies post-processing: frozen cache injection, sends, and output routing.
    fn apply_post_processing(&mut self, dense_id: usize, outputs: DataBatch, frames: usize) {
        let (first_fx_track_id, current_track_id) = self
            .node_allocations
            .get(dense_id)
            .and_then(|o| o.as_ref())
            .map_or((None, None), |alloc| {
                (alloc.first_fx_track_id, alloc.output_track_id)
            });
        let mut outputs = outputs;
        if let Some(track_id) = current_track_id {
            outputs = self.check_and_inject_frozen_cache(track_id, outputs, frames);
            self.apply_sends(track_id, &outputs, true, frames);
        }
        if let Some(track_id) = first_fx_track_id {
            let is_gen = self
                .nodes
                .get(dense_id)
                .and_then(|n| n.as_ref())
                .is_some_and(|n| n.is_generator());
            if is_gen {
                self.apply_sends(track_id, &outputs, false, frames);
            }
        }

        self.handle_node_outputs(dense_id, outputs);

        for buf in &mut self.event_param_bufs {
            if let Some(b) = buf.take() {
                self.pool.return_audio_buffer(b);
            }
        }
    }
}

/// Processes a node with bypass crossfade blending between dry (bypassed) and wet (processed) signals.
pub(crate) fn crossfade_bypass_processing(
    node: &mut Box<dyn GraphNode>,
    input_batch: DataBatch,
    frames: usize,
    ctx: &ProcessContext,
    pool: &mut crate::AudioBufferPool,
    target_fade: f32,
    current_fade: f32,
) -> DataBatch {
    let mut dry_batch = pool.get_data_batch(input_batch.len());
    for i in 0..input_batch.len() {
        if let Some(val) = input_batch.get(i) {
            dry_batch.push(val.clone_with_pool(pool));
        }
    }

    let mut render_ctx = *ctx;
    render_ctx.auto_bypass_active = false;
    render_ctx.budget_start_time = None;
    let mut out = {
        #[cfg(feature = "std")]
        let _guard = crate::safety::RealTimeGuard::new();
        node.process_buffer(input_batch, frames, pool, &render_ctx)
    };
    let steps = frames.max(1) as f32;
    let fade_step = (target_fade - current_fade) / steps;

    for i in 0..out.len() {
        if let (Some(DataValue::Audio(wet)), Some(DataValue::Audio(dry))) =
            (out.get_mut(i), dry_batch.get_mut(i))
        {
            wet.bake_gain();
            dry.bake_gain();
            let wet_ch = wet.channels().max(1);
            let dry_ch = dry.channels().max(1);
            let wet_raw = wet.as_raw_mut();
            let dry_raw = dry.as_raw();
            let mut fade = current_fade;
            for f in 0..frames {
                let clamped_fade = fade.clamp(0.0, 1.0);
                let wet_g = 1.0 - clamped_fade;
                let dry_g = clamped_fade;
                for c in 0..wet_ch {
                    let wet_idx = f * wet_ch + c;
                    let dry_idx = f * dry_ch + c.min(dry_ch - 1);
                    if wet_idx < wet_raw.len() && dry_idx < dry_raw.len() {
                        wet_raw[wet_idx] = wet_raw[wet_idx] * wet_g + dry_raw[dry_idx] * dry_g;
                    }
                }
                fade += fade_step;
            }
        }
    }
    dry_batch.return_to_pool(pool);
    out
}

/// Normal node processing path with timing instrumentation and silence tracking.
fn normal_node_processing(
    dense_id: usize,
    node: &mut Box<dyn GraphNode>,
    input_batch: DataBatch,
    frames: usize,
    ctx: &ProcessContext,
    pool: &mut crate::AudioBufferPool,
    silence: (&mut [usize], bool),
) -> DataBatch {
    let (node_silent_samples, is_silent) = silence;
    #[cfg(feature = "std")]
    let _guard = crate::safety::RealTimeGuard::new();

    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    let process_start = ctx.status_queue.map(|_| crate::instant_now());

    let mut out = node.process_buffer(input_batch, frames, pool, ctx);
    for val in out.iter_mut() {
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

    if dense_id < node_silent_samples.len() {
        let any_output_activity = AudioThreadState::has_input_activity(&out);
        if !is_silent || any_output_activity {
            node_silent_samples[dense_id] = 0;
        } else {
            node_silent_samples[dense_id] += frames;
        }
    }

    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    if let (Some(start), Some(queue)) = (process_start, ctx.status_queue) {
        let duration_us = crate::instant_elapsed_us(start);
        queue.push(crate::status::StatusUpdate::NodeCpuUsage {
            node_id: ctx.node_id,
            duration_us,
        });
    }
    out
}

#[cfg(test)]
mod crossfade_bypass_tests {
    use alloc::vec;

    use super::*;
    use crate::modules::chorus::ChorusNode;

    #[test]
    fn test_crossfade_bypass_bakes_lazy_gains_on_wet_and_dry() {
        const FRAMES: usize = 64;
        const CHANNELS: usize = 2;
        const LAZY_GAIN: f32 = 0.25;

        let mut pool = crate::AudioBufferPool::new();
        let ctx = ProcessContext::new(44_100.0, CHANNELS, 0);
        let mut node: Box<dyn GraphNode> = Box::new(ChorusNode::new());

        let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_buf.as_raw_mut().fill(1.0);
        in_buf.set_gain(LAZY_GAIN);

        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0), // dry passthrough inside chorus -> wet_raw = 0.25, gain = 1.0
        ]);

        let out = crossfade_bypass_processing(&mut node, batch, FRAMES, &ctx, &mut pool, 0.5, 0.5);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output from crossfade_bypass_processing");
        };
        assert!((out_buf.gain() - 1.0).abs() < 1e-6);
        for (i, &s) in out_buf.as_raw().iter().enumerate() {
            assert!(
                (s - LAZY_GAIN).abs() < 1e-5,
                "crossfade_bypass_processing must bake lazy gain on dry & wet (sample {i}: expected {LAZY_GAIN}, got {s})"
            );
        }
        out.return_to_pool(&mut pool);
    }
}
