pub use crate::track::{
    TrackAudibilityResult, TrackAudibilitySpec, TrackAudibilitySummary,
    compute_effective_track_audibility, compute_effective_track_audibility_with_transitions,
    compute_track_audibility_for_engine, compute_track_audibility_for_engine_with_transitions,
    newly_muted_track_ids,
};
use crate::{
    engine::{AudioThreadState, BufferRef, NodeAllocation},
    graph::{DataBatch, DataValue, DenseNodeId, GraphNode, NodeDefinition, NodeId},
};

/// Parameter name candidates for channel fader mute flags (resolved once off-RT).
const FADER_MUTE_PARAM_NAMES: [&str; 2] = ["mute", "muted"];
/// Parameter name candidates for channel fader linear gain (resolved once off-RT).
const FADER_GAIN_PARAM_NAMES: [&str; 3] = ["gain", "volume", "level"];
/// Threshold at or above which a fader mute parameter is considered muted.
const FADER_MUTE_ACTIVE_THRESHOLD: f32 = 0.5;
/// Minimum non-zero fader scale for fallback pre-fader compensation when no tap exists.
const PRE_FADER_COMPENSATION_EPSILON: f32 = 1.0e-6;
/// Stereo channel count used for newly allocated bus input buffers.
const DEFAULT_BUS_STEREO_CHANNELS: usize = 2;
/// Cue monitor stereo output channel indices (`Outputs 3/4`).
const CUE_LEFT_CHANNEL: usize = 2;
const CUE_RIGHT_CHANNEL: usize = 3;
/// Surround and direct CV base channel offset (`Outputs 5..20`).
const EXTENDED_BUS_BASE_CHANNEL: usize = 4;
const DIRECT_CV_INDEX_MASK: usize = 15;
const SURROUND_5_1_CHANNELS: usize = 6;
const SURROUND_7_1_CHANNELS: usize = 8;

/// Pre-resolved node-local parameter indices for a channel fader node (computed off-RT).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FaderParamIndices {
    /// Parameter index for linear gain/volume/level (`GraphNode::get_parameter_fast`).
    pub gain_param_idx: Option<u32>,
    /// Parameter index for mute/muted (`GraphNode::get_parameter_fast`).
    pub mute_param_idx: Option<u32>,
}

/// Resolves fader gain and mute parameter indices once off-RT so hot-path reads avoid strings.
#[must_use]
pub fn resolve_fader_param_indices(node: &dyn GraphNode) -> FaderParamIndices {
    let params = node.parameters();
    let mute_param_idx = FADER_MUTE_PARAM_NAMES.iter().find_map(|candidate| {
        params
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(candidate))
            .map(|idx| idx as u32)
    });
    let gain_param_idx = FADER_GAIN_PARAM_NAMES.iter().find_map(|candidate| {
        params
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(candidate))
            .map(|idx| idx as u32)
    });
    FaderParamIndices {
        gain_param_idx,
        mute_param_idx,
    }
}

/// Mixes `src` into `dst` scaled by `amount`, honoring `f64_mixing` when enabled.
fn mix_audio_buffer(
    dst: &mut crate::graph::AudioBuffer,
    src: &crate::graph::AudioBuffer,
    amount: f32,
) {
    #[cfg(feature = "f64_mixing")]
    if let Err(err) = dst.mix_from_f64(src, amount) {
        crate::logging::error!("mix_from_f64 failed: {err:?}");
    }
    #[cfg(not(feature = "f64_mixing"))]
    if let Err(err) = dst.mix_from(src, amount) {
        crate::logging::error!("mix_from failed: {err:?}");
    }
}

/// Mixes `src_buf` into `input_batch`'s target audio input port with unity gain.
fn mix_source_into_input_batch(
    pool: &mut crate::graph::AudioBufferPool,
    node_def: Option<&NodeDefinition>,
    frames: usize,
    src_buf: &crate::graph::AudioBuffer,
    resolve_audio_port: bool,
    input_batch: &mut DataBatch,
) {
    if input_batch.0.data.is_none() || input_batch.0.as_vec().is_empty() {
        if input_batch.0.data.is_none() {
            *input_batch = pool.get_data_batch(1);
        }
        let mut new_buf = pool.get_audio_buffer_zeroed(frames, DEFAULT_BUS_STEREO_CHANNELS);
        mix_audio_buffer(&mut new_buf, src_buf, 1.0);
        input_batch.0.as_vec_mut().push(DataValue::Audio(new_buf));
        return;
    }

    let in_port_idx = if resolve_audio_port
        && let Some(def) = node_def
        && let Some(idx) = def
            .inputs
            .iter()
            .position(|p| p.data_types.contains(&crate::graph::DataType::Audio))
    {
        idx
    } else {
        0
    };
    if let Some(in_val) = input_batch.0.as_vec_mut().get_mut(in_port_idx) {
        match in_val {
            DataValue::Audio(in_buf) => mix_audio_buffer(in_buf, src_buf, 1.0),
            DataValue::None => {
                let mut new_buf = pool.get_audio_buffer_zeroed(frames, DEFAULT_BUS_STEREO_CHANNELS);
                mix_audio_buffer(&mut new_buf, src_buf, 1.0);
                *in_val = DataValue::Audio(new_buf);
            }
            // Non-audio DataValue variants (Midi, Control, etc.) are untouched by audio bus mixing.
            _ => {}
        }
    }
}

