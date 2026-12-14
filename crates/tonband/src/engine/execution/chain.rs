#[cfg(feature = "jit")]
use crate::graph::GraphNode;
use crate::{
    DataValue, ProcessContext,
    engine::{state::AudioThreadState, types::NodeLookupContext},
    graph::DenseNodeId,
};

/// Threshold above which a bypass-fade transition requires a per-sample wet/dry crossfade block.
const BYPASS_FADE_EPSILON: f32 = 0.001;
#[cfg(feature = "jit")]
const MAX_JIT_CHAIN_LEN: usize = 32;

/// Flags audio buffers whose samples are all at or below the silence threshold as silent.
pub(crate) fn mark_silent_audio_buffers(batch: &mut crate::DataBatch) {
    for val in batch.iter_mut() {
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
}

impl AudioThreadState {
    #[cfg(feature = "jit")]
    fn has_jit_interior_side_effects(&self, dense_id: DenseNodeId) -> bool {
        if Some(dense_id) == self.master_output_node {
            return true;
        }
        let has_auto_ports = self
            .node_automation_ports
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
        let has_port_xfade = self.topology_crossfade_pos < self.topology_crossfade_total_samples
            && self
                .active_port_crossfades
                .iter()
                .any(|xf| xf.target_dense == dense_id);
        has_auto_ports || has_pdc || has_pre_send || has_port_xfade
    }

    #[cfg(feature = "jit")]
    fn prepare_jit_chain_stages(
        &mut self,
        chain: &[DenseNodeId],
        frames: usize,
        context: &ProcessContext,
        stages: &mut [crate::jit::JitStageState; MAX_JIT_CHAIN_LEN],
    ) -> bool {
        for (i, &dense_id) in chain.iter().enumerate() {
            if dense_id >= self.nodes.len() || dense_id >= self.dense_to_id.len() {
                return false;
            }
            let is_faulty = dense_id < self.faulty_nodes.len() && self.faulty_nodes[dense_id];
            let is_active = self
                .active_nodes
                .as_ref()
                .is_none_or(|active| dense_id < active.len() && active[dense_id]);
            if !is_active || is_faulty {
                return false;
            }
            let node_id = self.dense_to_id[dense_id];
            let track_id = self.node_to_track_id.get(&node_id).copied();
            let is_frozen = track_id
                .and_then(|tid| self.track_frozen_states.get(&tid))
                .is_some_and(|&frozen| frozen);
            let has_active_take =
                track_id.is_some_and(|tid| self.track_active_takes.contains_key(&tid));
            if is_frozen || has_active_take {
                return false;
            }
            let alloc = self.node_allocations.get(dense_id).and_then(Option::as_ref);
            let is_last = i + 1 == chain.len();
            if !is_last && alloc.is_some_and(|a| a.output_track_id.is_some()) {
                return false;
            }
            if is_last && alloc.is_some_and(|a| a.outputs.len() > 1) {
                return false;
            }
            if i >= 1 && self.has_jit_interior_side_effects(dense_id) {
                return false;
            }
            let output_kind = crate::jit::JitStageOutputKind::from_buffer_ref(
                alloc.and_then(|a| a.outputs.first()),
            );
            let engine_bypassed = self.is_engine_node_bypassed(dense_id, node_id);
            let current_fade = self.node_bypass_fades.get(dense_id).copied().unwrap_or(0.0);
            let track_silence = dense_id < self.node_silent_samples.len();
            let silent_samples = if track_silence {
                self.node_silent_samples[dense_id]
            } else {
                0
            };
            let auto_bypass_active = self.auto_bypass_active;

            let Some(node) = self.nodes[dense_id].as_mut() else {
                return false;
            };
            let is_bypassed = engine_bypassed
                || node.is_bypassed()
                || !node.subsystem_role().is_enabled_in(context.subsystem_mask)
                || (auto_bypass_active && node.can_auto_bypass());
            if is_bypassed || current_fade > BYPASS_FADE_EPSILON {
                return false;
            }
            let drain_samples =
                (node.tail_samples() as usize).saturating_add(node.latency_samples() as usize);
            let no_active_voices = node.active_voices() == 0;
            let can_auto_suspend = track_silence
                && !node.is_generator()
                && node.subsystem_role() == crate::graph::NodeSubsystemRole::PureProcessor;
            let raw_ptr: *mut dyn GraphNode = &mut **node;
            // clippy::transmute_undefined_repr is allowed here:
            // decomposing a `*mut dyn GraphNode` into its (data, vtable)
            // words is the canonical way to marshal trait objects across
            // the C-ABI JIT boundary. No `#[repr(C)]` type expresses a
            // `dyn Trait` fat-pointer layout, so the transmute is
            // unavoidable; the word order matches the platform ABI and is
            // exercised by the JIT execution tests.
            #[expect(
                clippy::transmute_undefined_repr,
                reason = "dyn-trait fat-pointer split is unavoidable at the JIT ABI boundary; word order matches the platform ABI and is exercised by the JIT execution tests"
            )]
            let (data, vtable): (*mut (), *mut ()) =
                // SAFETY: Transmuting dyn trait object reference into fat pointer components (data, vtable) is safe because the fat pointer layout matches the standard Rust ABI representation.
                unsafe { core::mem::transmute(raw_ptr) };
            stages[i] = crate::jit::JitStageState {
                node: crate::jit::FatPtr { data, vtable },
                silent_samples,
                drain_samples,
                can_auto_suspend: u8::from(can_auto_suspend),
                no_active_voices: u8::from(no_active_voices),
                output_kind,
                track_silence: u8::from(track_silence),
            };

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
            let mut param_slices = crate::graph::context::EMPTY_PARAM_SLICES;
            Self::collect_parameter_slices(
                &lookup_ctx,
                dense_id,
                &mut param_slices,
                &mut self.event_param_bufs,
                &mut self.pool,
                frames,
            );
            for buf in &mut self.event_param_bufs {
                if let Some(b) = buf.take() {
                    self.pool.return_audio_buffer(b);
                }
            }
            if param_slices.iter().any(Option::is_some) {
                return false;
            }
        }
        true
    }

    pub(crate) fn execute_chain_sequential(
        &mut self,
        chain: &[DenseNodeId],
        frames: usize,
        context: &ProcessContext,
    ) {
        #[cfg(feature = "jit")]
        let use_jit = !chain.is_empty()
            && chain.len() <= MAX_JIT_CHAIN_LEN
            && self.jit_chains.contains_key(chain);

        #[cfg(feature = "jit")]
        if use_jit {
            let mut stage_states = [crate::jit::JitStageState::ZERO; MAX_JIT_CHAIN_LEN];
            if self.prepare_jit_chain_stages(chain, frames, context, &mut stage_states) {
                let mut input_batch = self.collect_node_inputs(chain[0]);
                self.apply_master_resample_routing(chain[0], frames, &mut input_batch);
                self.apply_track_bus_routing(chain[0], frames, &mut input_batch);
                self.apply_input_delays(chain[0], &mut input_batch);

                let current_track_id = self
                    .node_allocations
                    .get(chain[0])
                    .and_then(|o| o.as_ref())
                    .and_then(|alloc| alloc.first_fx_track_id);
                if let Some(track_id) = current_track_id {
                    self.apply_sends(track_id, &input_batch, false, frames);
                }

                let mut output_batch = crate::DataBatch::new(alloc::vec::Vec::new());

                if let Some(jit_chain) = self.jit_chains.get(chain) {
                    jit_chain.call_with_states(
                        stage_states.as_mut_ptr(),
                        &raw mut input_batch,
                        frames,
                        &raw mut self.pool,
                        context,
                        &raw mut output_batch,
                    );

                    for (i, &dense_id) in chain.iter().enumerate() {
                        if dense_id < self.node_silent_samples.len() {
                            self.node_silent_samples[dense_id] = stage_states[i].silent_samples;
                        }
                        if dense_id < self.node_bypass_fades.len() {
                            self.node_bypass_fades[dense_id] = 0.0;
                        }
                        let node_id = self.dense_to_id[dense_id];
                        self.mark_node_bypass_rendered(dense_id, node_id);
                    }

                    let last_dense_id = chain[chain.len() - 1];
                    let current_track_id = self
                        .node_allocations
                        .get(last_dense_id)
                        .and_then(|o| o.as_ref())
                        .and_then(|alloc| alloc.output_track_id);
                    let mut output_batch = output_batch;
                    if let Some(track_id) = current_track_id {
                        output_batch =
                            self.check_and_inject_frozen_cache(track_id, output_batch, frames);
                        self.apply_sends(track_id, &output_batch, true, frames);
                    }
                    self.handle_node_outputs(last_dense_id, output_batch);

                    core::mem::forget(input_batch);
                    return;
                }
                input_batch.return_to_pool(&mut self.pool);
            }
        }

        for (i, &dense_id) in chain.iter().enumerate() {
            let is_in_bounds = dense_id < self.nodes.len();
            let is_some = is_in_bounds && self.nodes[dense_id].is_some();
            let is_faulty = dense_id < self.faulty_nodes.len() && self.faulty_nodes[dense_id];
            let is_active = self
                .active_nodes
                .as_ref()
                .is_none_or(|active| dense_id < active.len() && active[dense_id]);

            if !is_some || is_faulty || !is_active {
                continue;
            }
            let mut input_batch = self.collect_node_inputs(dense_id);
            self.apply_master_resample_routing(dense_id, frames, &mut input_batch);
            self.apply_track_bus_routing(dense_id, frames, &mut input_batch);
            self.apply_input_delays(dense_id, &mut input_batch);

            if i == 0 {
                let current_track_id = self
                    .node_allocations
                    .get(dense_id)
                    .and_then(|o| o.as_ref())
                    .and_then(|alloc| alloc.first_fx_track_id);
                if let Some(track_id) = current_track_id {
                    self.apply_sends(track_id, &input_batch, false, frames);
                }
            }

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

            let mut param_slices = crate::graph::context::EMPTY_PARAM_SLICES;
            Self::collect_parameter_slices(
                &lookup_ctx,
                dense_id,
                &mut param_slices,
                &mut self.event_param_bufs,
                &mut self.pool,
                frames,
            );

            let mut compat_params: [(usize, &[f32]); 32] = [(0, &[]); 32];
            let mut compat_count = 0;
            for (idx, slot) in param_slices.iter().enumerate() {
                if let Some(buf) = slot {
                    compat_params[compat_count] = (idx, buf);
                    compat_count += 1;
                }
            }

            let mut ctx = *context;
            ctx.param_slices = &param_slices;
            ctx.parameters = &compat_params[..compat_count];
            let track_id = self
                .node_to_track_id
                .get(&self.dense_to_id[dense_id])
                .copied();
            if let Some(tid) = track_id {
                ctx.active_take = self.track_active_takes.get(&tid).copied();
            } else {
                ctx.active_take = None;
            }

            let any_input_activity = Self::has_input_activity(&input_batch);

            let node_id = self.dense_to_id[dense_id];
            let engine_bypassed = self.is_engine_node_bypassed(dense_id, node_id);
            let current_fade_stored = match self.node_bypass_fades.get(dense_id) {
                Some(&fade) => fade,
                None => 0.0,
            };
            let silent_elapsed = match self.node_silent_samples.get(dense_id) {
                Some(&samples) => samples,
                None => 0,
            };
            let auto_bypass_active = self.auto_bypass_active;

            let Some(node) = self.nodes[dense_id].as_mut() else {
                continue;
            };

            let drain_samples =
                (node.tail_samples() as usize).saturating_add(node.latency_samples() as usize);
            let has_automation = compat_count > 0;
            let is_silent = !any_input_activity && !has_automation && node.active_voices() == 0;

            let is_frozen = track_id.is_some_and(|tid| {
                self.track_frozen_states
                    .get(&tid)
                    .is_some_and(|&frozen| frozen)
            });

            let subsystem_disabled = !node.subsystem_role().is_enabled_in(context.subsystem_mask);
            let is_bypassed = engine_bypassed
                || node.is_bypassed()
                || subsystem_disabled
                || (auto_bypass_active && node.can_auto_bypass());
            let target_fade = if is_bypassed { 1.0 } else { 0.0 };
            let current_fade = if subsystem_disabled {
                1.0
            } else {
                current_fade_stored
            };
            let is_fading =
                !subsystem_disabled && (current_fade - target_fade).abs() > BYPASS_FADE_EPSILON;
            let auto_suspend = is_frozen
                || (is_silent
                    && !node.is_generator()
                    && node.subsystem_role() == crate::graph::NodeSubsystemRole::PureProcessor
                    && dense_id < self.node_silent_samples.len()
                    && silent_elapsed >= drain_samples);

            let outputs = if is_fading && !auto_suspend {
                let out = super::node::crossfade_bypass_processing(
                    node,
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
                let bypassed_out =
                    self.build_bypass_output_batch(dense_id, input_batch, frames, context.channels);
                if dense_id < self.node_silent_samples.len() {
                    self.node_silent_samples[dense_id] += frames;
                }
                bypassed_out
            } else if auto_suspend {
                input_batch.return_to_pool(&mut self.pool);
                if dense_id < self.node_silent_samples.len() {
                    self.node_silent_samples[dense_id] += frames;
                }
                self.generate_silent_outputs(dense_id, frames, context.channels)
            } else {
                #[cfg(feature = "std")]
                let _guard = crate::safety::RealTimeGuard::new();
                let mut out = node.process_buffer(input_batch, frames, &mut self.pool, &ctx);
                mark_silent_audio_buffers(&mut out);

                let any_output_activity = Self::has_input_activity(&out);

                if dense_id < self.node_silent_samples.len() {
                    if !is_silent || any_output_activity {
                        self.node_silent_samples[dense_id] = 0;
                    } else {
                        self.node_silent_samples[dense_id] += frames;
                    }
                }
                out
            };
            if dense_id < self.node_bypass_fades.len() {
                self.node_bypass_fades[dense_id] = target_fade;
            }
            self.mark_node_bypass_rendered(dense_id, node_id);
            let current_track_id = self
                .node_allocations
                .get(dense_id)
                .and_then(|o| o.as_ref())
                .and_then(|alloc| alloc.output_track_id);
            let mut outputs = outputs;
            if let Some(track_id) = current_track_id {
                outputs = self.check_and_inject_frozen_cache(track_id, outputs, frames);
                self.apply_sends(track_id, &outputs, true, frames);
            }
            self.handle_node_outputs(dense_id, outputs);
            for buf in &mut self.event_param_bufs {
                if let Some(b) = buf.take() {
                    self.pool.return_audio_buffer(b);
                }
            }
        }
    }
}
