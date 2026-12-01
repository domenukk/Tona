use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    dsp::soft_clip,
    fast_math::ext::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

/// Maximum flanger delay in seconds (1ms base + 4ms depth) plus safety margin.
const MAX_FLANGER_DELAY_SECONDS: f32 = 0.01;
/// Minimum delay of the sweep in seconds.
const BASE_DELAY_SECONDS: f32 = 0.001;
/// Delay swept by the LFO at full depth, in seconds.
const MAX_DEPTH_SECONDS: f32 = 0.004;
/// LFO rate limits in Hz.
const MIN_RATE_HZ: f32 = 0.01;
const MAX_RATE_HZ: f32 = 20.0;
/// Feedback magnitude limit for stability.
const MAX_FEEDBACK: f32 = 0.98;
/// Time constant in seconds of the depth smoother (matches the chorus).
const DEPTH_SMOOTH_TIME_SECONDS: f32 = 0.030;
/// Time constant in seconds of the mix and feedback smoothers (`5 ms`).
const PARAM_SMOOTH_TIME_SECONDS: f32 = 0.005;
/// Maximum host sample rate pre-allocated up front for zero-RT-alloc cold starts (`96 kHz`).
const MAX_PREALLOC_SAMPLE_RATE_HZ: f32 = 96_000.0;
/// Stereo channel capacity pre-allocated up front on `FlangerNode::new()`.
const MAX_STEREO_CHANNELS: usize = 2;
/// Subtle stereo quadrature LFO phase offset (`+0.20` cycles = `72 deg`) on odd channels when `channels >= 2`.
const STEREO_LFO_PHASE_OFFSET: f32 = 0.20;

#[inline]
#[must_use]
fn tap_indices_and_frac(
    write_frame: usize,
    delay_samples: f32,
    buf_frames: usize,
) -> ([usize; 4], f32) {
    let read_frame =
        crate::dsp::rem_euclid_f32(write_frame as f32 - delay_samples, buf_frames as f32);
    let floor_frame = read_frame.fast_floor();
    let frac = read_frame - floor_frame;
    let f1 = (floor_frame as usize) % buf_frames;
    let f0 = (f1 + buf_frames - 1) % buf_frames;
    let f2 = (f1 + 1) % buf_frames;
    let f3 = (f1 + 2) % buf_frames;
    ([f0, f1, f2, f3], frac)
}

/// Compute the required buffer length for a given sample rate.
#[inline]
fn required_flanger_buffer_len(sample_rate: f32) -> usize {
    (MAX_FLANGER_DELAY_SECONDS * sample_rate) as usize + 4
}

/// An audio node that applies a flanger effect.
#[audio_node]
#[node(name = "Flanger", doc = "docs/modules/flanger.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    rate(
        Control,
        Audio,
        min = 0.1,
        max = 10.0,
        default = 0.5,
        unit = "Hz",
        doc = "LFO Rate"
    ),
    depth(Control, Audio, min = 0.0, max = 1.0, default = 0.5, doc = "LFO Depth"),
    feedback(Control, Audio, min = 0.0, max = 0.99, default = 0.5, doc = "Feedback"),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Dry/Wet mix"
    )
)]
#[outputs(out(Audio, required, doc = "Flanger audio output"))]
#[derive(Debug)]
pub struct FlangerNode {
    pub buffer: Vec<f32>,
    pub write_cursor: usize,
    pub phase: f32,
    pub phase_u64: u64,
    pub last_synced_phase: f32,
    pub sample_rate: f32,
    pub rate: f32,
    pub depth: f32,
    pub feedback: f32,
    pub mix: f32,
    pub mix_smoother: crate::dsp::ParameterSmoother,
    pub feedback_smoother: crate::dsp::ParameterSmoother,
    /// Smooths depth so depth automation glides the read head instead of jumping it.
    pub depth_smoother: crate::dsp::ParameterSmoother,
    /// Whether the first process call has been made; used to snap smoothers.
    first_process: bool,
}

