use crate::{DataValue, ProcessContext, engine::state::AudioThreadState};

impl AudioThreadState {
    const MAX_ACTIVE_VOICES: usize = 64;
    const MAX_CANDIDATE_VOICES: usize = 256;

    pub fn process_track_polyphony(
        &mut self,
        track_id: usize,
        frames: usize,
        context: &ProcessContext,
    ) {
        if self
            .track_frozen_states
            .get(&track_id)
            .is_some_and(|&frozen| frozen)
        {
            return;
        }

        if let Some(voices) = self.track_voices.get_mut(&track_id) {
            for voice in voices.iter_mut() {
                if voice.is_active {
                    voice.active_samples = voice.active_samples.saturating_add(frames as u64);
                } else {
                    voice.active_samples = 0;
                }
            }
        }

        if self.track_voices.contains_key(&track_id) {
            let (active_indices, active_count) = self.steal_excess_voices(track_id);

            let mut sum_buf = self.pool.get_audio_buffer(frames, context.channels);
            let mut output_idx = None;
            let mut has_output = false;

            for &vi in &active_indices[..active_count] {
                self.execute_voice_chain(track_id, vi, frames, context);

                if let Some(idx) = self.find_voice_output_buffer(track_id, vi) {
                    output_idx = Some(idx);
                    if let Some(Some(DataValue::Audio(voice_out))) = self.buffers.get(idx) {
                        #[cfg(feature = "f64_mixing")]
                        if let Err(e) = sum_buf.mix_from_f64(voice_out, 1.0) {
                            crate::logging::error!("Polyphony mix_from_f64 failed: {e:?}");
                        }
                        #[cfg(not(feature = "f64_mixing"))]
                        if let Err(e) = sum_buf.mix_from(voice_out, 1.0) {
                            crate::logging::error!("Polyphony mix_from failed: {e:?}");
                        }
                        has_output = true;
                    }
                }
            }

            self.write_polyphony_output(sum_buf, output_idx, has_output);
        }
    }

    /// Sorts active voices by priority and deactivates excess ones beyond `MAX_ACTIVE_VOICES`.
    /// Returns (`indices_buffer`, `active_count`).
    fn steal_excess_voices(
        &mut self,
        track_id: usize,
    ) -> ([usize; Self::MAX_CANDIDATE_VOICES], usize) {
        let mut candidates = [(0u64, 0usize, false, 0.0f32); Self::MAX_CANDIDATE_VOICES];
        let mut num_candidates = 0;

        if let Some(voices) = self.track_voices.get(&track_id) {
            for (vi, voice) in voices.iter().enumerate() {
                if voice.is_active && num_candidates < Self::MAX_CANDIDATE_VOICES {
                    candidates[num_candidates] =
                        (voice.active_samples, vi, voice.is_released, voice.last_rms);
                    num_candidates += 1;
                }
            }
        }

        let transient_immunity_samples = (0.05 * self.sample_rate) as u64;
        candidates[..num_candidates].sort_unstable_by(|a, b| {
            let (age_a, _, rel_a, rms_a) = a;
            let (age_b, _, rel_b, rms_b) = b;

            let is_new_a = *age_a < transient_immunity_samples;
            let is_new_b = *age_b < transient_immunity_samples;

            match rel_a.cmp(rel_b) {
                core::cmp::Ordering::Equal => match is_new_b.cmp(&is_new_a) {
                    core::cmp::Ordering::Equal => match rms_b.total_cmp(rms_a) {
                        core::cmp::Ordering::Equal => age_a.cmp(age_b),
                        other => other,
                    },
                    other => other,
                },
                other => other,
            }
        });

        let mut active_indices = [0usize; Self::MAX_CANDIDATE_VOICES];
        let active_count = core::cmp::min(num_candidates, Self::MAX_ACTIVE_VOICES);
        for (target, candidate) in active_indices.iter_mut().zip(&candidates[..active_count]) {
            *target = candidate.1;
        }

        if num_candidates > Self::MAX_ACTIVE_VOICES {
            for candidate in candidates
                .iter()
                .take(num_candidates)
                .skip(Self::MAX_ACTIVE_VOICES)
            {
                let vi = candidate.1;
                if let Some(voices_mut) = self.track_voices.get_mut(&track_id) {
                    voices_mut[vi].is_active = false;
                    voices_mut[vi].is_released = true;
                }
            }
        }

        (active_indices, active_count)
    }

    /// Processes all nodes in a voice chain (runs each node sequentially).
    fn execute_voice_chain(
        &mut self,
        track_id: usize,
        vi: usize,
        frames: usize,
        context: &ProcessContext,
    ) {
        const MAX_NODES_PER_VOICE: usize = 32;
        let mut node_ids_buf = [0usize; MAX_NODES_PER_VOICE];
        let voice_node_ids = &self.track_voices[&track_id][vi].node_ids;
        let node_count = voice_node_ids.len().min(MAX_NODES_PER_VOICE);
        node_ids_buf[..node_count].copy_from_slice(&voice_node_ids[..node_count]);

        let mut ctx = *context;
        ctx.active_take = self.track_active_takes.get(&track_id).copied();

        for &dense_id in &node_ids_buf[..node_count] {
            let node_id = self.dense_to_id[dense_id];
            self.process_node_sequential(node_id, frames, &ctx);
        }
    }

    /// Finds the output audio buffer index for a voice's last node.
    fn find_voice_output_buffer(&self, track_id: usize, vi: usize) -> Option<usize> {
        let voice_node_ids = &self.track_voices[&track_id][vi].node_ids;
        let last_dense_id = *voice_node_ids.last()?;
        let alloc = self.node_allocations.get(last_dense_id)?.as_ref()?;
        for out_ref in &alloc.outputs {
            if let crate::engine::types::BufferRef::Audio(idx) = *out_ref {
                return Some(idx);
            }
        }
        None
    }

    /// Writes the polyphony sum buffer to the output slot, or returns it to the pool.
    fn write_polyphony_output(
        &mut self,
        sum_buf: crate::graph::AudioBuffer,
        output_idx: Option<usize>,
        has_output: bool,
    ) {
        if has_output
            && let Some(idx) = output_idx
            && let Some(slot) = self.buffers.get_mut(idx)
        {
            let old = slot.replace(DataValue::Audio(sum_buf));
            if let Some(old_val) = old {
                old_val.recycle(&mut self.pool);
            }
            return;
        }
        self.pool.return_audio_buffer(sum_buf);
    }
}