/// Swaps a 1-block (`Z^-1`) feedback delay buffer for `key`, returning the previous block's buffer.
#[must_use]
fn swap_track_feedback_buffer(
    feedback_map: &mut hashbrown::HashMap<(usize, usize), DataValue>,
    pool: &mut crate::graph::AudioBufferPool,
    key: (usize, usize),
    src_buf: &crate::graph::AudioBuffer,
    frames: usize,
) -> crate::graph::AudioBuffer {
    let old_buf = if let Some(DataValue::Audio(old)) = feedback_map.remove(&key) {
        old
    } else {
        pool.get_audio_buffer_zeroed(frames, src_buf.channels())
    };
    let mut new_feedback = pool.get_audio_buffer_zeroed(frames, src_buf.channels());
    mix_audio_buffer(&mut new_feedback, src_buf, 1.0);
    feedback_map.insert(key, DataValue::Audio(new_feedback));
    old_buf
}

/// Mixes `src_buf` scaled by `amount` into `buffers[dst_idx]`, allocating from `pool` if empty.
fn mix_audio_into_slot(
    buffers: &mut [Option<DataValue>],
    pool: &mut crate::graph::AudioBufferPool,
    dst_idx: usize,
    src_buf: &crate::graph::AudioBuffer,
    amount: f32,
    frames: usize,
) {
    if let Some(Some(DataValue::Audio(dst_buf))) = buffers.get_mut(dst_idx) {
        mix_audio_buffer(dst_buf, src_buf, amount);
    } else if dst_idx < buffers.len() {
        let mut new_buf = pool.get_audio_buffer_zeroed(frames, src_buf.channels());
        mix_audio_buffer(&mut new_buf, src_buf, amount);
        buffers[dst_idx] = Some(DataValue::Audio(new_buf));
    }
}

