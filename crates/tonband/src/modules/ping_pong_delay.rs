use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    fast_math::{FastMathExt, ext::MissingFloatExt},
    graph::{AudioBufferExt, AudioBufferPool, GraphParameterSmoother, ProcessContext},
};

/// Maximum delay time in seconds supported by the ping-pong delay.
const MAX_DELAY_SECONDS: f32 = 2.0;
/// Minimum delay time in seconds supported by the ping-pong delay.
const MIN_DELAY_SECONDS: f32 = 0.01;
/// Maximum pre-allocated sample rate in Hz to avoid real-time buffer resizing.
const MAX_PREALLOC_SAMPLE_RATE: f32 = 96_000.0;
/// Extra sample margin for 4-point cubic Hermite interpolation.
const HERMITE_MARGIN_SAMPLES: usize = 4;
/// Default delay time in seconds.
const DEFAULT_TIME_SECONDS: f32 = 0.3;
/// Default feedback gain.
const DEFAULT_FEEDBACK: f32 = 0.5;
/// Maximum feedback gain for stability.
const MAX_FEEDBACK: f32 = 0.99;
/// Default dry/wet mix.
const DEFAULT_MIX: f32 = 0.5;
/// Default high-frequency feedback damping.
const DEFAULT_DAMPING: f32 = 0.4;
/// Feedback loop high-pass cutoff frequency in Hz to prevent low-end mud buildup.
const FB_HP_CUTOFF_HZ: f32 = 110.0;
/// Feedback loop low-pass cutoff frequency in Hz when `damping = 0.0` (bright).
const FB_LP_MAX_CUTOFF_HZ: f32 = 16_000.0;
/// Feedback loop low-pass cutoff frequency in Hz when `damping = 1.0` (dark tape echo).
const FB_LP_MIN_CUTOFF_HZ: f32 = 750.0;
/// Minimum one-pole filter coefficient clamp.
const MIN_FILTER_COEFF: f32 = 0.005;
/// Maximum one-pole filter coefficient clamp.
const MAX_FILTER_COEFF: f32 = 0.995;
/// Minimum delay in samples for safe cubic Hermite read.
const MIN_DELAY_SAMPLES: f32 = 2.0;
/// Trailing sample margin reserved at end of circular buffer for Hermite interpolation.
const HERMITE_READ_TAIL_MARGIN: usize = 3;
/// Cubic Hermite interpolation constant 0.5.
const HERMITE_C_HALF: f32 = 0.5;
/// Cubic Hermite interpolation constant 1.5.
const HERMITE_C_ONE_HALF: f32 = 1.5;
/// Cubic Hermite interpolation constant 2.0.
const HERMITE_C_TWO: f32 = 2.0;
/// Cubic Hermite interpolation constant 2.5.
const HERMITE_C_TWO_HALF: f32 = 2.5;
/// Linear amplitude threshold (-60 dB) for delay tail completion.
const TAIL_SILENCE_THRESHOLD: f32 = 0.001;
/// Natural log of `1000` (`ln(10^3)`) used to compute `-60 dB` feedback tail repetitions.
const LN_1000_F32: f32 = 6.907_755_4;
/// Upper bound on echo repetitions when computing tail length.
const MAX_TAIL_REPETITIONS: u32 = 10_000;

/// Compute the required buffer length for a given sample rate.
/// Adds a small margin (+4) for safe cubic Hermite interpolation.
#[inline]
#[must_use]
fn required_buffer_len(sample_rate: f32) -> usize {
    (MAX_DELAY_SECONDS * sample_rate) as usize + HERMITE_MARGIN_SAMPLES
}

/// Sanitizes a sample so non-finite values (`NaN`, `Inf`) become `0.0`.
#[inline]
#[must_use]
const fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