#[inline]
fn retune_flanger_smoother_f32(
    smoother: &mut crate::dsp::ParameterSmoother,
    tc_secs: f32,
    sample_rate: f32,
) {
    let alpha = (1.0
        - crate::fast_math::fast_exp(-1.0 / (tc_secs.max(1e-6) * sample_rate.max(1.0))))
    .clamp(0.0, 1.0);
    let cur = smoother.current;
    let tgt = smoother.target;
    *smoother = crate::dsp::ParameterSmoother::new(cur, alpha);
    smoother.target = tgt;
}

impl FlangerNode {
    #[must_use]
    pub fn new() -> Self {
        let default_sr = crate::constants::DEFAULT_SAMPLE_RATE;
        let prealloc =
            required_flanger_buffer_len(MAX_PREALLOC_SAMPLE_RATE_HZ) * MAX_STEREO_CHANNELS;
        let depth_alpha = (1.0
            - crate::fast_math::fast_exp(-1.0 / (DEPTH_SMOOTH_TIME_SECONDS * default_sr)))
        .clamp(0.0, 1.0);
        Self {
            buffer: vec![0.0; prealloc],
            write_cursor: 0,
            phase: 0.0,
            phase_u64: 0,
            last_synced_phase: 0.0,
            sample_rate: default_sr,
            rate: 0.5,
            depth: 0.5,
            feedback: 0.5,
            mix: 0.5,
            mix_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                0.5,
                PARAM_SMOOTH_TIME_SECONDS,
                default_sr,
            ),
            feedback_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                0.5,
                PARAM_SMOOTH_TIME_SECONDS,
                default_sr,
            ),
            depth_smoother: crate::dsp::ParameterSmoother::new(0.5, depth_alpha),
            first_process: true,
        }
    }

    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr_f32 = crate::fast_math::positive_f64_to_f32(sample_rate);
        if sr_f32 > 0.0 {
            self.update_sample_rate(sr_f32);
        }
        self.ensure_buffer_size(2);
    }

    /// Stores `sample_rate` and retunes the depth, mix, and feedback smoothers when it changes.
    fn update_sample_rate(&mut self, sample_rate: f32) {
        if (sample_rate - self.sample_rate).abs() > f32::EPSILON {
            self.sample_rate = sample_rate;
            retune_flanger_smoother_f32(
                &mut self.depth_smoother,
                DEPTH_SMOOTH_TIME_SECONDS,
                sample_rate,
            );
            retune_flanger_smoother_f32(
                &mut self.mix_smoother,
                PARAM_SMOOTH_TIME_SECONDS,
                sample_rate,
            );
            retune_flanger_smoother_f32(
                &mut self.feedback_smoother,
                PARAM_SMOOTH_TIME_SECONDS,
                sample_rate,
            );
        }
    }

    /// Ensures the delay buffer is large enough for the current sample rate
    /// and channel count.
    fn ensure_buffer_size(&mut self, channels: usize) {
        let ch = channels.max(2);
        let needed = required_flanger_buffer_len(self.sample_rate) * ch;
        if self.buffer.len() < needed {
            self.buffer.resize(needed, 0.0);
        }
    }

    /// Returns the number of samples the flanger continues producing output
    /// after input goes silent, based on the maximum delay and feedback.
    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        const SILENCE_THRESHOLD: f32 = 0.001;
        const MAX_REPETITIONS: u32 = 10_000;
        let max_delay_seconds = BASE_DELAY_SECONDS + MAX_DEPTH_SECONDS * self.depth;
        let delay_samples = (max_delay_seconds * self.sample_rate) as u32;
        if delay_samples == 0 {
            return 0;
        }
        let fb = self.feedback.clamp(0.0, 0.99);
        if fb <= 0.0 {
            return delay_samples;
        }
        let mut gain = 1.0_f32;
        let mut reps = 0_u32;
        while gain > SILENCE_THRESHOLD && reps < MAX_REPETITIONS {
            gain *= fb;
            reps += 1;
        }
        delay_samples.saturating_mul(reps)
    }

    /// Resets all internal DSP state (delay buffer, write cursor, LFO phase)
    /// without changing parameter values.
    pub fn reset_impl(&mut self) {
        self.buffer.fill(0.0);
        self.write_cursor = 0;
        self.phase = 0.0;
        self.phase_u64 = 0;
        self.last_synced_phase = 0.0;
        self.first_process = true;
    }

    #[inline(always)]
    fn sync_external_phase(&mut self) {
        const INV_TAU: f32 = 1.0 / core::f32::consts::TAU;
        if self.phase.to_bits() != self.last_synced_phase.to_bits() {
            let cyc = self.phase * INV_TAU;
            let frac = if cyc.is_finite() {
                cyc - cyc.fast_floor()
            } else {
                0.0
            };
            self.phase_u64 = crate::fast_math::unit_f32_to_phase_u64(frac);
            self.sync_f32_phase();
        }
    }

    #[inline(always)]
    fn sync_f32_phase(&mut self) {
        self.phase =
            crate::fast_math::phase_u64_to_unit_f32(self.phase_u64) * core::f32::consts::TAU;
        self.last_synced_phase = self.phase;
    }

    pub(crate) fn process(
        &mut self,
        inputs: FlangerNodeInputs,
        outputs: &mut FlangerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.update_sample_rate(
            crate::fast_math::positive_f64_to_f32(context.sample_rate).max(1.0),
        );
        self.ensure_buffer_size(context.channels);
        let mut audio_buf = inputs
            .input
            .unwrap_or_zeroed(frames, context.channels, pool);

        self.rate = inputs.rate.base().clamp(MIN_RATE_HZ, MAX_RATE_HZ);
        self.depth = inputs.depth.base().clamp(0.0, 1.0);
        self.feedback = inputs.feedback.base().clamp(-MAX_FEEDBACK, MAX_FEEDBACK);
        self.mix = inputs.mix.base().clamp(0.0, 1.0);
        if self.first_process {
            self.depth_smoother.set_immediate(self.depth);
            self.mix_smoother.set_immediate(self.mix);
            self.feedback_smoother.set_immediate(self.feedback);
            self.first_process = false;
        }

        let channels = context.channels.max(1);
        let buf_frames = self.buffer.len() / channels;
        let out_raw = audio_buf.as_raw_mut();
        if buf_frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }
        let base_delay = BASE_DELAY_SECONDS * self.sample_rate;
        let max_depth_samples = MAX_DEPTH_SECONDS * self.sample_rate;
        let sr_scale =
            crate::fast_math::SampleRatePhaseScale::from_sample_rate(self.sample_rate.max(1.0));
        self.sync_external_phase();
        let mut cur_phase_u64 = self.phase_u64;
        let mut write_frame = self.write_cursor % buf_frames;

        for (i, frame) in out_raw.chunks_exact_mut(channels).take(frames).enumerate() {
            self.depth_smoother
                .set_target(inputs.depth.at(i).clamp(0.0, 1.0));
            self.feedback_smoother
                .set_target(inputs.feedback.at(i).clamp(-MAX_FEEDBACK, MAX_FEEDBACK));
            self.mix_smoother
                .set_target(inputs.mix.at(i).clamp(0.0, 1.0));
            let depth = self.depth_smoother.process();
            let feedback = self.feedback_smoother.process();
            let mix = self.mix_smoother.process();

            let norm_p = crate::fast_math::phase_u64_to_unit_f32(cur_phase_u64);
            let lfo_l = f32::midpoint(crate::fast_math::fast_sin_norm(norm_p), 1.0);
            let delay_l = base_delay + lfo_l * depth * max_depth_samples;
            let (taps_l, frac_l) = tap_indices_and_frac(write_frame, delay_l, buf_frames);
            let (taps_r, frac_r) = if channels >= MAX_STEREO_CHANNELS {
                let lfo_r = f32::midpoint(
                    crate::fast_math::fast_sin_norm(norm_p + STEREO_LFO_PHASE_OFFSET),
                    1.0,
                );
                let delay_r = base_delay + lfo_r * depth * max_depth_samples;
                tap_indices_and_frac(write_frame, delay_r, buf_frames)
            } else {
                (taps_l, frac_l)
            };
            let rate_hz = inputs.rate.at(i).clamp(MIN_RATE_HZ, MAX_RATE_HZ);
            cur_phase_u64 = cur_phase_u64.wrapping_add(sr_scale.hz_to_inc_u64(rate_hz));

            for (ch, sample) in frame.iter_mut().enumerate() {
                let ([f0, f1, f2, f3], frac) = if (ch & 1) == 1 {
                    (taps_r, frac_r)
                } else {
                    (taps_l, frac_l)
                };
                let tap = |f: usize| self.buffer[f * channels + ch];
                let raw_delayed =
                    crate::dsp::hermite_interp(tap(f0), tap(f1), tap(f2), tap(f3), frac);
                let delayed = if raw_delayed.is_finite() {
                    raw_delayed
                } else {
                    0.0
                };
                let input_sample = if sample.is_finite() { *sample } else { 0.0 };
                let fb_sample = input_sample + soft_clip(delayed * feedback);
                self.buffer[write_frame * channels + ch] = if fb_sample.is_finite() {
                    fb_sample
                } else {
                    0.0
                };
                let out_sample = input_sample * (1.0 - mix) + delayed * mix;
                *sample = if out_sample.is_finite() {
                    out_sample
                } else {
                    0.0
                };
            }
            write_frame = (write_frame + 1) % buf_frames;
        }
        self.phase_u64 = cur_phase_u64;
        self.sync_f32_phase();
        self.write_cursor = write_frame;

        outputs.set_out(audio_buf, pool);
    }
}

