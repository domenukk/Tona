use alloc::vec::Vec;

use crate::{DataBatch, DataValue, engine::state::AudioThreadState, graph::DenseNodeId};

impl AudioThreadState {
    /// Shared helper for delay application. Iterates `input_batch`, looks up
    /// per-port delay lines and frame counts for `dense_id`, then invokes
    /// `apply_fn` on each matching `(DelayLine, &mut AudioBuffer)` pair.
    fn apply_delays_common(
        &mut self,
        dense_id: DenseNodeId,
        input_batch: &mut DataBatch,
        apply_fn: fn(&mut crate::dsp::DelayLine, &mut crate::AudioBuffer, &mut Vec<f32>),
    ) {
        if let Some(Some(delays)) = self.input_delays.get_mut(dense_id) {
            let delays: &mut hashbrown::HashMap<usize, Option<crate::dsp::DelayLine>> = delays;
            for (idx, val) in input_batch.iter_mut().enumerate() {
                if let Some(Some(delay)) = delays.get_mut(&idx)
                    && let DataValue::Audio(buf) = val
                {
                    let frames_to_delay = self
                        .input_delay_frames
                        .get(dense_id)
                        .and_then(Option::as_ref)
                        .and_then(|m| m.get(&idx))
                        .map_or(0, |&frames| frames);
                    if frames_to_delay == 0 && !delay.is_crossfading() && delay.delay() <= 0.0 {
                        continue;
                    }
                    let needed_samples = (frames_to_delay as usize) * buf.channels();
                    delay.set_delay_crossfaded(needed_samples as f32);
                    apply_fn(delay, buf, &mut self.pdc_scratch);
                }
            }
        }
    }

    pub(crate) fn apply_input_delays(
        &mut self,
        dense_id: DenseNodeId,
        input_batch: &mut DataBatch,
    ) {
        self.apply_delays_common(dense_id, input_batch, |delay, buf, _scratch| {
            delay.process_block_inplace(buf.as_raw_mut());
            if buf.silent && buf.as_raw().iter().any(|&s| s != 0.0) {
                buf.silent = false;
            }
        });
    }

    pub(crate) fn apply_pdc_sequential(
        &mut self,
        dense_id: DenseNodeId,
        input_batch: &mut DataBatch,
    ) {
        self.apply_delays_common(dense_id, input_batch, |delay, buf, _scratch| {
            delay.process_block_inplace(buf.as_raw_mut());
            if buf.silent && buf.as_raw().iter().any(|&s| s != 0.0) {
                buf.silent = false;
            }
        });
    }
}