/// Stereo ping-pong delay that bounces echoes between left and right channels.
#[audio_node]
#[node(
    name = "Ping Pong Delay",
    doc = "docs/modules/ping_pong_delay.md",
    bypassable
)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    time(
        Control,
        Audio,
        min = 0.01,
        max = 2.0,
        default = 0.3,
        unit = "s",
        doc = "Delay time (seconds)"
    ),
    feedback(
        Control,
        Audio,
        min = 0.0,
        max = 0.99,
        default = 0.5,
        doc = "Feedback amount"
    ),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Dry/Wet mix"
    ),
    damping(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.4,
        doc = "High-frequency feedback damping (0=bright, 1=dark)"
    )
)]
#[outputs(out(Audio, required, doc = "Audio output"))]
#[derive(Debug)]
pub struct PingPongDelayNode {
    pub sample_rate: f32,
    pub buffer_l: Vec<f32>,
    pub buffer_r: Vec<f32>,
    pub write_cursor: usize,
    pub time_smoother: GraphParameterSmoother,
    pub feedback_smoother: GraphParameterSmoother,
    pub mix_smoother: GraphParameterSmoother,
    pub first_process: bool,
    pub fb_hp_prev_in_l: f32,
    pub fb_hp_prev_out_l: f32,
    pub fb_lp_state_l: f32,
    pub fb_hp_prev_in_r: f32,
    pub fb_hp_prev_out_r: f32,
    pub fb_lp_state_r: f32,
}

impl Default for PingPongDelayNode {
    fn default() -> Self {
        let default_sr = crate::constants::DEFAULT_SAMPLE_RATE;
        let prealloc_len = required_buffer_len(MAX_PREALLOC_SAMPLE_RATE);
        Self {
            sample_rate: default_sr,
            buffer_l: vec![0.0; prealloc_len],
            buffer_r: vec![0.0; prealloc_len],
            write_cursor: 0,
            time: DEFAULT_TIME_SECONDS,
            feedback: DEFAULT_FEEDBACK,
            mix: DEFAULT_MIX,
            damping: DEFAULT_DAMPING,
            time_smoother: GraphParameterSmoother::new(DEFAULT_TIME_SECONDS),
            feedback_smoother: GraphParameterSmoother::new(DEFAULT_FEEDBACK),
            mix_smoother: GraphParameterSmoother::new(DEFAULT_MIX),
            first_process: true,
            fb_hp_prev_in_l: 0.0,
            fb_hp_prev_out_l: 0.0,
            fb_lp_state_l: 0.0,
            fb_hp_prev_in_r: 0.0,
            fb_hp_prev_out_r: 0.0,
            fb_lp_state_r: 0.0,
        }
    }
}

