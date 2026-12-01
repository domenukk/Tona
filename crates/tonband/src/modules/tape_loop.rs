//! Tape Loop Delay Module
//!
//! Implements a continuous tape loop delay with variable speed, pitch modulation,
//! analog-modeled tape saturation, and wet/dry mix control.
//!
//! Conforms to `UX.md` §12.1 Delay category requirements.

use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{buffer_pool::AudioBufferPool, fast_math::ext::MissingFloatExt, graph::ProcessContext};

/// Reference sample rate for sizing the maximum 2-second tape loop buffer.
const BASE_SAMPLE_RATE_HZ: usize = 48_000;
/// Maximum tape loop duration in seconds.
const MAX_LOOP_SECONDS: usize = 2;
/// Maximum active tape loop length in frames (`2.0 s` at `48 kHz`).
const MAX_LOOP_FRAMES: usize = BASE_SAMPLE_RATE_HZ * MAX_LOOP_SECONDS;
/// Minimum active tape loop length in frames (`1.0 ms` at `48 kHz`).
const MIN_LOOP_FRAMES: usize = 48;
/// Maximum dual-grain Hann crossfade span in frames (`~85.3 ms` at `48 kHz`).
const MAX_GRAIN_SPAN_FRAMES: usize = 4_096;
/// Guard margin in frames so 4-point Hermite reads at `L + 0.5 * span` never touch `write_idx`.
const HERMITE_GUARD_FRAMES: usize = 16;
/// Circular tape ring buffer size (`>= MAX_LOOP_FRAMES + MAX_GRAIN_SPAN_FRAMES / 2 + HERMITE_GUARD_FRAMES`).
const MAX_BUFFER_FRAMES: usize = MAX_LOOP_FRAMES + MAX_GRAIN_SPAN_FRAMES + HERMITE_GUARD_FRAMES;
const MIN_GRAIN_SPAN_FRAMES: f32 = 16.0;
const GRAIN_SPAN_LOOP_FRACTION: f32 = 0.5;
const HALF_PHASE: f32 = 0.5;
const UNIT_PHASE: f32 = 1.0;
const MS_TO_SECONDS: f32 = 0.001;
const SMOOTH_ALPHA: f32 = 0.025;
const SEMITONE_TO_LN_RATIO: f32 = 0.057_762_265;
const MIN_TOTAL_SPEED: f32 = 0.1;
const MAX_TOTAL_SPEED: f32 = 4.0;
const TAPE_FEEDBACK_GAIN: f32 = 0.7;

#[audio_node]
#[node(name = "Tape Loop", doc = "docs/modules/tape_loop.md")]
#[inputs(r#in(Audio, required, doc = "Audio input."))]
#[outputs(out(Audio, required, doc = "Stereo Out with tape loop effect."))]
#[derive(Debug)]
pub struct TapeLoopNode {
    pub buffer_left: Vec<f32>,
    pub buffer_right: Vec<f32>,
    pub write_pos: usize,
    pub read_pos: f32,
    pub sample_rate: f32,

    #[parameter(
        default = 500.0,
        min = 50.0,
        max = 2000.0,
        label = "Length",
        unit = "ms"
    )]
    pub length: f32,

    #[parameter(default = 1.0, min = 0.25, max = 2.0, label = "Speed")]
    pub speed: f32,

    #[parameter(default = 0.0, min = -12.0, max = 12.0, label = "Pitch", unit = "st")]
    pub pitch: f32,

    #[parameter(default = 0.5, min = 0.0, max = 1.0, label = "Mix")]
    pub mix: f32,

    pub smoothed_speed: f32,
    pub smoothed_pitch: f32,
    pub smoothed_mix: f32,
    pub smoother_initialized: bool,
}

impl Default for TapeLoopNode {
    fn default() -> Self {
        Self::new()
    }
}

