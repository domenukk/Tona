#[cfg(not(feature = "std"))]
use super::*;
use crate::{
    AudioThreadState, DataValue, DenseNodeId, NodeId, ProcessContext, RenderExecutionUnit,
    buffer_pool::AudioBufferPool,
    engine::{BufferRef, NodeLookupContext, NodeProcessingInputs, ParallelTask},
};

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub(crate) struct PopulateTaskParams<'a> {
    pub task: &'a mut ParallelTask,
    pub dense_id: DenseNodeId,
    pub node_id: NodeId,
    pub node_inputs: NodeProcessingInputs<'a>,
    pub frames: usize,
}

impl AudioThreadState {
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub(crate) fn populate_parallel_task(
        params: PopulateTaskParams<'_>,
        ctx: &NodeLookupContext,
        node_silent_samples: &[usize],
        pool: &mut AudioBufferPool,
    ) {
        let task = params.task;
        let dense_id = params.dense_id;
        let node_id = params.node_id;
        let node_inputs = params.node_inputs;
        let frames = params.frames;
        task.node_id = dense_id;
        task.final_dense_id = dense_id;
        task.chain_tail_len = 0;
        task.real_node_id = node_id;
        task.node = Some(node_inputs.node);
        let old_inputs = core::mem::replace(&mut task.inputs, node_inputs.inputs);
        old_inputs.return_to_pool(pool);
        task.delays = node_inputs.delays;
        if let Some(df) = node_inputs.delay_frames {
            let task_df = task
                .delay_frames
                .get_or_insert_with(hashbrown::HashMap::new);
            task_df.clear();
            task_df.extend(df.iter().map(|(&k, &v)| (k, v)));
        } else if let Some(ref mut df) = task.delay_frames {
            df.clear();
        }
        task.automation_to_inject.clear();
        task.parameter_automation.clear();
        if let Some(old_out) = task.outputs.take() {
            old_out.return_to_pool(pool);
        }
        // NOLINT: a node with no recorded silence history has accumulated zero silent samples — zero is the correct initial value.
        task.silent_samples = node_silent_samples.get(dense_id).copied().unwrap_or(0);
        task.bypass_fade = ctx.node_bypass_fades.get(dense_id).copied().unwrap_or(0.0);

        task.output_refs.clear();
        if let Some(Some(alloc)) = ctx.node_allocations.get(dense_id) {
            task.output_refs.extend_from_slice(&alloc.outputs);
        }

        // Pre-resolve automation
        if let Some(ports) = node_inputs.automation_ports {
            for &(p_idx, local_idx, curve_idx) in ports {
                if let Some(l_idx) = local_idx
                    && ctx
                        .parameter_overrides
                        .get(dense_id)
                        .and_then(|arr| arr.get(l_idx as usize))
                        .is_some_and(|&overridden| overridden)
                {
                    continue;
                }
                if let Some(Some(buf)) = ctx.automation_buffers_scratch.get(curve_idx) {
                    task.automation_to_inject.push((
                        p_idx,
                        crate::graph::AutomationBuffer::clone_with_pool(buf, pool),
                    ));
                }
            }
        }

        // Unified Modulations
        if let Some(params) = ctx
            .node_parameter_automations
            .get(dense_id)
            .and_then(|o| o.as_ref())
        {
            for (param_idx, curve_idx) in params {
                if ctx
                    .parameter_overrides
                    .get(dense_id)
                    .and_then(|arr| arr.get(*param_idx as usize))
                    .is_some_and(|&overridden| overridden)
                {
                    continue;
                }
                if let Some(Some(buf)) = ctx.automation_buffers_scratch.get(*curve_idx) {
                    task.parameter_automation.push((
                        *param_idx,
                        crate::graph::AutomationBuffer::clone_with_pool(buf, pool),
                    ));
                }
            }
        }

        if let Some(modulations) = ctx.node_modulations.get(dense_id).and_then(|o| o.as_ref()) {
            for mod_binding in modulations {
                let param_idx = mod_binding.target_param_idx;
                if ctx
                    .parameter_overrides
                    .get(dense_id)
                    .and_then(|arr| arr.get(param_idx as usize))
                    .is_some_and(|&overridden| overridden)
                {
                    continue;
                }
                let amount = mod_binding.amount;
                let curve = mod_binding.curve;
                let polarity = mod_binding.polarity;

                let (src_slice, src_ch): (Option<&[f32]>, usize) = match mod_binding.source {
                    crate::graph::ModulationSource::Port(src_dense_id, port_idx)
                    | crate::graph::ModulationSource::VoicePort(src_dense_id, port_idx) => {
                        if let Some(alloc) = ctx
                            .node_allocations
                            .get(src_dense_id)
                            .and_then(|o| o.as_ref())
                            && let Some(&BufferRef::Audio(idx)) = alloc.outputs.get(port_idx)
                            && let Some(Some(crate::graph::DataValue::Audio(buf))) =
                                ctx.buffers.get(idx)
                        {
                            (Some(buf.as_raw()), buf.channels().max(1))
                        } else {
                            (None, 1)
                        }
                    }
                    crate::graph::ModulationSource::Curve(curve_idx) => {
                        if let Some(Some(buf)) = ctx.automation_buffers_scratch.get(curve_idx) {
                            (Some(buf.as_raw()), 1)
                        } else {
                            (None, 1)
                        }
                    }
                };

                if let Some(in_raw) = src_slice {
                    let avail_frames = in_raw.len() / src_ch;
                    if let Some((_, existing_buf)) = task
                        .parameter_automation
                        .iter_mut()
                        .find(|(idx, _)| *idx == param_idx)
                    {
                        let raw_out = existing_buf.audio.as_raw_mut();
                        let len = frames.min(avail_frames).min(raw_out.len());
                        for i in 0..len {
                            let mut sample = curve.apply(in_raw[i * src_ch]) * amount;
                            if polarity == crate::graph::PolarityMode::Unipolar && sample < 0.0 {
                                sample = 0.0;
                            }
                            raw_out[i] += sample;
                            if polarity == crate::graph::PolarityMode::Unipolar && raw_out[i] < 0.0
                            {
                                raw_out[i] = 0.0;
                            }
                            if !raw_out[i].is_finite() {
                                raw_out[i] = 0.0;
                            }
                        }
                    } else {
                        let mut dense_buf = pool.get_audio_buffer(frames, 1);
                        let raw_out = dense_buf.as_raw_mut();
                        let len = frames.min(avail_frames);
                        for i in 0..len {
                            let mut sample = curve.apply(in_raw[i * src_ch]) * amount;
                            if polarity == crate::graph::PolarityMode::Unipolar && sample < 0.0 {
                                sample = 0.0;
                            }
                            if !sample.is_finite() {
                                sample = 0.0;
                            }
                            raw_out[i] = sample;
                        }
                        task.parameter_automation.push((
                            param_idx,
                            crate::graph::AutomationBuffer::new(dense_buf.into_inner()),
                        ));
                    }
                }
            }
        }
    }
}

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
struct ThreadLocalState {
    pool: core::cell::RefCell<AudioBufferPool>,
}

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
thread_local! {
    static STATE: ThreadLocalState = ThreadLocalState {
        pool: core::cell::RefCell::new(AudioBufferPool::new()),
    };
}

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
const WORKER_PREWARM_BUFFERS: usize = 64;

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub(crate) const LOCAL_REBALANCE_WATERMARK: usize = 256;