impl PingPongDelayNode {
    /// Pre-allocates delay buffers when the audio graph is activated.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::positive_f64_to_f32(sample_rate);
        if sr > 0.0 {
            self.sample_rate = sr;
        }
        self.ensure_buffer_size();
    }

    /// Ensures delay buffers are large enough for the current sample rate.
    fn ensure_buffer_size(&mut self) {
        let needed = required_buffer_len(self.sample_rate);
        if self.buffer_l.len() < needed {
            self.buffer_l.resize(needed, 0.0);
        }
        if self.buffer_r.len() < needed {
            self.buffer_r.resize(needed, 0.0);
        }
    }

    /// Returns the number of samples the ping-pong delay tail continues producing
    /// output after input goes silent, based on delay time and feedback.
    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        let delay_samples = (self.time * self.sample_rate) as u32;
        if delay_samples == 0 {
            return 0;
        }
        let fb = self.feedback.clamp(0.0, MAX_FEEDBACK);
        if fb <= TAIL_SILENCE_THRESHOLD {
            return delay_samples;
        }
        let reps = crate::fast_math::ceil_f32(-LN_1000_F32 / crate::fast_math::ln_exact_f32(fb));
        let reps_u32 = if reps.is_finite() && reps > 0.0 {
            (reps as u32).min(MAX_TAIL_REPETITIONS)
        } else {
            MAX_TAIL_REPETITIONS
        };
        delay_samples.saturating_mul(reps_u32)
    }

    /// Resets all internal DSP state without changing parameter values.
    pub fn reset_impl(&mut self) {
        self.buffer_l.fill(0.0);
        self.buffer_r.fill(0.0);
        self.write_cursor = 0;
        self.time_smoother.reset(self.time);
        self.feedback_smoother.reset(self.feedback);
        self.mix_smoother.reset(self.mix);
        self.first_process = true;
        self.fb_hp_prev_in_l = 0.0;
        self.fb_hp_prev_out_l = 0.0;
        self.fb_lp_state_l = 0.0;
        self.fb_hp_prev_in_r = 0.0;
        self.fb_hp_prev_out_r = 0.0;
        self.fb_lp_state_r = 0.0;
    }

    /// Cubic Hermite interpolation for reading stereo `(delayed_l, delayed_r)` at integer offset
    /// `d_int` and precomputed 4-tap Hermite weights `[hm1, h0, h1, h2]` from circular buffers.
    #[inline(always)]
    #[must_use]
    fn hermite_read_stereo_precomputed(
        buffer_l: &[f32],
        buffer_r: &[f32],
        write_cursor: usize,
        d_int: usize,
        weights: [f32; 4],
        is_integer_delay: bool,
        buf_len: usize,
    ) -> (f32, f32) {
        let idx = if write_cursor >= d_int {
            write_cursor - d_int
        } else {
            write_cursor + buf_len - d_int
        };
        if is_integer_delay {
            return (buffer_l[idx], buffer_r[idx]);
        }
        let [hm1, h0, h1, h2] = weights;
        if idx > 0 && idx + 2 < buf_len {
            let wl = &buffer_l[idx - 1..idx + 3];
            let wr = &buffer_r[idx - 1..idx + 3];
            (
                hm1.fast_mul_add(
                    wl[0],
                    h0.fast_mul_add(wl[1], h1.fast_mul_add(wl[2], h2 * wl[3])),
                ),
                hm1.fast_mul_add(
                    wr[0],
                    h0.fast_mul_add(wr[1], h1.fast_mul_add(wr[2], h2 * wr[3])),
                ),
            )
        } else {
            let i0 = if idx == 0 { buf_len - 1 } else { idx - 1 };
            let i2 = if idx + 1 >= buf_len { 0 } else { idx + 1 };
            let i3 = if i2 + 1 >= buf_len { 0 } else { i2 + 1 };
            (
                hm1.fast_mul_add(
                    buffer_l[i0],
                    h0.fast_mul_add(
                        buffer_l[idx],
                        h1.fast_mul_add(buffer_l[i2], h2 * buffer_l[i3]),
                    ),
                ),
                hm1.fast_mul_add(
                    buffer_r[i0],
                    h0.fast_mul_add(
                        buffer_r[idx],
                        h1.fast_mul_add(buffer_r[i2], h2 * buffer_r[i3]),
                    ),
                ),
            )
        }
    }

    #[inline(always)]
    #[must_use]
    fn compute_hermite_delay_params(
        delay_samples_f: f32,
        buf_len: usize,
    ) -> (usize, [f32; 4], bool) {
        let d_floor = (delay_samples_f as usize).min(buf_len.saturating_sub(2));
        let rem = delay_samples_f - d_floor as f32;
        if rem <= 1e-6 {
            return (d_floor, [0.0, 1.0, 0.0, 0.0], true);
        }
        let d_int = (d_floor + 1).min(buf_len.saturating_sub(1));
        let f = 1.0 - rem;
        let f2 = f * f;
        let weights = [
            f * (f * (1.0 - HERMITE_C_HALF * f) - HERMITE_C_HALF),
            f2 * (HERMITE_C_ONE_HALF * f - HERMITE_C_TWO_HALF) + 1.0,
            f * (f * (HERMITE_C_TWO - HERMITE_C_ONE_HALF * f) + HERMITE_C_HALF),
            f2 * (HERMITE_C_HALF * f - HERMITE_C_HALF),
        ];
        (d_int, weights, false)
    }

    /// Computes sample-rate-invariant one-pole feedback filter coefficients
    /// `(hp_pole, lp_coeff)` from the current sample rate and `damping` in `[0.0, 1.0]`.
    #[inline]
    #[must_use]
    fn feedback_filter_coeffs(sample_rate: f32, damping: f32) -> (f32, f32) {
        let sr = sample_rate.max(1.0);
        let damp = damping.clamp(0.0, 1.0);
        let lp_cutoff_hz = FB_LP_MAX_CUTOFF_HZ
            * MissingFloatExt::powf(FB_LP_MIN_CUTOFF_HZ / FB_LP_MAX_CUTOFF_HZ, damp);
        let lp_coeff = (1.0 - (-core::f32::consts::TAU * lp_cutoff_hz / sr).exp())
            .clamp(MIN_FILTER_COEFF, MAX_FILTER_COEFF);
        let hp_pole = (-core::f32::consts::TAU * FB_HP_CUTOFF_HZ / sr)
            .exp()
            .clamp(MIN_FILTER_COEFF, MAX_FILTER_COEFF);
        (hp_pole, lp_coeff)
    }

    pub(crate) fn process(
        &mut self,
        inputs: PingPongDelayNodeInputs,
        outputs: &mut PingPongDelayNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        self.ensure_buffer_size();

        let mut audio_buf = inputs
            .input
            .unwrap_or_zeroed(frames, context.channels, pool);

        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        let sr = self.sample_rate;
        self.time = inputs
            .time
            .base()
            .clamp(MIN_DELAY_SECONDS, MAX_DELAY_SECONDS);
        self.feedback = inputs.feedback.base().clamp(0.0, MAX_FEEDBACK);
        self.mix = inputs.mix.base().clamp(0.0, 1.0);
        self.damping = inputs.damping.base().clamp(0.0, 1.0);

        self.time_smoother.set_sample_rate(sr);
        self.feedback_smoother.set_sample_rate(sr);
        self.mix_smoother.set_sample_rate(sr);

        if self.first_process {
            self.time_smoother.reset(self.time);
            self.feedback_smoother.reset(self.feedback);
            self.mix_smoother.reset(self.mix);
            self.first_process = false;
        } else {
            self.time_smoother.set_target(self.time);
            self.feedback_smoother.set_target(self.feedback);
            self.mix_smoother.set_target(self.mix);
        }

        let (mut hp_pole, mut lp_coeff) = Self::feedback_filter_coeffs(sr, self.damping);
        // Audio-rate ports are followed per sample; constant ports keep the block targets.
        let time_varies = !inputs.time.is_constant();
        let feedback_varies = !inputs.feedback.is_constant();
        let mix_varies = !inputs.mix.is_constant();
        let damping_varies = !inputs.damping.is_constant();
        let channels = context.channels;
        let out_raw = audio_buf.as_raw_mut();
        let buf_len = self.buffer_l.len().min(self.buffer_r.len());
        let max_delay_samples = (buf_len.saturating_sub(HERMITE_READ_TAIL_MARGIN)) as f32;
        let time_settled = !time_varies && self.time_smoother.is_settled();
        let settled_delay_params = if time_settled {
            let delay_samples_f =
                (self.time_smoother.current_value * sr).clamp(MIN_DELAY_SAMPLES, max_delay_samples);
            Some(Self::compute_hermite_delay_params(delay_samples_f, buf_len))
        } else {
            None
        };

        for i in 0..frames {
            if time_varies {
                self.time_smoother.set_target(
                    inputs
                        .time
                        .at(i)
                        .clamp(MIN_DELAY_SECONDS, MAX_DELAY_SECONDS),
                );
            }
            if feedback_varies {
                self.feedback_smoother
                    .set_target(inputs.feedback.at(i).clamp(0.0, MAX_FEEDBACK));
            }
            if mix_varies {
                self.mix_smoother
                    .set_target(inputs.mix.at(i).clamp(0.0, 1.0));
            }
            if damping_varies {
                (hp_pole, lp_coeff) =
                    Self::feedback_filter_coeffs(sr, inputs.damping.at(i).clamp(0.0, 1.0));
            }
            let time = self.time_smoother.next_value();
            let feedback = self.feedback_smoother.next_value();
            let mix = self.mix_smoother.next_value();

            let mono_in = if channels >= 2 {
                let l_idx = i * channels;
                let in_l = sanitize_sample(out_raw[l_idx]);
                let in_r = sanitize_sample(out_raw[l_idx + 1]);
                out_raw[l_idx] = in_l;
                out_raw[l_idx + 1] = in_r;
                f32::midpoint(in_l, in_r)
            } else if channels == 1 {
                let in_m = sanitize_sample(out_raw[i]);
                out_raw[i] = in_m;
                in_m
            } else {
                0.0
            };

            let (d_int, weights, is_int) = if let Some(p) = settled_delay_params {
                p
            } else {
                let delay_samples_f = (time * sr).clamp(MIN_DELAY_SAMPLES, max_delay_samples);
                Self::compute_hermite_delay_params(delay_samples_f, buf_len)
            };
            let (raw_delayed_l, raw_delayed_r) = Self::hermite_read_stereo_precomputed(
                &self.buffer_l,
                &self.buffer_r,
                self.write_cursor,
                d_int,
                weights,
                is_int,
                buf_len,
            );
            let delayed_l = sanitize_sample(raw_delayed_l);
            let delayed_r = sanitize_sample(raw_delayed_r);

            let hp_l =
                sanitize_sample(delayed_l - self.fb_hp_prev_in_l + hp_pole * self.fb_hp_prev_out_l);
            self.fb_hp_prev_in_l = delayed_l;
            self.fb_hp_prev_out_l = hp_l;
            self.fb_lp_state_l =
                sanitize_sample(self.fb_lp_state_l + lp_coeff * (hp_l - self.fb_lp_state_l));
            let fb_l = self.fb_lp_state_l;

            let hp_r =
                sanitize_sample(delayed_r - self.fb_hp_prev_in_r + hp_pole * self.fb_hp_prev_out_r);
            self.fb_hp_prev_in_r = delayed_r;
            self.fb_hp_prev_out_r = hp_r;
            self.fb_lp_state_r =
                sanitize_sample(self.fb_lp_state_r + lp_coeff * (hp_r - self.fb_lp_state_r));
            let fb_r = self.fb_lp_state_r;

            self.buffer_l[self.write_cursor] = sanitize_sample(mono_in + fb_r * feedback);
            self.buffer_r[self.write_cursor] = sanitize_sample(fb_l * feedback);

            let next_w = self.write_cursor + 1;
            self.write_cursor = if next_w >= buf_len { 0 } else { next_w };

            if channels >= 2 {
                let l_idx = i * channels;
                let dry_l = out_raw[l_idx];
                let dry_r = out_raw[l_idx + 1];
                out_raw[l_idx] = dry_l * (1.0 - mix) + delayed_l * mix;
                out_raw[l_idx + 1] = dry_r * (1.0 - mix) + delayed_r * mix;
            } else if channels == 1 {
                let dry = out_raw[i];
                let wet = f32::midpoint(delayed_l, delayed_r);
                out_raw[i] = dry * (1.0 - mix) + wet * mix;
            }
        }

        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

    const SAMPLE_RATE: f64 = 44100.0;
    const FRAMES: usize = 256;

    #[test]
    fn test_ping_pong_delay_transforms_audio() {
        let mut node = PingPongDelayNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

        // Warm up the delay buffers
        for _ in 0..5 {
            let in_buf =
                crate::test_utils::sine_buffer_with(&mut pool, 440.0, 1.0, FRAMES, 2, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.01),
                DataValue::Control(0.5),
                DataValue::Control(0.5),
            ]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        let in_buf =
            crate::test_utils::sine_buffer_with(&mut pool, 440.0, 1.0, FRAMES, 2, SAMPLE_RATE);
        let dry_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.01),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let diff_energy: f64 = dry_copy
            .iter()
            .zip(out_buf.as_raw().iter())
            .map(|(d, w)| (*d as f64 - *w as f64).powi(2))
            .sum();

        assert!(
            diff_energy > 0.01,
            "Ping-pong delay should modify the signal, diff_energy={diff_energy}"
        );
    }

    #[test]
    fn test_ping_pong_delay_silence_passthrough() {
        let mut node = PingPongDelayNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

        let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 2);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.3),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let max_abs = out_buf
            .as_raw()
            .iter()
            .fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(
            max_abs < 1e-6,
            "Silence input should produce near-silence, max_abs={max_abs}"
        );
    }

    #[test]
    fn test_ping_pong_delay_zero_frames() {
        let mut node = PingPongDelayNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

        let in_buf = pool.get_audio_buffer_zeroed(0, 2);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.3),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
        ]);
        // Must not panic
        node.process_buffer(batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_ping_pong_delay_reset_clears_state() {
        let mut node = PingPongDelayNode::default();
        node.buffer_l.fill(0.42);
        node.buffer_r.fill(0.42);
        node.write_cursor = 1000;

        node.reset_impl();

        assert!(node.buffer_l.iter().all(|&s| s == 0.0));
        assert!(node.buffer_r.iter().all(|&s| s == 0.0));
        assert_eq!(node.write_cursor, 0);
    }

    #[test]
    fn test_ping_pong_delay_alternates_left_and_right_bounces_from_first_block() {
        let mut node = PingPongDelayNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

        let total_frames = 2048;
        let delay_sec = 0.01_f32; // 441 samples at 44.1 kHz
        let mut in_buf = pool.get_audio_buffer_zeroed(total_frames, 2);
        in_buf.as_raw_mut()[0] = 1.0;
        in_buf.as_raw_mut()[1] = 1.0;

        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(delay_sec),
            DataValue::Control(0.7),
            DataValue::Control(1.0),
            DataValue::Control(0.2),
        ]);
        let out = node.process_buffer(batch, total_frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };
        let raw = out_buf.as_raw();

        // Tap 1 (~441 frames): should bounce to Left channel first, Right channel silent
        let tap1_l: f32 = (430..455).map(|f| raw[f * 2].abs()).sum();
        let tap1_r: f32 = (430..455).map(|f| raw[f * 2 + 1].abs()).sum();
        assert!(
            tap1_l > 0.4 && tap1_r < 0.05,
            "First tap should appear on Left channel without warmup delay: tap1_l={tap1_l}, tap1_r={tap1_r}"
        );

        // Tap 2 (~882 frames): should bounce to Right channel, Left channel near silent
        let tap2_l: f32 = (870..900).map(|f| raw[f * 2].abs()).sum();
        let tap2_r: f32 = (870..900).map(|f| raw[f * 2 + 1].abs()).sum();
        assert!(
            tap2_r > 0.2 && tap2_l < 0.05,
            "Second tap should bounce to Right channel: tap2_l={tap2_l}, tap2_r={tap2_r}"
        );
    }

    #[test]
    fn test_ping_pong_delay_sample_rate_invariant_damping_and_nan_recovery() {
        let measure_second_tap_ratio = |sr: f64| -> f32 {
            let mut node = PingPongDelayNode::default();
            let mut pool = AudioBufferPool::new();
            let ctx = crate::test_utils::make_context(2, sr);
            let delay_sec = 0.015_f32;
            let total_frames = (sr * 0.05) as usize;
            let burst_frames = (sr * 0.004) as usize;

            let mut in_buf = pool.get_audio_buffer_zeroed(total_frames, 2);
            let raw_in = in_buf.as_raw_mut();
            for f in 0..burst_frames {
                let phase = 2.0 * core::f32::consts::PI * 5000.0 * (f as f32) / (sr as f32);
                let sample = phase.sin();
                raw_in[f * 2] = sample;
                raw_in[f * 2 + 1] = sample;
            }
            // Inject a NaN sample after the burst to verify non-finite sanitization
            raw_in[burst_frames * 2] = f32::NAN;

            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(delay_sec),
                DataValue::Control(0.8),
                DataValue::Control(1.0),
                DataValue::Control(0.75),
            ]);
            let out = node.process_buffer(batch, total_frames, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio output");
            };
            let raw = out_buf.as_raw();
            assert!(
                raw.iter().all(|s| s.is_finite()),
                "Output must remain finite even when NaN is injected"
            );

            let tap1_start = (sr * 0.014) as usize;
            let tap1_end = (sr * 0.021) as usize;
            let tap2_start = (sr * 0.029) as usize;
            let tap2_end = (sr * 0.036) as usize;

            let tap1_rms = ((tap1_start..tap1_end)
                .map(|f| raw[f * 2].powi(2))
                .sum::<f32>()
                / (tap1_end - tap1_start) as f32)
                .sqrt();
            let tap2_rms = ((tap2_start..tap2_end)
                .map(|f| raw[f * 2 + 1].powi(2))
                .sum::<f32>()
                / (tap2_end - tap2_start) as f32)
                .sqrt();
            tap2_rms / tap1_rms.max(1e-6)
        };

        let ratio_44k = measure_second_tap_ratio(44_100.0);
        let ratio_96k = measure_second_tap_ratio(96_000.0);
        let rel_diff = (ratio_44k - ratio_96k).abs() / ratio_44k.max(1e-4);
        assert!(
            rel_diff < 0.20,
            "Feedback damping should be sample-rate invariant: ratio_44k={ratio_44k:.4}, ratio_96k={ratio_96k:.4}, rel_diff={rel_diff:.4}"
        );
    }
}