impl TapeLoopNode {
    #[must_use]
    pub fn new() -> Self {
        Self {
            buffer_left: vec![0.0; MAX_BUFFER_FRAMES],
            buffer_right: vec![0.0; MAX_BUFFER_FRAMES],
            write_pos: 0,
            read_pos: 0.0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            length: 500.0,
            speed: 1.0,
            pitch: 0.0,
            mix: 0.5,
            smoothed_speed: 1.0,
            smoothed_pitch: 0.0,
            smoothed_mix: 0.5,
            smoother_initialized: false,
        }
    }

    /// Analog tape saturation curve (soft clipper)
    #[inline]
    fn saturate(x: f32) -> f32 {
        crate::fast_math::fast_tanh(x * 1.1)
    }

    /// Read an interpolated sample from the tape loop buffer using 4-point Hermite interpolation.
    fn read_tape(buffer: &[f32], pos: f32, max_len: usize) -> f32 {
        if max_len == 0 {
            return 0.0;
        }
        let max_len_f = max_len as f32;
        let wrapped = MissingFloatExt::rem_euclid(pos, max_len_f);
        let base_idx = crate::fast_math::floor_f32(wrapped) as usize;
        let idx1 = base_idx % max_len;
        let frac = (wrapped - (base_idx as f32)).clamp(0.0, 1.0);
        let idx0 = if idx1 == 0 { max_len - 1 } else { idx1 - 1 };
        let idx2 = (idx1 + 1) % max_len;
        let idx3 = (idx1 + 2) % max_len;
        let s0 = buffer[idx0];
        let s1 = buffer[idx1];
        let s2 = buffer[idx2];
        let s3 = buffer[idx3];
        let c0 = s1;
        let c1 = 0.5 * (s2 - s0);
        let c2 = s0 - 2.5 * s1 + 2.0 * s2 - 0.5 * s3;
        let c3 = 0.5 * (s3 - s0) + 1.5 * (s1 - s2);
        ((c3 * frac + c2) * frac + c1) * frac + c0
    }

    pub fn reset_impl(&mut self) {
        self.buffer_left.fill(0.0);
        self.buffer_right.fill(0.0);
        self.write_pos = 0;
        self.read_pos = 0.0;
        self.smoothed_speed = self.speed;
        self.smoothed_pitch = self.pitch;
        self.smoothed_mix = self.mix;
        self.smoother_initialized = false;
    }

    pub(crate) fn process(
        &mut self,
        inputs: TapeLoopNodeInputs,
        outputs: &mut TapeLoopNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        self.sample_rate = crate::fast_math::sample_rate_f32(ctx.sample_rate);

        if !self.smoother_initialized {
            self.smoothed_speed = self.speed;
            self.smoothed_pitch = self.pitch;
            self.smoothed_mix = self.mix;
            self.smoother_initialized = true;
        }

        let audio_buf = if let Some(mut b) = inputs.r#in {
            b.bake_gain();
            Some(b)
        } else {
            None
        };