impl AudioThreadState {
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub fn prewarm_worker_thread() {
        STATE.with(|state| {
            state.pool.borrow_mut().ensure_warm(WORKER_PREWARM_BUFFERS);
        });
    }

    /// Clones intra-DAG upstream outputs directly into `task.inputs` using the worker's
    /// thread-local buffer pool.
    ///
    /// # Safety
    /// `tasks_ptr` must point to a slice of `num_tasks` [`ParallelTask`]s where every
    /// `wire.src_task` is `< num_tasks`, has already completed writing `outputs` with an
    /// acquire-release happens-before edge, and does not alias `task`.
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub(crate) unsafe fn inject_dag_wire_inputs(
        task: &mut ParallelTask,
        tasks_ptr: *const ParallelTask,
        num_tasks: usize,
        wires: &[crate::engine::dag_pool::DagIntraWire],
    ) {
        STATE.with(|state| {
            let mut local_pool = state.pool.borrow_mut();
            local_pool.sync_expansion_policy_from_global();
            for wire in wires {
                if wire.src_task >= num_tasks {
                    continue;
                }
                // SAFETY: `wire.src_task < num_tasks` and `DagSchedule` guarantees the upstream
                // task finished before this downstream task was enqueued and never aliases `task`.
                let src_task = unsafe { &*tasks_ptr.add(wire.src_task) };
                if let Some(src_outputs) = src_task.outputs.as_ref()
                    && let Some(src_val) = src_outputs.get(wire.src_port)
                {
                    task.inputs
                        .merge_dag_wire_input(wire.dst_port, src_val, &mut local_pool);
                }
            }
        });
    }

    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub(crate) fn execute_parallel_task(
        task: &mut ParallelTask,
        frames: usize,
        context: &ProcessContext,
    ) {
        STATE.with(|state| {
            let _rt_guard = crate::safety::RealTimeGuard::new();
            let mut local_pool = state.pool.borrow_mut();
            local_pool.sync_expansion_policy_from_global();

            // Apply PDC
            let mut delays = task.delays.take();
            if let Some(mut d) = delays {
                if let Some(delay_frames_map) = &task.delay_frames
                    && !delay_frames_map.is_empty()
                {
                    for (idx, val) in task.inputs.iter_mut().enumerate() {
                        if let Some(Some(delay)) = d.get_mut(&idx)
                            && let DataValue::Audio(buf) = val
                        {
                            if let Some(frames_to_delay) = delay_frames_map.get(&idx) {
                                let needed_samples = (*frames_to_delay as usize) * buf.channels();
                                delay.set_delay_crossfaded(needed_samples as f32);
                            }
                            delay.process_block_inplace(buf.as_raw_mut());
                            if buf.silent && buf.as_raw().iter().any(|&s| s != 0.0) {
                                buf.silent = false;
                            }
                        }
                    }
                }
                delays = Some(d);
            }
            task.delays = delays;

            let has_automation =
                !task.automation_to_inject.is_empty() || !task.parameter_automation.is_empty();

            // Motorized Automation: Inject pre-collected buffers
            let mut inputs = core::mem::replace(&mut task.inputs, local_pool.get_data_batch(0));
            for (p_idx, buf) in task.automation_to_inject.drain(..) {
                inputs.set(p_idx, DataValue::Automation(buf), &mut local_pool);
            }

            // Build O(1) param_slices from parallel task's pre-resolved automation
            let mut param_slices = crate::graph::context::EMPTY_PARAM_SLICES;
            for (local_idx, buf) in &task.parameter_automation {
                let idx = *local_idx as usize;
                if idx < param_slices.len() {
                    param_slices[idx] = Some(buf.as_raw());
                }
            }

            // COMPAT: build (idx, &[f32]) list for legacy nodes
            let mut compat_params: [(usize, &[f32]); 32] = [(0, &[]); 32];
            let mut compat_count = 0;
            for (idx, slot) in param_slices.iter().enumerate() {
                if let Some(buf) = slot {
                    compat_params[compat_count] = (idx, buf);
                    compat_count += 1;
                }
            }

            let ctx = ProcessContext {
                budget_start_time: None,
                sample_rate: context.sample_rate,
                transport: context.transport,
                delta_time: context.delta_time,
                channels: context.channels,
                node_id: task.real_node_id,
                precision: context.precision,
                status_queue: context.status_queue,
                ipc_status_queue: context.ipc_status_queue,
                auto_bypass_active: context.auto_bypass_active,
                budget_micros: context.budget_micros,
                hardware_input: context.hardware_input,
                realtime_safety_checks: context.realtime_safety_checks,
                param_slices: &param_slices,
                parameters: &compat_params[..compat_count],
                parameter_registry: context.parameter_registry,
                visualizer_config: context.visualizer_config,
                subsystem_mask: context.subsystem_mask,
                active_take: context.active_take,
            };

            let Some(mut node) = task.node.take() else {
                crate::logging::error!("ParallelTask has no node!");
                return;
            };

            let mut any_input_activity = false;
            for val in inputs.iter() {
                match val {
                    DataValue::Audio(buf) if !buf.is_silent() => {
                        any_input_activity = true;
                        break;
                    }
                    DataValue::Midi(buf) if !buf.as_vec().is_empty() => {
                        any_input_activity = true;
                        break;
                    }
                    _ => {}
                }
            }

            let drain_samples =
                (node.tail_samples() as usize).saturating_add(node.latency_samples() as usize);
            let is_silent = !any_input_activity
                && !has_automation
                && node.active_voices() == 0
                && !node.is_generator();

            // Warm up the pool to avoid allocations in RT context
            local_pool.ensure_warm(WORKER_PREWARM_BUFFERS);

            let subsystem_disabled = !node.subsystem_role().is_enabled_in(context.subsystem_mask);
            let is_bypassed = node.is_bypassed()
                || subsystem_disabled
                || (context.auto_bypass_active && node.can_auto_bypass());
            let target_fade = if is_bypassed { 1.0 } else { 0.0 };
            let current_fade = if subsystem_disabled {
                1.0
            } else {
                task.bypass_fade
            };
            let auto_suspend = is_silent
                && !node.is_generator()
                && node.subsystem_role() == crate::graph::NodeSubsystemRole::PureProcessor
                && task.silent_samples >= drain_samples;

            let outputs = if (current_fade - target_fade).abs() > 0.001 {
                let mut dry_batch = local_pool.get_data_batch(inputs.len());
                for val in inputs.iter() {
                    if let DataValue::Audio(buf) = val {
                        dry_batch.push(DataValue::Audio(buf.clone_with_pool(&mut local_pool)));
                    } else {
                        dry_batch.push(DataValue::None);
                    }
                }

                let mut render_ctx = ctx;
                render_ctx.auto_bypass_active = false;
                render_ctx.budget_start_time = None;
                let _guard = crate::safety::RealTimeGuard::new();
                let mut out = node.process_buffer(inputs, frames, &mut local_pool, &render_ctx);

                let fade_inc = (target_fade - current_fade) / (frames.max(1) as f32);
                for (dry_val, wet_val) in dry_batch.iter().zip(out.0.as_vec_mut()) {
                    if let (DataValue::Audio(dry_buf), DataValue::Audio(wet_buf)) =
                        (dry_val, wet_val)
                    {
                        let channels = wet_buf.channels();
                        if channels == 0 {
                            continue;
                        }
                        let dry_raw = dry_buf.as_raw();
                        let wet_raw = wet_buf.as_raw_mut();
                        let mut fade = current_fade;
                        for i in 0..frames
                            .min(dry_raw.len() / channels)
                            .min(wet_raw.len() / channels)
                        {
                            let f = fade.clamp(0.0, 1.0);
                            for c in 0..channels {
                                let idx = i * channels + c;
                                wet_raw[idx] = wet_raw[idx] * (1.0 - f) + dry_raw[idx] * f;
                            }
                            if (fade - target_fade).abs() > 0.0001 {
                                fade += fade_inc;
                            }
                        }
                    }
                }
                dry_batch.return_to_pool(&mut local_pool);
                task.bypass_fade = target_fade;
                out
            } else if is_bypassed || auto_suspend {
                let mut silent_outputs = local_pool.get_data_batch(task.output_refs.len());
                for (i, out_ref) in task.output_refs.iter().enumerate() {
                    let mut passed = None;
                    if is_bypassed && i < inputs.len() {
                        match (out_ref, &inputs[i]) {
                            (BufferRef::Audio(_), DataValue::Audio(in_buf)) => {
                                passed =
                                    Some(DataValue::Audio(in_buf.clone_with_pool(&mut local_pool)));
                            }
                            (BufferRef::Midi(_), DataValue::Midi(in_buf)) => {
                                passed = Some(DataValue::Midi(
                                    in_buf.clone_midi_with_pool(&mut local_pool),
                                ));
                            }
                            (BufferRef::Control(_), DataValue::Control(c)) => {
                                passed = Some(DataValue::Control(*c));
                            }
                            _ => {}
                        }
                    }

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
                inputs.return_to_pool(&mut local_pool);
                task.silent_samples += frames;
                silent_outputs
            } else {
                let _guard = crate::safety::RealTimeGuard::new();
                let process_start = crate::instant_now();
                let mut out = node.process_buffer(inputs, frames, &mut local_pool, &ctx);
                let duration_us = crate::instant_elapsed_us(process_start);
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

                // Track INPUT silence for auto-suspend (not output)
                if is_silent {
                    task.silent_samples += frames;
                } else {
                    task.silent_samples = 0;
                }

                if let Some(queue) = ctx.status_queue {
                    queue.push(crate::status::StatusUpdate::NodeCpuUsage {
                        node_id: task.real_node_id,
                        duration_us,
                    });
                }
                out
            };
            task.node = Some(node);
            task.outputs = Some(outputs);

            task.parameter_automation.drain(..).for_each(|(_, buf)| {
                buf.recycle(&mut local_pool);
            });

            // Real-time Safety Guard (NaN/Inf)
            if let Some(ref mut outputs) = task.outputs {
                for val in outputs.0.as_vec_mut().iter_mut() {
                    val.sanitize_non_finite_in_batch();
                }
            }

            if task.chain_tail_len > 0 {
                Self::execute_chain_tail_stages(task, frames, context, &mut local_pool);
            }
        });
    }

    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub(crate) fn commit_completed_task_output(&mut self, task: &mut ParallelTask) {
        let head_dense_id = task.node_id;
        let final_dense_id = task.final_dense_id;
        let delays = task.delays.take();
        let silent_samples = task.silent_samples;

        let (outputs, node) = match (task.outputs.take(), task.node.take()) {
            (Some(o), Some(n)) => (o, n),
            (outputs, node) => {
                crate::logging::error!(
                    "ParallelTask (dense_id={head_dense_id}) missing node or outputs! Node present: {}, Outputs present: {}",
                    node.is_some(),
                    outputs.is_some()
                );
                if let Some(n) = node {
                    while head_dense_id >= self.nodes.len() {
                        self.nodes.push(None);
                    }
                    self.nodes[head_dense_id] = Some(n);
                }
                if let Some(mut o) = outputs {
                    o.clear(&mut self.pool);
                }
                if let Some(d) = delays {
                    while head_dense_id >= self.input_delays.len() {
                        self.input_delays.push(None);
                    }
                    self.input_delays[head_dense_id] = Some(d);
                }
                if task.chain_tail_len > 0 {
                    self.restore_chain_tail_from_task(task);
                }
                return;
            }
        };

        let current_track_id = self
            .node_allocations
            .get(final_dense_id)
            .and_then(|o| o.as_ref())
            .and_then(|alloc| alloc.output_track_id);
        let frames = outputs.0.as_vec().first().map_or(0, |v| {
            if let DataValue::Audio(buf) = v {
                buf.frames()
            } else {
                0
            }
        });
        let mut outputs = outputs;
        if let Some(track_id) = current_track_id {
            outputs = self.check_and_inject_frozen_cache(track_id, outputs, frames);
            self.apply_sends(track_id, &outputs, true, frames);
        }

        self.handle_node_outputs(final_dense_id, outputs);

        while head_dense_id >= self.nodes.len() {
            self.nodes.push(None);
        }
        self.nodes[head_dense_id] = Some(node);
        if head_dense_id < self.node_silent_samples.len() {
            self.node_silent_samples[head_dense_id] = silent_samples;
        }
        if head_dense_id < self.node_bypass_fades.len() {
            self.node_bypass_fades[head_dense_id] = task.bypass_fade;
        }
        if let Some(d) = delays {
            while head_dense_id >= self.input_delays.len() {
                self.input_delays.push(None);
            }
            self.input_delays[head_dense_id] = Some(d);
        }
        if task.chain_tail_len > 0 {
            self.restore_chain_tail_from_task(task);
        }
    }

    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub(crate) fn handle_parallel_outputs(&mut self, active_tasks: usize) {
        let mut scratch = core::mem::take(&mut self.tasks_scratch);
        for task in scratch.iter_mut().take(active_tasks) {
            self.commit_completed_task_output(task);
        }
        self.tasks_scratch = scratch;
        self.pool
            .rebalance_excess_to_global(LOCAL_REBALANCE_WATERMARK);
    }

    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub fn process_layer_parallel(
        &mut self,
        layer: &[RenderExecutionUnit],
        frames: usize,
        context: &ProcessContext,
    ) {
        let mut active_tasks = 0;
        let mut active_chains = 0;

        for unit in layer {
            match unit {
                RenderExecutionUnit::Node(dense_id) => {
                    active_tasks = self.prepare_node_for_parallel(*dense_id, frames, active_tasks);
                }
                RenderExecutionUnit::Chain(chain) => {
                    if self.can_parallelize_chain(chain) {
                        active_tasks = self.prepare_chain_for_parallel(chain, frames, active_tasks);
                    } else if active_chains < self.chains_scratch.len() {
                        self.chains_scratch[active_chains].clear();
                        self.chains_scratch[active_chains].extend_from_slice(chain);
                        active_chains += 1;
                    } else {
                        crate::logging::error!(
                            "chains_scratch overflow in process_layer_parallel! active_chains={}, capacity={}",
                            active_chains,
                            self.chains_scratch.len()
                        );
                    }
                }
            }
        }

        let deadline_micros = crate::engine::dag_pool::compute_parallel_deadline_micros(
            self.realtime_safety_checks && context.realtime_safety_checks,
            context.budget_micros,
        );
        let status = self.thread_pool.process_tasks_with_deadline(
            &mut self.tasks_scratch[..active_tasks],
            frames,
            context,
            deadline_micros,
        );

        match status {
            crate::engine::ParallelExecStatus::Completed => {
                self.handle_parallel_outputs(active_tasks);
                for i in 0..active_chains {
                    let chain = core::mem::take(&mut self.chains_scratch[i]);
                    self.execute_chain_sequential(&chain, frames, context);
                    self.chains_scratch[i] = chain;
                }
            }
            crate::engine::ParallelExecStatus::TimedOut { pending_workers } => {
                let mut scratch = core::mem::take(&mut self.tasks_scratch);
                for task in scratch.iter_mut().take(active_tasks) {
                    self.silence_timed_out_task(task, frames, context.channels);
                }
                self.tasks_scratch = scratch;
                for i in 0..active_chains {
                    let chain = core::mem::take(&mut self.chains_scratch[i]);
                    if let Some(&last_dense) = chain.last() {
                        let silent =
                            self.generate_silent_outputs(last_dense, frames, context.channels);
                        self.handle_node_outputs(last_dense, silent);
                    }
                    self.chains_scratch[i] = chain;
                }
                self.pool
                    .rebalance_excess_to_global(LOCAL_REBALANCE_WATERMARK);
                self.record_parallel_timeout(context, pending_workers);
            }
        }
    }

    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub(crate) fn prepare_node_into_task(
        &mut self,
        dense_id: DenseNodeId,
        frames: usize,
        task: &mut ParallelTask,
    ) -> bool {
        let is_in_bounds = dense_id < self.nodes.len();
        let is_some = is_in_bounds && self.nodes[dense_id].is_some();
        let is_faulty = dense_id < self.faulty_nodes.len() && self.faulty_nodes[dense_id];
        let is_active = self
            .active_nodes
            .as_ref()
            .is_none_or(|active| dense_id < active.len() && active[dense_id]);

        if !(is_some && !is_faulty && is_active) {
            return false;
        }

        let mut inputs = self.collect_node_inputs(dense_id);
        self.apply_master_resample_routing(dense_id, frames, &mut inputs);
        self.apply_track_bus_routing(dense_id, frames, &mut inputs);

        let current_track_id = self
            .node_allocations
            .get(dense_id)
            .and_then(|o| o.as_ref())
            .and_then(|alloc| alloc.first_fx_track_id);
        if let Some(track_id) = current_track_id {
            self.apply_sends(track_id, &inputs, false, frames);
        }

        let Some(node) = self.nodes[dense_id].take() else {
            inputs.return_to_pool(&mut self.pool);
            return false;
        };
        let delays = if dense_id < self.input_delays.len() {
            self.input_delays[dense_id].take()
        } else {
            None
        };
        let delay_frames = self
            .input_delay_frames
            .get(dense_id)
            .and_then(|o| o.as_ref());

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

        let node_inputs = NodeProcessingInputs {
            node,
            inputs,
            delays,
            delay_frames,
            automation_ports: self
                .node_automation_ports
                .get(dense_id)
                .and_then(|o| o.as_ref()),
        };

        Self::populate_parallel_task(
            PopulateTaskParams {
                task,
                dense_id,
                node_id: self.dense_to_id[dense_id],
                node_inputs,
                frames,
            },
            &lookup_ctx,
            &self.node_silent_samples,
            &mut self.pool,
        );
        true
    }

    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub(crate) fn prepare_node_for_parallel(
        &mut self,
        dense_id: DenseNodeId,
        frames: usize,
        active_tasks: usize,
    ) -> usize {
        if active_tasks >= self.tasks_scratch.len() {
            crate::logging::error!(
                "tasks_scratch overflow in process_layer_parallel! active_tasks={}, capacity={}",
                active_tasks,
                self.tasks_scratch.len()
            );
            return active_tasks;
        }
        let mut scratch = core::mem::take(&mut self.tasks_scratch);
        let prepared = self.prepare_node_into_task(dense_id, frames, &mut scratch[active_tasks]);
        self.tasks_scratch = scratch;
        if prepared {
            active_tasks + 1
        } else {
            active_tasks
        }
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use alloc::sync::Arc;
    use core::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::{engine::AudioThreadPool, graph::GraphNode};

    #[derive(Debug)]
    struct MockNode {
        processed: Arc<AtomicBool>,
    }

    impl GraphNode for MockNode {
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
            self
        }
        fn is_generator(&self) -> bool {
            true
        }
        fn definition(&self) -> crate::graph::NodeDefinition {
            crate::graph::NodeDefinition::default()
        }
        fn process_buffer(
            &mut self,
            inputs: crate::graph::DataBatch,
            _frames: usize,
            _pool: &mut crate::graph::AudioBufferPool,
            _ctx: &crate::graph::ProcessContext<'_>,
        ) -> crate::graph::DataBatch {
            self.processed.store(true, Ordering::SeqCst);
            inputs
        }
    }

    #[test]
    fn test_audio_thread_pool_creation_shutdown() {
        let pool = AudioThreadPool::new(2);
        drop(pool);
    }

    #[test]
    fn test_audio_thread_pool_process() {
        let pool = AudioThreadPool::new(2);
        let processed1 = Arc::new(AtomicBool::new(false));
        let processed2 = Arc::new(AtomicBool::new(false));

        let node1 = MockNode {
            processed: processed1.clone(),
        };
        let node2 = MockNode {
            processed: processed2.clone(),
        };

        let mut buffer_pool = crate::graph::AudioBufferPool::new();

        let mut tasks = vec![
            {
                let mut t = ParallelTask::new_empty(buffer_pool.get_data_batch(0));
                t.node_id = 0;
                t.final_dense_id = 0;
                t.node = Some(Box::new(node1));
                t
            },
            {
                let mut t = ParallelTask::new_empty(buffer_pool.get_data_batch(0));
                t.node_id = 1;
                t.final_dense_id = 1;
                t.node = Some(Box::new(node2));
                t
            },
        ];

        let context = ProcessContext::default();
        pool.process(&mut tasks, 128, &context);

        assert!(processed1.load(Ordering::SeqCst));
        assert!(processed2.load(Ordering::SeqCst));
    }

    #[test]
    #[cfg(feature = "std")]
    fn test_audio_thread_pool_parallelism() {
        use std::sync::{Arc, Barrier};
        #[derive(Debug)]
        struct BarrierNode {
            barrier: Arc<Barrier>,
        }

        impl GraphNode for BarrierNode {
            fn as_any(&self) -> &dyn core::any::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
                self
            }
            fn is_generator(&self) -> bool {
                true
            }
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
            }
            fn process_buffer(
                &mut self,
                inputs: crate::graph::DataBatch,
                _frames: usize,
                _pool: &mut crate::graph::AudioBufferPool,
                _ctx: &crate::graph::ProcessContext<'_>,
            ) -> crate::graph::DataBatch {
                self.barrier.wait();
                inputs
            }
        }

