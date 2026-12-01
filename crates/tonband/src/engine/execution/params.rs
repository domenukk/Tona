use crate::{
    DataValue,
    engine::{state::AudioThreadState, types::NodeLookupContext},
    graph::{AudioBufferPool, DenseNodeId, PolarityMode, ScalingCurve},
};

impl AudioThreadState {
    pub(crate) fn collect_parameter_slices<'a>(
        ctx: &NodeLookupContext<'a>,
        dense_id: DenseNodeId,
        out: &mut [Option<&'a [f32]>; crate::graph::context::MAX_NODE_PARAMS],
        scratch_bufs: &mut [Option<crate::graph::AudioBuffer>;
                 crate::graph::context::MAX_NODE_PARAMS],
        pool: &mut AudioBufferPool,
        frames: usize,
    ) {
        if let Some(Some(params)) = ctx.node_parameter_automations.get(dense_id) {
            for &(local_idx, curve_idx) in params {
                let idx = local_idx as usize;
                if idx >= out.len() {
                    continue;
                }
                if let Some(overrides) = ctx.parameter_overrides.get(dense_id)
                    && overrides[idx]
                {
                    continue;
                }
                if let Some(Some(buf)) = ctx.automation_buffers_scratch.get(curve_idx) {
                    out[idx] = Some(buf.as_raw());
                }
            }
        }
        if let Some(Some(modulations)) = ctx.node_modulations.get(dense_id) {
            for mod_binding in modulations {
                let idx = mod_binding.target_param_idx as usize;
                if idx >= out.len() {
                    continue;
                }
                if let Some(overrides) = ctx.parameter_overrides.get(dense_id)
                    && overrides[idx]
                {
                    continue;
                }

                let (src_slice, src_ch): (Option<&[f32]>, usize) = match mod_binding.source {
                    crate::graph::ModulationSource::Port(src_dense, port_idx)
                    | crate::graph::ModulationSource::VoicePort(src_dense, port_idx) => {
                        if let Some(Some(alloc)) = ctx.node_allocations.get(src_dense)
                            && let Some(&crate::engine::types::BufferRef::Audio(buf_idx)) =
                                alloc.outputs.get(port_idx)
                            && let Some(Some(DataValue::Audio(buf))) = ctx.buffers.get(buf_idx)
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

                let Some(in_raw) = src_slice else {
                    continue;
                };

                let amount = mod_binding.amount;
                let curve = mod_binding.curve;
                let polarity = mod_binding.polarity;

                if scratch_bufs[idx].is_none() {
                    if out[idx].is_none()
                        && src_ch == 1
                        && amount == 1.0
                        && curve == ScalingCurve::Linear
                        && polarity == PolarityMode::Bipolar
                    {
                        out[idx] = Some(in_raw);
                    } else {
                        let mut buf = pool.get_audio_buffer(frames, 1);
                        let raw_out = buf.as_raw_mut();

                        if let Some(existing_base) = out[idx] {
                            let len = frames.min(existing_base.len());
                            raw_out[..len].copy_from_slice(&existing_base[..len]);
                        } else {
                            raw_out.fill(0.0);
                        }

                        let avail_frames = in_raw.len() / src_ch;
                        let len = frames.min(avail_frames);
                        for i in 0..len {
                            let mut sample = curve.apply(in_raw[i * src_ch]) * amount;
                            if polarity == PolarityMode::Unipolar && sample < 0.0 {
                                sample = 0.0;
                            }
                            raw_out[i] += sample;
                            if polarity == PolarityMode::Unipolar && raw_out[i] < 0.0 {
                                raw_out[i] = 0.0;
                            }
                            if !raw_out[i].is_finite() {
                                raw_out[i] = 0.0;
                            }
                        }

                        scratch_bufs[idx] = Some(buf);
                        out[idx] = None;
                    }
                } else if let Some(buf) = scratch_bufs[idx].as_mut() {
                    let raw_out = buf.as_raw_mut();
                    let avail_frames = in_raw.len() / src_ch;
                    let len = frames.min(avail_frames);
                    for i in 0..len {
                        let mut sample = curve.apply(in_raw[i * src_ch]) * amount;
                        if polarity == PolarityMode::Unipolar && sample < 0.0 {
                            sample = 0.0;
                        }
                        raw_out[i] += sample;
                        if polarity == PolarityMode::Unipolar && raw_out[i] < 0.0 {
                            raw_out[i] = 0.0;
                        }
                        if !raw_out[i].is_finite() {
                            raw_out[i] = 0.0;
                        }
                    }
                }
            }
            for (idx, slot) in scratch_bufs.iter().enumerate() {
                if let Some(buf_ref) = slot.as_ref() {
                    let raw = buf_ref.as_raw();
                    // SAFETY: scratch_bufs[idx] owns the AudioBuffer, is no longer mutated, and outlives the execution of this node's process_buffer call.
                    let slice =
                        unsafe { core::slice::from_raw_parts(raw.as_ptr(), raw.len().min(frames)) };
                    out[idx] = Some(slice);
                }
            }
        }
    }
}