impl Default for FlangerNode {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

    const SAMPLE_RATE: f64 = 44100.0;
    const FRAMES: usize = 128;

    #[test]
    fn test_flanger_produces_comb_filtering() {
        // A flanger with feedback creates a comb-filter effect that should
        // noticeably alter the signal compared to dry input.
        let mut node = FlangerNode::new();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Warm up the delay buffer so the flanger has history to read from
        for _ in 0..10 {
            let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.5), // rate
                DataValue::Control(1.0), // depth
                DataValue::Control(0.8), // feedback
                DataValue::Control(0.5), // mix
            ]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
        let dry_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
            DataValue::Control(1.0),
            DataValue::Control(0.8),
            DataValue::Control(0.5),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };

        let diff_energy: f64 = dry_copy
            .iter()
            .zip(out_buf.as_raw().iter())
            .map(|(d, w)| (*d as f64 - *w as f64).powi(2))
            .sum();

        assert!(
            diff_energy > 0.001,
            "Flanger should modify the signal via comb filtering, diff_energy={diff_energy}"
        );
    }

    #[test]
    fn test_flanger_silence_in_silence_out() {
        let mut node = FlangerNode::new();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };

        let max_abs = out_buf
            .as_raw()
            .iter()
            .fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(
            max_abs < 1e-6,
            "Silence should produce silence, max_abs={max_abs}"
        );
    }

    #[test]
    fn test_flanger_zero_mix_passthrough() {
        // mix=0 means output == input (pure dry)
        let mut node = FlangerNode::new();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Warm up so the mix smoother converges from 0.5 to 0.0
        for _ in 0..5 {
            let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.5),
                DataValue::Control(0.5),
                DataValue::Control(0.5),
                DataValue::Control(0.0), // mix = 0 → pure dry
            ]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
        let dry_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.0), // mix = 0 → pure dry
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };

        for (i, (&d, &w)) in dry_copy.iter().zip(out_buf.as_raw().iter()).enumerate() {
            assert!(
                (d - w).abs() < 0.01,
                "Zero mix should passthrough at sample {i}: dry={d}, wet={w}"
            );
        }
    }

    #[test]
    fn test_flanger_feedback_increases_tail() {
        // Higher feedback should produce a longer tail (more echo repetitions).
        let mut node_low = FlangerNode::new();
        node_low.feedback = 0.1;
        let tail_low = node_low.tail_samples_impl();

        let mut node_high = FlangerNode::new();
        node_high.feedback = 0.95;
        let tail_high = node_high.tail_samples_impl();

        assert!(
            tail_high > tail_low,
            "Higher feedback tail ({tail_high}) should exceed lower ({tail_low})"
        );
    }

    #[test]
    fn test_flanger_reset_clears_state() {
        let mut node = FlangerNode::new();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Fill state
        for _ in 0..5 {
            let in_buf = crate::test_utils::sine_buffer(&mut pool, 1000.0, FRAMES, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.5),
                DataValue::Control(0.5),
                DataValue::Control(0.5),
                DataValue::Control(0.5),
            ]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        node.reset_impl();
        assert_eq!(node.write_cursor, 0);
        assert_eq!(node.phase, 0.0);
        assert!(
            node.buffer.iter().all(|&s| s == 0.0),
            "Buffer should be zeroed after reset"
        );
    }

    #[test]
    fn test_flanger_zero_length_buffer() {
        let mut node = FlangerNode::new();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let in_buf = pool.get_audio_buffer_zeroed(0, 1);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
        ]);
        let _out = node.process_buffer(batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_flanger_max_feedback_no_blowup() {
        let mut node = FlangerNode::new();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Process several blocks with max feedback and a signal
        for _ in 0..20 {
            let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.5),  // rate
                DataValue::Control(1.0),  // depth max
                DataValue::Control(0.99), // feedback at max
                DataValue::Control(0.5),  // mix
            ]);
            let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio output");
            };

            for &sample in out_buf.as_raw() {
                assert!(
                    sample.is_finite(),
                    "Flanger with max feedback should not produce NaN/Inf, got {sample}"
                );
            }
        }
    }

    #[test]
    fn test_flanger_zero_feedback_no_tail() {
        let mut node = FlangerNode::new();
        node.feedback = 0.0;
        let tail = node.tail_samples_impl();
        // Zero feedback → tail is just the raw delay length
        let expected = ((0.001 + 0.004 * node.depth) * node.sample_rate) as u32;
        assert_eq!(
            tail, expected,
            "Zero feedback tail should equal delay length"
        );
    }

    #[test]
    fn test_flanger_zero_depth() {
        let mut node = FlangerNode::new();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // With zero depth the delay is fixed at base_delay
        let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5), // rate
            DataValue::Control(0.0), // depth = 0 (no modulation)
            DataValue::Control(0.5), // feedback
            DataValue::Control(0.5), // mix
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };

        for &sample in out_buf.as_raw() {
            assert!(
                sample.is_finite(),
                "Flanger with zero depth should produce finite output, got {sample}"
            );
        }
    }

    #[test]
    fn test_flanger_high_sample_count_stability() {
        let mut node = FlangerNode::new();
        let mut pool = AudioBufferPool::new();
        pool.set_expansion_policy(true);
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);
        let high_frames = 4096;

        let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, high_frames, SAMPLE_RATE);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(2.0),  // rate fast
            DataValue::Control(1.0),  // depth max
            DataValue::Control(0.95), // feedback high
            DataValue::Control(0.5),  // mix
        ]);
        let out = node.process_buffer(batch, high_frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };

        for &sample in out_buf.as_raw() {
            assert!(
                sample.is_finite(),
                "Flanger with high sample count should remain finite, got {sample}"
            );
        }
    }

    #[test]
    fn test_flanger_sanitizes_nan_and_inf_at_full_wet_mix() {
        let mut node = FlangerNode::new();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

        let mut bad_buf = pool.get_audio_buffer_zeroed(FRAMES, 2);
        for (idx, s) in bad_buf.as_raw_mut().iter_mut().enumerate() {
            *s = match idx % 4 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                2 => f32::NEG_INFINITY,
                _ => 0.4,
            };
        }
        let bad_batch = DataBatch::new(alloc::vec![
            DataValue::Audio(bad_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.7),
            DataValue::Control(1.0), // mix = 1.0: NaN * (1 - 1) must NOT escape
        ]);
        let bad_out = node.process_buffer(bad_batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = bad_out.get(0) else {
            panic!("Expected audio output");
        };
        assert!(
            out_buf.as_raw().iter().all(|s| s.is_finite()),
            "Flanger must sanitize NaN/Inf inputs even at mix=1.0"
        );
        bad_out.return_to_pool(&mut pool);

        let mut clean_in = pool.get_audio_buffer_zeroed(FRAMES, 2);
        clean_in.as_raw_mut().fill(0.5);
        let clean_batch = DataBatch::new(alloc::vec![
            DataValue::Audio(clean_in),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
        ]);
        let clean_out = node.process_buffer(clean_batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(clean_buf)) = clean_out.get(0) else {
            panic!("Expected clean audio output");
        };
        assert!(
            clean_buf.as_raw().iter().all(|s| s.is_finite()),
            "Delay line must stay unpoisoned after NaN/Inf block"
        );
        clean_out.return_to_pool(&mut pool);
    }
}