        let pool = AudioThreadPool::new(2);
        let barrier = Arc::new(Barrier::new(2));

        let mut buffer_pool = crate::graph::AudioBufferPool::new();
        let mut tasks = vec![
            {
                let mut t = ParallelTask::new_empty(buffer_pool.get_data_batch(0));
                t.node_id = 0;
                t.final_dense_id = 0;
                t.node = Some(Box::new(BarrierNode {
                    barrier: barrier.clone(),
                }));
                t
            },
            {
                let mut t = ParallelTask::new_empty(buffer_pool.get_data_batch(0));
                t.node_id = 1;
                t.final_dense_id = 1;
                t.node = Some(Box::new(BarrierNode { barrier }));
                t
            },
        ];

        let context = ProcessContext::default();
        pool.process(&mut tasks, 128, &context);
    }

    #[test]
    #[cfg(feature = "std")]
    fn test_parallel_dispatch_trigger() {
        use std::sync::{Arc, Barrier};
        #[derive(Debug)]
        struct HeavyBarrierNode {
            barrier: Arc<Barrier>,
        }

        impl GraphNode for HeavyBarrierNode {
            fn as_any(&self) -> &dyn core::any::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
                self
            }
            fn is_generator(&self) -> bool {
                true
            }
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
            }
            fn process_buffer(
                &mut self,
                inputs: crate::graph::DataBatch,
                _frames: usize,
                _pool: &mut crate::graph::AudioBufferPool,
                _ctx: &crate::graph::ProcessContext<'_>,
            ) -> crate::graph::DataBatch {
                self.barrier.wait();
                inputs
            }
            fn is_heavy(&self) -> bool {
                true
            }
            fn active_voices(&self) -> u32 {
                1
            }
        }

        let mut state = AudioThreadState::new(2, 44100.0);
        state.parallel_enabled = true;

        let barrier = Arc::new(Barrier::new(2));

        let n1_id = NodeId::new();
        state.nodes.push(Some(Box::new(HeavyBarrierNode {
            barrier: barrier.clone(),
        })));
        state.node_id_to_dense.insert(n1_id, 0);
        state.dense_to_id.push(n1_id);

        let n2_id = NodeId::new();
        state
            .nodes
            .push(Some(Box::new(HeavyBarrierNode { barrier })));
        state.node_id_to_dense.insert(n2_id, 1);
        state.dense_to_id.push(n2_id);

        state.node_allocations.resize(
            2,
            Some(crate::engine::NodeAllocation {
                inputs: vec![],
                outputs: vec![],
                first_fx_track_id: None,
                output_track_id: None,
            }),
        );

        state.topology_execution_order = vec![vec![
            RenderExecutionUnit::Node(0),
            RenderExecutionUnit::Node(1),
        ]];

        state.execute_node_processing(64, 0);
    }

    #[test]
    #[cfg(feature = "std")]
    fn test_global_timing_budget_enforcement() {
        use core::sync::atomic::{AtomicBool, Ordering};
        #[derive(Debug)]
        struct BudgetMockNode {
            budget_exceeded: Arc<AtomicBool>,
        }

        impl GraphNode for BudgetMockNode {
            fn as_any(&self) -> &dyn core::any::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
                self
            }
            fn is_generator(&self) -> bool {
                true
            }
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
            }
            fn process_buffer(
                &mut self,
                inputs: crate::graph::DataBatch,
                _frames: usize,
                _pool: &mut crate::graph::AudioBufferPool,
                ctx: &crate::graph::ProcessContext<'_>,
            ) -> crate::graph::DataBatch {
                if ctx.budget_exceeded() {
                    self.budget_exceeded.store(true, Ordering::SeqCst);
                }
                inputs
            }
        }

        let budget_exceeded = Arc::new(AtomicBool::new(false));

        let node = BudgetMockNode {
            budget_exceeded: budget_exceeded.clone(),
        };

        let mut buffer_pool = crate::graph::AudioBufferPool::new();
        let mut tasks = vec![{
            let mut t = ParallelTask::new_empty(buffer_pool.get_data_batch(0));
            t.node = Some(Box::new(node));
            t
        }];

        let context = ProcessContext {
            auto_bypass_active: true,
            budget_micros: 100,
            ..ProcessContext::default()
        };

        let pool = AudioThreadPool::new(1);
        pool.process(&mut tasks, 128, &context);

        assert!(
            budget_exceeded.load(Ordering::SeqCst),
            "Budget should have been exceeded!"
        );
    }

    #[test]
    #[cfg(feature = "std")]
    fn test_parallel_tail_samples_auto_suspend() {
        use core::sync::atomic::AtomicU32;
        #[derive(Debug)]
        struct TailMockNode {
            process_count: Arc<AtomicU32>,
        }

        impl GraphNode for TailMockNode {
            fn as_any(&self) -> &dyn core::any::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
                self
            }
            fn is_generator(&self) -> bool {
                false
            }
            fn tail_samples(&self) -> u32 {
                128
            }
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
            }
            fn process_buffer(
                &mut self,
                inputs: crate::graph::DataBatch,
                _frames: usize,
                _pool: &mut crate::graph::AudioBufferPool,
                _ctx: &crate::graph::ProcessContext<'_>,
            ) -> crate::graph::DataBatch {
                self.process_count.fetch_add(1, Ordering::SeqCst);
                inputs
            }
        }

        let process_count = Arc::new(AtomicU32::new(0));

        let mut state = AudioThreadState::new(2, 44100.0);
        state.parallel_enabled = true;

        let node_id = NodeId::new();
        let node = TailMockNode {
            process_count: process_count.clone(),
        };
        let def = node.definition();
        state.nodes.push(Some(Box::new(node)));
        state.node_definitions.push(Some(def));
        state.node_id_to_dense.insert(node_id, 0);
        state.dense_to_id.push(node_id);
        state
            .node_definitions
            .push(Some(crate::graph::NodeDefinition::default()));

        state.node_allocations.resize(
            1,
            Some(crate::engine::NodeAllocation {
                inputs: vec![],
                outputs: vec![],
                first_fx_track_id: None,
                output_track_id: None,
            }),
        );

        state.topology_execution_order = vec![vec![RenderExecutionUnit::Node(0)]];
        state.ensure_allocations(64, true);

        // Block 1 (0-64 samples): silent_samples starts at 0. tail_samples = 128.
        // process_buffer SHOULD be called.
        state.execute_node_processing(64, 0);
        assert_eq!(process_count.load(Ordering::SeqCst), 1);
        assert_eq!(state.node_silent_samples[0], 64);

        // Block 2 (64-128 samples): silent_samples = 64 < 128.
        // process_buffer SHOULD be called.
        state.execute_node_processing(64, 64);
        assert_eq!(process_count.load(Ordering::SeqCst), 2);
        assert_eq!(state.node_silent_samples[0], 128);

        // Block 3 (128-192 samples): silent_samples = 128 >= 128.
        // Node is auto-suspended, process_buffer SHOULD NOT be called.
        state.execute_node_processing(64, 128);
        assert_eq!(process_count.load(Ordering::SeqCst), 2);
        assert_eq!(state.node_silent_samples[0], 192);
    }
}