        let channels = audio_buf
            .as_ref()
            .map_or_else(|| ctx.channels.max(2), |b| b.channels());
        let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);

        let ring_len = self.buffer_left.len().min(self.buffer_right.len());
        let max_loop_frames = ring_len
            .saturating_sub(MAX_GRAIN_SPAN_FRAMES / 2 + HERMITE_GUARD_FRAMES)
            .max(MIN_LOOP_FRAMES);
        let active_length_frames = ((self.length * MS_TO_SECONDS * self.sample_rate) as usize)
            .clamp(MIN_LOOP_FRAMES, max_loop_frames);
        let ring_len_f = ring_len as f32;
        let loop_len_f = active_length_frames as f32;
        let span_f = (GRAIN_SPAN_LOOP_FRACTION * loop_len_f)
            .clamp(MIN_GRAIN_SPAN_FRAMES, MAX_GRAIN_SPAN_FRAMES as f32);
        let raw_in = audio_buf.as_ref().map(|b| b.as_raw());

        for i in 0..frames {
            self.smoothed_speed += SMOOTH_ALPHA * (self.speed - self.smoothed_speed);
            self.smoothed_pitch += SMOOTH_ALPHA * (self.pitch - self.smoothed_pitch);
            self.smoothed_mix += SMOOTH_ALPHA * (self.mix - self.smoothed_mix);

            let pitch_mult = crate::fast_math::fast_exp(self.smoothed_pitch * SEMITONE_TO_LN_RATIO);
            let total_speed =
                (self.smoothed_speed * pitch_mult).clamp(MIN_TOTAL_SPEED, MAX_TOTAL_SPEED);
            let mix = self.smoothed_mix.clamp(0.0, 1.0);

            let idx_l = i * channels;
            let idx_r = i * channels + usize::from(channels > 1);

            let x_l = raw_in.and_then(|r| r.get(idx_l)).copied().unwrap_or(0.0);
            let x_r = raw_in.and_then(|r| r.get(idx_r)).copied().unwrap_or(x_l);

            let write_idx = self.write_pos % ring_len;
            let phi_a = self.read_pos.rem_euclid(UNIT_PHASE);
            let phi_b = (phi_a + HALF_PHASE).rem_euclid(UNIT_PHASE);
            let delay_a = loop_len_f + (phi_a - HALF_PHASE) * span_f;
            let delay_b = loop_len_f + (phi_b - HALF_PHASE) * span_f;
            let read_pos_a = ((write_idx as f32) - delay_a).rem_euclid(ring_len_f);
            let read_pos_b = ((write_idx as f32) - delay_b).rem_euclid(ring_len_f);
            let w_a = HALF_PHASE
                * (1.0 - crate::fast_math::cos_exact_f32(core::f32::consts::TAU * phi_a));
            let w_b = 1.0 - w_a;

            let delayed_l = w_a * Self::read_tape(&self.buffer_left, read_pos_a, ring_len)
                + w_b * Self::read_tape(&self.buffer_left, read_pos_b, ring_len);
            let delayed_r = w_a * Self::read_tape(&self.buffer_right, read_pos_a, ring_len)
                + w_b * Self::read_tape(&self.buffer_right, read_pos_b, ring_len);

            let out_l = x_l * (1.0 - mix) + delayed_l * mix;
            let out_r = x_r * (1.0 - mix) + delayed_r * mix;

            if idx_l < out_buf.as_raw().len() {
                out_buf.as_raw_mut()[idx_l] = Self::saturate(out_l);
            }
            if idx_r < out_buf.as_raw().len() {
                out_buf.as_raw_mut()[idx_r] = Self::saturate(out_r);
            }

            // Record to tape with soft sound-on-sound feedback decay at the exact tape loop period
            let fb_idx = (write_idx + ring_len - active_length_frames) % ring_len;
            let tape_fb_l = self.buffer_left[fb_idx];
            let tape_fb_r = self.buffer_right[fb_idx];
            self.buffer_left[write_idx] = Self::saturate(x_l + tape_fb_l * TAPE_FEEDBACK_GAIN);
            self.buffer_right[write_idx] = Self::saturate(x_r + tape_fb_r * TAPE_FEEDBACK_GAIN);

            self.write_pos = (write_idx + 1) % ring_len;
            self.read_pos = (phi_a + (1.0 - total_speed) / span_f).rem_euclid(UNIT_PHASE);
        }

        if let Some(buf) = audio_buf {
            pool.return_audio_buffer(buf);
        }
        outputs.set_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, node::GraphNode};

    #[test]
    fn test_tape_loop_node_processing() {
        let mut node = TapeLoopNode {
            length: 100.0,
            mix: 0.5,
            ..Default::default()
        };

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(48000.0, 2, 0);

        let mut batch = DataBatch::new(Vec::default());
        let mut in_buf = pool.get_audio_buffer_zeroed(64, 2);
        for i in 0..64 {
            in_buf.as_raw_mut()[i * 2] = 0.5;
            in_buf.as_raw_mut()[i * 2 + 1] = -0.5;
        }
        batch.push(DataValue::Audio(in_buf));

        let out = node.process_buffer(batch, 64, &mut pool, &ctx);
        if let Some(DataValue::Audio(out_buf)) = out.get(0) {
            assert_eq!(out_buf.channels(), 2);
            for v in out_buf.as_raw() {
                assert!(!v.is_nan());
            }
        } else {
            panic!("Expected Audio output");
        }
    }
}