/// Mixes `buffers[src_idx]` into `buffers[dst_idx]` scaled by `amount` with zero clones/allocs.
fn mix_buffer_slot_into_slot(
    buffers: &mut [Option<DataValue>],
    pool: &mut crate::graph::AudioBufferPool,
    src_idx: usize,
    dst_idx: usize,
    amount: f32,
    frames: usize,
) {
    if src_idx == dst_idx || src_idx >= buffers.len() || dst_idx >= buffers.len() {
        return;
    }
    if matches!(buffers[dst_idx], Some(DataValue::Audio(_))) {
        if src_idx < dst_idx {
            let (left, right) = buffers.split_at_mut(dst_idx);
            if let (Some(DataValue::Audio(src_buf)), Some(DataValue::Audio(dst_buf))) =
                (left[src_idx].as_ref(), right[0].as_mut())
            {
                mix_audio_buffer(dst_buf, src_buf, amount);
            }
        } else {
            let (left, right) = buffers.split_at_mut(src_idx);
            if let (Some(DataValue::Audio(dst_buf)), Some(DataValue::Audio(src_buf))) =
                (left[dst_idx].as_mut(), right[0].as_ref())
            {
                mix_audio_buffer(dst_buf, src_buf, amount);
            }
        }
    } else if let Some(DataValue::Audio(src_buf)) = buffers[src_idx].as_ref() {
        let mut new_buf = pool.get_audio_buffer_zeroed(frames, src_buf.channels());
        mix_audio_buffer(&mut new_buf, src_buf, amount);
        buffers[dst_idx] = Some(DataValue::Audio(new_buf));
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ResolvedSendRouting {
    pub target_node: NodeId,
    pub target_port_idx: usize,
    pub amount: f32,
    pub post_fx: bool,
    pub post_fader: bool,
    pub gain_node_id: Option<NodeId>,
}

impl AudioThreadState {
    /// Resolves and caches a node's fader parameter indices off-RT for zero-string RT scale reads.
    pub(crate) fn cache_fader_param_indices_for_dense(&mut self, dense_id: DenseNodeId) {
        let Some(Some(node)) = self.nodes.get(dense_id) else {
            return;
        };
        let indices = resolve_fader_param_indices(node.as_ref());
        if dense_id >= self.node_fader_param_indices.len() {
            self.node_fader_param_indices.resize(dense_id + 1, None);
        }
        self.node_fader_param_indices[dense_id] = Some(indices);
    }

    pub(crate) fn apply_vca_scaling(&self, track_id: usize, result_batch: &mut DataBatch) {
        if let Some(vca_group_id) = self.track_vca_groups.get(&track_id)
            && let Some(vca_group) = self.vca_groups.get(vca_group_id)
        {
            let scale = if vca_group.mute {
                0.0
            } else {
                vca_group.volume
            };

            for val in result_batch.0.as_vec_mut().iter_mut() {
                if let DataValue::Audio(buf) = val {
                    for sample in buf.as_raw_mut() {
                        *sample *= scale;
                    }
                }
            }
        }
    }

    pub(crate) fn apply_track_bus_routing(
        &mut self,
        dense_id: DenseNodeId,
        frames: usize,
        input_batch: &mut DataBatch,
    ) {
        let target_track_id = self
            .node_allocations
            .get(dense_id)
            .and_then(|o| o.as_ref())
            .and_then(|alloc| alloc.first_fx_track_id);

        if let Some(track_id) = target_track_id
            && let Some(routing) = self.track_input_routings.get(&track_id)
        {
            match routing {
                crate::track::TrackInputRouting::TrackBus(source_track_id) => {
                    let source_track_id = *source_track_id;
                    let is_feedback = self
                        .active_routing_back_edges
                        .contains(&(source_track_id, track_id));

                    if let Some(&output_node) = self.track_output_nodes.get(&source_track_id)
                        && let Some(output_dense_id) = self.resolve_dense_id(output_node)
                        && let Some(alloc) = self
                            .node_allocations
                            .get(output_dense_id)
                            .and_then(|o: &Option<NodeAllocation>| o.as_ref())
                    {
                        for out_ref in &alloc.outputs {
                            if let BufferRef::Audio(idx) = out_ref {
                                if let Some(Some(DataValue::Audio(out_buf))) =
                                    self.buffers.get(*idx)
                                {
                                    if is_feedback {
                                        let old_buf = swap_track_feedback_buffer(
                                            &mut self.track_feedback_buffers,
                                            &mut self.pool,
                                            (source_track_id, track_id),
                                            out_buf,
                                            frames,
                                        );
                                        mix_source_into_input_batch(
                                            &mut self.pool,
                                            None,
                                            frames,
                                            &old_buf,
                                            false,
                                            input_batch,
                                        );
                                        self.pool.return_audio_buffer(old_buf);
                                    } else {
                                        mix_source_into_input_batch(
                                            &mut self.pool,
                                            None,
                                            frames,
                                            out_buf,
                                            false,
                                            input_batch,
                                        );
                                    }
                                }
                                break;
                            }
                        }
                    }
                }
                crate::track::TrackInputRouting::MidiTrackBus(source_track_id) => {
                    if let Some(&output_node) = self.track_output_nodes.get(source_track_id)
                        && let Some(output_dense_id) = self.resolve_dense_id(output_node)
                        && let Some(alloc) = self
                            .node_allocations
                            .get(output_dense_id)
                            .and_then(|o| o.as_ref())
                    {
                        for out_ref in &alloc.outputs {
                            if let BufferRef::Midi(idx) = out_ref {
                                if let Some(Some(DataValue::Midi(out_buf))) =
                                    self.midi_buffers.get(*idx)
                                {
                                    let events = out_buf.as_vec();
                                    if input_batch.0.data.is_none()
                                        || input_batch.0.as_vec().is_empty()
                                    {
                                        if input_batch.0.data.is_none() {
                                            *input_batch = self.pool.get_data_batch(1);
                                        }
                                        let mut new_buf = self.pool.get_midi_buffer();
                                        new_buf.as_vec_mut().extend_from_slice(events);
                                        input_batch.0.as_vec_mut().push(DataValue::Midi(new_buf));
                                    } else if let Some(in_val) =
                                        input_batch.0.as_vec_mut().get_mut(0)
                                    {
                                        match in_val {
                                            DataValue::Midi(in_buf) => {
                                                in_buf.as_vec_mut().extend_from_slice(events);
                                            }
                                            DataValue::None => {
                                                let mut new_buf = self.pool.get_midi_buffer();
                                                new_buf.as_vec_mut().extend_from_slice(events);
                                                *in_val = DataValue::Midi(new_buf);
                                            }
                                            _ => {}
                                        }
                                    }
                                }
                                break;
                            }
                        }
                    }
                }
                crate::track::TrackInputRouting::NodeOutput(source_node, port_idx) => {
                    if let Some(source_dense_id) = self.resolve_dense_id(*source_node)
                        && let Some(alloc) = self
                            .node_allocations
                            .get(source_dense_id)
                            .and_then(|o| o.as_ref())
                        && let Some(BufferRef::Audio(idx)) = alloc.outputs.get(*port_idx)
                        && let Some(Some(DataValue::Audio(out_buf))) = self.buffers.get(*idx)
                    {
                        let node_def = self.node_definitions.get(dense_id).and_then(Option::as_ref);
                        mix_source_into_input_batch(
                            &mut self.pool,
                            node_def,
                            frames,
                            out_buf,
                            true,
                            input_batch,
                        );
                    }
                }
                crate::track::TrackInputRouting::ResampleBus => {
                    if let Some(ref resample_buf) = self.master_resample_buffer {
                        let node_def = self.node_definitions.get(dense_id).and_then(Option::as_ref);
                        mix_source_into_input_batch(
                            &mut self.pool,
                            node_def,
                            frames,
                            resample_buf,
                            true,
                            input_batch,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    /// Reads the linear gain scale of a channel fader node (`0.0` if muted) using pre-resolved
    /// parameter indices (`0` string probing on the real-time audio thread).
    #[must_use]
    fn compute_fader_node_scale(&self, fader_node_id: NodeId) -> f32 {
        let Some(&fader_dense_id) = self.node_id_to_dense.get(&fader_node_id) else {
            return 1.0;
        };
        let Some(Some(node)) = self.nodes.get(fader_dense_id) else {
            return 1.0;
        };
        let Some(indices) = self
            .node_fader_param_indices
            .get(fader_dense_id)
            .and_then(|o| *o)
        else {
            return 1.0;
        };
        if let Some(mute_idx) = indices.mute_param_idx
            && node
                .get_parameter_fast(mute_idx)
                .is_some_and(|m| m >= FADER_MUTE_ACTIVE_THRESHOLD)
        {
            return 0.0;
        }
        indices
            .gain_param_idx
            .and_then(|gain_idx| node.get_parameter_fast(gain_idx))
            .unwrap_or(1.0)
    }

    /// Resolves the audio buffer index of a track's pre-fader tap (explicit `track_pre_fader_nodes`
    /// entry first, falling back to the fader node's preserved audio input buffer).
    #[must_use]
    pub(crate) fn resolve_pre_fader_audio_buf_idx(
        &self,
        track_id: usize,
        fader_node: Option<NodeId>,
    ) -> Option<usize> {
        if let Some(&pre_node_id) = self.track_pre_fader_nodes.get(&track_id)
            && let Some(&pre_dense) = self.node_id_to_dense.get(&pre_node_id)
            && let Some(Some(alloc)) = self.node_allocations.get(pre_dense)
        {
            for out_ref in &alloc.outputs {
                if let BufferRef::Audio(idx) = *out_ref
                    && matches!(self.buffers.get(idx), Some(Some(DataValue::Audio(_))))
                {
                    return Some(idx);
                }
            }
        }
        if let Some(fader_id) = fader_node
            && let Some(&fader_dense) = self.node_id_to_dense.get(&fader_id)
            && let Some(Some(alloc)) = self.node_allocations.get(fader_dense)
        {
            for in_ref in &alloc.inputs {
                if let BufferRef::Audio(idx) = *in_ref
                    && matches!(self.buffers.get(idx), Some(Some(DataValue::Audio(_))))
                {
                    return Some(idx);
                }
            }
        }
        None
    }

    /// Returns `true` when at least one track output node distinct from `master_id`
    /// routes into [`crate::track::TrackOutputRouting::MasterBus`].
    #[must_use]
    fn has_master_bus_routed_tracks(&self, master_id: Option<NodeId>) -> bool {
        self.track_output_nodes
            .iter()
            .any(|(track_id, &output_node)| {
                Some(output_node) != master_id
                    && matches!(
                        self.track_output_routings.get(track_id),
                        None | Some(crate::track::TrackOutputRouting::MasterBus)
                    )
            })
    }

    pub(crate) fn apply_master_resample_routing(
        &mut self,
        dense_id: DenseNodeId,
        frames: usize,
        input_batch: &mut DataBatch,
    ) {
        if Some(dense_id) != self.master_output_node {
            return;
        }
        // Source/generator nodes tapped directly via `SetMasterOutput(Some(gen_id))` are never
        // `MasterBus` summing sinks; their `Audio` inputs (e.g. `DrumMachineNode::INPUT_GAIN`,
        // `SynthNode::INPUT_FREQ`) are CV/modulation ports that must retain `DataValue::None`.
        if self
            .nodes
            .get(dense_id)
            .and_then(Option::as_ref)
            .is_some_and(|n| n.is_generator())
        {
            return;
        }

        let node_id_opt = self.dense_to_id.get(dense_id).copied();
        if let Some(node_id) = node_id_opt {
            let is_send_target = self
                .track_sends
                .values()
                .flatten()
                .any(|s| s.target_node == node_id);
            let has_explicit_track_input = self
                .node_to_track_id
                .get(&node_id)
                .and_then(|tid| self.track_input_routings.get(tid))
                .is_some_and(|r| !matches!(r, crate::track::TrackInputRouting::ResampleBus));
            if is_send_target || has_explicit_track_input {
                return;
            }
        }

        if !self.has_master_bus_routed_tracks(node_id_opt) {
            return;
        }

        if let Some(ref resample_buf) = self.master_resample_buffer {
            let node_def = self.node_definitions.get(dense_id).and_then(Option::as_ref);
            mix_source_into_input_batch(
                &mut self.pool,
                node_def,
                frames,
                resample_buf,
                true,
                input_batch,
            );
        }
    }

    pub(crate) fn apply_sends(
        &mut self,
        track_id: usize,
        signal: &DataBatch,
        post_fx: bool,
        frames: usize,
    ) {
        self.scratch_sends.clear();
        if let Some(s) = self.track_sends.get(&track_id) {
            self.scratch_sends.extend_from_slice(s);
        }

        for send_idx in 0..self.scratch_sends.len() {
            let send = self.scratch_sends[send_idx];
            if send.post_fx != post_fx {
                continue;
            }

            let Some(&target_dense_id) = self.node_id_to_dense.get(&send.target_node) else {
                continue;
            };
            let Some(Some(alloc)) = self.node_allocations.get(target_dense_id) else {
                continue;
            };
            let Some(&BufferRef::Audio(buf_idx)) = alloc.inputs.get(send.target_port_idx) else {
                continue;
            };

            let target_track_id = self.node_to_track_id.get(&send.target_node).copied();
            let is_feedback = target_track_id
                .is_some_and(|tgt| self.active_routing_back_edges.contains(&(track_id, tgt)));

            let mut amount = send.amount;
            let current_stage_node = if post_fx {
                self.track_output_nodes.get(&track_id).copied()
            } else {
                self.track_first_fx_nodes.get(&track_id).copied()
            };
            let fader_node = send
                .gain_node_id
                .or_else(|| self.track_output_nodes.get(&track_id).copied());

            // Pre-fader post-FX sends tap the preserved pre-fader buffer directly so they keep
            // receiving full signal even when the channel fader is at 0.0 (-inf dB) or muted.
            let pre_fader_tap_idx = if !send.post_fader && post_fx {
                self.resolve_pre_fader_audio_buf_idx(track_id, fader_node)
            } else {
                None
            };

            if let Some(tap_idx) = pre_fader_tap_idx {
                if is_feedback
                    && let Some(tgt) = target_track_id
                    && let Some(Some(DataValue::Audio(tap_buf))) = self.buffers.get(tap_idx)
                {
                    let old_buf = swap_track_feedback_buffer(
                        &mut self.track_feedback_buffers,
                        &mut self.pool,
                        (track_id, tgt),
                        tap_buf,
                        frames,
                    );
                    mix_audio_into_slot(
                        &mut self.buffers,
                        &mut self.pool,
                        buf_idx,
                        &old_buf,
                        amount,
                        frames,
                    );
                    self.pool.return_audio_buffer(old_buf);
                } else {
                    mix_buffer_slot_into_slot(
                        &mut self.buffers,
                        &mut self.pool,
                        tap_idx,
                        buf_idx,
                        amount,
                        frames,
                    );
                }
                continue;
            }

            let Some(DataValue::Audio(src_buf)) = signal.0.as_vec().first() else {
                continue;
            };

            if send.post_fader {
                if let Some(fader_id) = fader_node
                    && Some(fader_id) != current_stage_node
                {
                    amount *= self.compute_fader_node_scale(fader_id);
                }
                if let Some(vca_group_id) = self.track_vca_groups.get(&track_id)
                    && let Some(vca_group) = self.vca_groups.get(vca_group_id)
                {
                    amount *= if vca_group.mute {
                        0.0
                    } else {
                        vca_group.volume
                    };
                }
            } else if post_fx
                && let Some(fader_id) = fader_node
                && Some(fader_id) == current_stage_node
            {
                let fader_scale = self.compute_fader_node_scale(fader_id);
                if fader_scale.abs() > PRE_FADER_COMPENSATION_EPSILON {
                    amount /= fader_scale;
                } else {
                    crate::logging::debug!(
                        "Pre-fader send on track {track_id} has no pre-fader tap while fader scale is near zero"
                    );
                }
            }

            if is_feedback && let Some(tgt) = target_track_id {
                let old_buf = swap_track_feedback_buffer(
                    &mut self.track_feedback_buffers,
                    &mut self.pool,
                    (track_id, tgt),
                    src_buf,
                    frames,
                );
                mix_audio_into_slot(
                    &mut self.buffers,
                    &mut self.pool,
                    buf_idx,
                    &old_buf,
                    amount,
                    frames,
                );
                self.pool.return_audio_buffer(old_buf);
            } else {
                mix_audio_into_slot(
                    &mut self.buffers,
                    &mut self.pool,
                    buf_idx,
                    src_buf,
                    amount,
                    frames,
                );
            }
        }
    }
}

/// Total number of hardware output channels supported by the multi-channel matrix
/// (`Master 1/2`, `Cue 3/4`, and `Stems 5..20`).
pub const HARDWARE_OUTPUT_CHANNELS: usize = 20;

/// Hardware output bus destination for a track or stem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum OutputBusTarget {
    /// Main Master Stereo bus (`Outputs 1/2`, channel indices `0, 1`).
    MasterStereo,
    /// Dedicated Cue / Headphone Monitor Stereo bus (`Outputs 3/4`, channel indices `2, 3`).
    CueMonitorStereo,
    /// Dedicated Hardware Stereo Stem Pair `0..8` (`Outputs 5/6 .. 19/20`, channel indices `4 + pair*2 .. 6 + pair*2`).
    HardwareStemPair(u8),
    /// 5.1 Surround Bed (`Outputs 5..10`, channel indices `4..10`: `L, R, C, LFE, Ls, Rs`).
    SurroundBed5_1,
    /// 7.1 Surround Bed (`Outputs 5..12`, channel indices `4..12`: `L, R, C, LFE, Ls, Rs, Lrs, Rrs`).
    SurroundBed7_1,
    /// Direct DC-coupled modular CV output channel (`0..16` mapped onto channels `4..20`).
    DirectCvOut(u8),
}

impl OutputBusTarget {
    /// Returns the primary `(left_ch, right_ch)` hardware channel indices (`0..20`) for stereo targets.
    #[inline]
    #[must_use]
    pub const fn stereo_channel_pair(self) -> (usize, usize) {
        match self {
            Self::MasterStereo => (0, 1),
            Self::CueMonitorStereo => (2, 3),
            Self::HardwareStemPair(pair) => {
                let p = (pair as usize) & 7;
                (4 + p * 2, 5 + p * 2)
            }
            Self::SurroundBed5_1 | Self::SurroundBed7_1 => (4, 5),
            Self::DirectCvOut(cv) => {
                let ch = 4 + ((cv as usize) & 15);
                (ch, ch)
            }
        }
    }
}

/// Per-track hardware output routing configuration in `MultiChannelOutputMatrix`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TrackHardwareRoute {
    /// Source track identifier.
    pub track_id: usize,
    /// Primary post-fader output bus target.
    pub target: OutputBusTarget,
    /// Linear post-fader gain (`0.0 .. 2.0`).
    pub fader_gain: f32,
    /// Whether the track's post-fader output is muted.
    pub muted: bool,
    /// Whether pre-fader Cue Solo is active (routes pre-fader signal to `Outputs 3/4`).
    pub cue_solo: bool,
    /// Pre-fader Cue monitor linear gain (`0.0 .. 2.0`).
    pub cue_gain: f32,
}

/// 20-Channel Hardware Output Routing Matrix (`Master 1/2`, `Cue 3/4`, `Stems 5..20`).
#[derive(Debug, Clone, Default)]
pub struct MultiChannelOutputMatrix {
    pub routes: alloc::vec::Vec<TrackHardwareRoute>,
}

impl MultiChannelOutputMatrix {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            routes: alloc::vec::Vec::new(),
        }
    }

    /// Adds or updates a track's hardware output route.
    pub fn set_track_route(&mut self, route: TrackHardwareRoute) {
        if let Some(existing) = self
            .routes
            .iter_mut()
            .find(|r| r.track_id == route.track_id)
        {
            *existing = route;
        } else {
            self.routes.push(route);
        }
    }

    /// Routes a single stereo frame `(pre_fader_l, pre_fader_r)` from `track_id` into
    /// a 20-channel hardware output frame `hw_frame`.
    #[inline]
    pub fn route_track_frame(
        &self,
        track_id: usize,
        pre_fader_l: f32,
        pre_fader_r: f32,
        hw_frame: &mut [f32; HARDWARE_OUTPUT_CHANNELS],
    ) {
        for route in &self.routes {
            if route.track_id != track_id {
                continue;
            }

            // 1. Pre-fader Cue Solo tap to Outputs 3/4 (channels 2 and 3), independent of channel fader/mute
            if route.cue_solo {
                hw_frame[2] += pre_fader_l * route.cue_gain;
                hw_frame[3] += pre_fader_r * route.cue_gain;
            }

            // 2. Post-fader main output target
            if !route.muted && route.fader_gain > 0.0 {
                let post_l = pre_fader_l * route.fader_gain;
                let post_r = pre_fader_r * route.fader_gain;
                match route.target {
                    OutputBusTarget::DirectCvOut(cv) => {
                        let ch = 4 + ((cv as usize) & 15);
                        hw_frame[ch] += post_l;
                    }
                    target => {
                        let (ch_l, ch_r) = target.stereo_channel_pair();
                        hw_frame[ch_l] += post_l;
                        hw_frame[ch_r] += post_r;
                    }
                }
            }
        }
    }

    /// Mixes multiple stereo track buffers `(track_id, left_slice, right_slice)` into an
    /// interleaved 20-channel hardware output buffer (`frames * 20` floats).
    pub fn mix_tracks_block(
        &self,
        track_blocks: &[(usize, &[f32], &[f32])],
        frames: usize,
        out_interleaved: &mut [f32],
    ) {
        let total_samples = frames * HARDWARE_OUTPUT_CHANNELS;
        for s in out_interleaved.iter_mut().take(total_samples) {
            *s = 0.0;
        }

        for frame in 0..frames {
            let base = frame * HARDWARE_OUTPUT_CHANNELS;
            if base + HARDWARE_OUTPUT_CHANNELS > out_interleaved.len() {
                break;
            }
            let mut hw_frame = [0.0f32; HARDWARE_OUTPUT_CHANNELS];
            for &(track_id, left, right) in track_blocks {
                let l = left.get(frame).copied().unwrap_or(0.0);
                let r = right.get(frame).copied().unwrap_or(0.0);
                self.route_track_frame(track_id, l, r, &mut hw_frame);
            }
            out_interleaved[base..base + HARDWARE_OUTPUT_CHANNELS].copy_from_slice(&hw_frame);
        }
    }

    /// Mixes a single track's audio buffer through `route` directly into an interleaved
    /// hardware output slice of `hardware_channels` channels per frame with zero allocations.
    pub fn mix_into_hardware_output(
        route: TrackHardwareRoute,
        src_buf: &crate::graph::AudioBuffer,
        frames: usize,
        hardware_channels: usize,
        out_interleaved: &mut [f32],
    ) {
        let channels = hardware_channels.max(1);
        let src_ch = src_buf.channels().max(1);
        let src_raw = src_buf.as_raw();

        for (frame_idx, out_frame) in out_interleaved
            .chunks_exact_mut(channels)
            .take(frames)
            .enumerate()
        {
            let base = frame_idx * src_ch;
            if base >= src_raw.len() {
                break;
            }
            let pre_l = src_raw[base];
            let pre_r = if src_ch > 1 && base + 1 < src_raw.len() {
                src_raw[base + 1]
            } else {
                pre_l
            };

            if route.cue_solo {
                if CUE_LEFT_CHANNEL < channels {
                    out_frame[CUE_LEFT_CHANNEL] += pre_l * route.cue_gain;
                }
                if CUE_RIGHT_CHANNEL < channels {
                    out_frame[CUE_RIGHT_CHANNEL] += pre_r * route.cue_gain;
                }
            }

            if !route.muted && route.fader_gain > 0.0 {
                match route.target {
                    OutputBusTarget::DirectCvOut(cv) => {
                        let ch = EXTENDED_BUS_BASE_CHANNEL + ((cv as usize) & DIRECT_CV_INDEX_MASK);
                        if ch < channels {
                            out_frame[ch] += pre_l * route.fader_gain;
                        }
                    }
                    OutputBusTarget::SurroundBed5_1 | OutputBusTarget::SurroundBed7_1
                        if src_ch > 2 =>
                    {
                        let max_ch = if matches!(route.target, OutputBusTarget::SurroundBed5_1) {
                            SURROUND_5_1_CHANNELS
                        } else {
                            SURROUND_7_1_CHANNELS
                        };
                        for c in 0..src_ch.min(max_ch) {
                            let dst = EXTENDED_BUS_BASE_CHANNEL + c;
                            if dst < channels && base + c < src_raw.len() {
                                out_frame[dst] += src_raw[base + c] * route.fader_gain;
                            }
                        }
                    }
                    target => {
                        let (ch_l, ch_r) = target.stereo_channel_pair();
                        if ch_l < channels {
                            out_frame[ch_l] += pre_l * route.fader_gain;
                        }
                        if ch_r < channels {
                            out_frame[ch_r] += pre_r * route.fader_gain;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_send(
        target_node: NodeId,
        target_port_idx: usize,
        amount: f32,
        post_fx: bool,
        post_fader: bool,
        gain_node_id: Option<NodeId>,
    ) -> ResolvedSendRouting {
        ResolvedSendRouting {
            target_node,
            target_port_idx,
            amount,
            post_fx,
            post_fader,
            gain_node_id,
        }
    }

    #[test]
    fn resolved_send_routing_construction() {
        let target = NodeId::new();
        let r = make_send(target, 0, 0.75, true, false, None);
        assert_eq!(r.target_node, target);
        assert_eq!(r.target_port_idx, 0);
        assert_eq!(r.amount, 0.75);
        assert!(r.post_fx && !r.post_fader && r.gain_node_id.is_none());
    }

    #[test]
    fn resolved_send_routing_with_gain_node() {
        let gain_id = NodeId::new();
        let r = make_send(NodeId::new(), 2, 0.5, false, true, Some(gain_id));
        assert_eq!(r.gain_node_id, Some(gain_id));
        assert!(r.post_fader && !r.post_fx);
    }

    #[test]
    fn resolved_send_routing_is_copy() {
        let r = make_send(NodeId::new(), 0, 1.0, false, false, None);
        let copied = r;
        assert_eq!(copied.amount, r.amount);
        assert_eq!(copied.target_node, r.target_node);
    }

    #[test]
    fn resolved_send_routing_amount_boundaries() {
        let node = NodeId::new();
        assert_eq!(make_send(node, 0, 0.0, false, false, None).amount, 0.0);
        assert_eq!(make_send(node, 0, 1.0, false, false, None).amount, 1.0);
        assert!(make_send(node, 0, 2.5, false, false, None).amount > 1.0);
    }

    #[test]
    fn resolved_send_routing_debug_format() {
        let r = make_send(NodeId::new(), 1, 0.3, true, true, Some(NodeId::new()));
        let dbg = alloc::format!("{r:?}");
        assert!(dbg.contains("ResolvedSendRouting") && dbg.contains("0.3"));
    }

    #[test]
    fn test_multichannel_output_isolation_master_cue_and_hardware_stems() {
        let mut matrix = MultiChannelOutputMatrix::new();
        // Track 0 -> Master Stereo (Outputs 1/2, channels 0..2)
        matrix.set_track_route(TrackHardwareRoute {
            track_id: 0,
            target: OutputBusTarget::MasterStereo,
            fader_gain: 1.0,
            muted: false,
            cue_solo: false,
            cue_gain: 0.0,
        });
        // Track 1 -> Fader at 0.0 (silent on Master), Pre-fader Cue Solo active -> Outputs 3/4 (channels 2..4)
        matrix.set_track_route(TrackHardwareRoute {
            track_id: 1,
            target: OutputBusTarget::MasterStereo,
            fader_gain: 0.0,
            muted: false,
            cue_solo: true,
            cue_gain: 0.85,
        });
        // Track 2 -> Hardware Stem Pair 0 (Outputs 5/6, channels 4..6)
        matrix.set_track_route(TrackHardwareRoute {
            track_id: 2,
            target: OutputBusTarget::HardwareStemPair(0),
            fader_gain: 0.9,
            muted: false,
            cue_solo: false,
            cue_gain: 0.0,
        });

        let frames = 64usize;
        let t0_l = [0.5f32; 64];
        let t0_r = [-0.5f32; 64];
        let t1_l = [0.75f32; 64];
        let t1_r = [0.25f32; 64];
        let t2_l = [-0.4f32; 64];
        let t2_r = [0.4f32; 64];

        let mut hw_out = alloc::vec![0.0f32; frames * HARDWARE_OUTPUT_CHANNELS];
        matrix.mix_tracks_block(
            &[(0, &t0_l, &t0_r), (1, &t1_l, &t1_r), (2, &t2_l, &t2_r)],
            frames,
            &mut hw_out,
        );

        for frame in 0..frames {
            let base = frame * HARDWARE_OUTPUT_CHANNELS;
            // Master 1/2 (channels 0, 1) must strictly equal Track 0 with < -120 dBFS (1e-6) crosstalk
            assert!((hw_out[base] - 0.5).abs() < 1e-7);
            assert!((hw_out[base + 1] - (-0.5)).abs() < 1e-7);

            // Cue 3/4 (channels 2, 3) must strictly equal Track 1 pre-fader * 0.85 even though Track 1 fader is 0.0
            assert!((hw_out[base + 2] - 0.75 * 0.85).abs() < 1e-7);
            assert!((hw_out[base + 3] - 0.25 * 0.85).abs() < 1e-7);

            // Hardware Stem Pair 0 (Outputs 5/6, channels 4, 5) must strictly equal Track 2 * 0.9
            assert!((hw_out[base + 4] - (-0.4 * 0.9)).abs() < 1e-7);
            assert!((hw_out[base + 5] - (0.4 * 0.9)).abs() < 1e-7);

            // Channels 6..20 must have zero crosstalk (< -120 dBFS = 1e-6)
            for ch in 6..HARDWARE_OUTPUT_CHANNELS {
                assert!(
                    hw_out[base + ch].abs() < 1e-7,
                    "Crosstalk detected on unassigned hardware channel {ch}: {}",
                    hw_out[base + ch]
                );
            }
        }
    }

    #[cfg(feature = "all_modules")]
    struct EmptyCmdRx;

    #[cfg(feature = "all_modules")]
    impl crate::engine::CommandReceiver for EmptyCmdRx {
        fn try_receive(&self) -> Option<crate::commands::AudioCommand> {
            None
        }
    }

    #[cfg(feature = "all_modules")]
    #[test]
    fn test_tapped_generator_preserves_unity_gain_without_master_bus_tracks() {
        use alloc::{boxed::Box, vec};

        use crate::{
            commands::AudioCommand,
            events::{MidiEvent, TimedMidiEvent},
            graph::{ExecutionUnit, GraphMessage},
            modules::drum_machine::{DrumMachineNode, NOTE_OPEN_HAT},
        };

        const TEST_SR_HZ: f64 = 44_100.0;
        const STEREO_CH: usize = 2;
        const BLOCK_FRAMES: usize = 64;
        const BLOCK_SAMPLES: usize = BLOCK_FRAMES * STEREO_CH;
        const FULL_VELOCITY: f32 = 1.0;
        const UNITY_GAIN: f32 = 1.0;
        const GAIN_EPS: f32 = 1.0e-6;
        const MIN_AUDIBLE_PEAK: f32 = 0.01;

        let mut tapped = AudioThreadState::new(STEREO_CH, TEST_SR_HZ);
        let dm_id = NodeId::new();
        assert!(tapped.handle_command(AudioCommand::SpawnNode(
            dm_id,
            Box::new(DrumMachineNode::default()),
        )));
        assert!(tapped.handle_command(AudioCommand::SetMasterOutput(Some(dm_id))));
        assert!(tapped.handle_command(AudioCommand::UpdateTopology {
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(dm_id)]],
            definitions: vec![],
            modulations: vec![],
        }));
        assert!(!tapped.handle_command(AudioCommand::SendNodeMessage(
            dm_id,
            GraphMessage::MidiEvent(vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: NOTE_OPEN_HAT,
                    velocity: FULL_VELOCITY,
                },
            }]),
        )));

        let rx = EmptyCmdRx;
        let mut out_block = [0.0_f32; BLOCK_SAMPLES];
        let mut tapped_peak = 0.0_f32;
        for _ in 0..4 {
            tapped.process(&mut out_block, None, &rx);
            for &s in &out_block {
                tapped_peak = tapped_peak.max(s.abs());
            }
        }
        let dm_dense = tapped.node_id_to_dense[&dm_id];
        let dm_ref = tapped.nodes[dm_dense]
            .as_ref()
            .and_then(|n| n.as_any().downcast_ref::<DrumMachineNode>())
            .expect("DrumMachineNode present");
        assert!((dm_ref.gain - UNITY_GAIN).abs() < GAIN_EPS);
        assert!((dm_ref.smoothed_gain - UNITY_GAIN).abs() < GAIN_EPS);
        assert!(
            tapped_peak > MIN_AUDIBLE_PEAK,
            "Tapped DrumMachineNode must produce audible Open Hat output, got peak={tapped_peak}"
        );
    }

    #[cfg(feature = "all_modules")]
    #[test]
    fn test_master_bus_routing_sums_tracks_into_non_generator_master_bus() {
        use alloc::{boxed::Box, vec};

        use crate::{
            commands::{AudioCommand, TrackRoutingData},
            events::{MidiEvent, TimedMidiEvent},
            graph::{ExecutionUnit, GraphMessage},
            modules::{
                drum_machine::{DrumMachineNode, NOTE_KICK},
                master_bus::MasterBusNode,
            },
            track::TrackOutputRouting,
        };

        const TEST_SR_HZ: f64 = 44_100.0;
        const STEREO_CH: usize = 2;
        const BLOCK_FRAMES: usize = 64;
        const BLOCK_SAMPLES: usize = BLOCK_FRAMES * STEREO_CH;
        const FULL_VELOCITY: f32 = 1.0;
        const MIN_AUDIBLE_PEAK: f32 = 0.01;
        const MASTER_RENDER_BLOCKS: usize = 16;

        let mut summed = AudioThreadState::new(STEREO_CH, TEST_SR_HZ);
        let src_id = NodeId::new();
        let master_id = NodeId::new();
        assert!(summed.handle_command(AudioCommand::SpawnNode(
            src_id,
            Box::new(DrumMachineNode::default()),
        )));
        assert!(summed.handle_command(AudioCommand::SpawnNode(
            master_id,
            Box::new(MasterBusNode::default()),
        )));
        assert!(
            summed.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
                TrackRoutingData {
                    track_id: 1,
                    input: None,
                    output_node: Some(src_id),
                    output_routing: Some(TrackOutputRouting::MasterBus),
                    first_fx_node: None,
                    sends: None,
                },
            )))
        );
        assert!(summed.handle_command(AudioCommand::SetMasterOutput(Some(master_id))));
        assert!(summed.handle_command(AudioCommand::UpdateTopology {
            wires: vec![],
            execution_order: vec![
                vec![ExecutionUnit::Node(src_id)],
                vec![ExecutionUnit::Node(master_id)],
            ],
            definitions: vec![],
            modulations: vec![],
        }));
        assert!(!summed.handle_command(AudioCommand::SendNodeMessage(
            src_id,
            GraphMessage::MidiEvent(vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: NOTE_KICK,
                    velocity: FULL_VELOCITY,
                },
            }]),
        )));

        let rx = EmptyCmdRx;
        let mut out_block = [0.0_f32; BLOCK_SAMPLES];
        let mut master_peak = 0.0_f32;
        for _ in 0..MASTER_RENDER_BLOCKS {
            summed.process(&mut out_block, None, &rx);
            for &s in &out_block {
                master_peak = master_peak.max(s.abs());
            }
        }
        assert!(
            master_peak > MIN_AUDIBLE_PEAK,
            "TrackOutputRouting::MasterBus must sum into non-generator MasterBusNode, got peak={master_peak}"
        );
    }
}
