use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    fast_math::ext::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

/// Maximum number of channels for pre-allocated per-channel delay lines.
#[cfg(not(target_os = "none"))]
const MAX_CHANNELS: usize = 16;
/// Bare-metal stereo channel cap for per-channel comb delay lines.
#[cfg(target_os = "none")]
const MAX_CHANNELS: usize = 2;
/// Default power-of-two delay-line length (in frames) per channel (`~11.7 Hz` at `48 kHz`).
const DEFAULT_MAX_DELAY: usize = 4096;
/// Upper bound on host delay-line length (covers `20 Hz` up to `384 kHz`).
#[cfg(not(target_os = "none"))]
const UPPER_MAX_DELAY: usize = 32_768;
/// Lowest comb tuning frequency (Hz); bounds the delay length.
const MIN_FREQ: f32 = 20.0;
/// Highest comb tuning frequency (Hz).
const MAX_FREQ: f32 = 8000.0;
/// Feedback is clamped to keep the recursive path strictly stable.
const MAX_FEEDBACK: f32 = 0.95;
/// Smoothly releases feedforward notch cancellation as `|feedback|` rises (`|fb| >= 0.20` -> pure resonator peaks at `k * freq`).
const FEEDBACK_NOTCH_RELEASE: f32 = 5.0;

/// Computes the power-of-two per-channel delay buffer length reaching [`MIN_FREQ`] at `sr`.
#[inline]
#[must_use]
fn comb_delay_len_for_sr(sample_rate: f32) -> usize {
    #[cfg(target_os = "none")]
    {
        debug_assert!(sample_rate >= 0.0 || !sample_rate.is_finite());
        DEFAULT_MAX_DELAY
    }
    #[cfg(not(target_os = "none"))]
    {
        let sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        let min_frames = (libm::ceilf(sr / MIN_FREQ) as usize).saturating_add(4);
        min_frames
            .next_power_of_two()
            .clamp(DEFAULT_MAX_DELAY, UPPER_MAX_DELAY)
    }
}

/// A tunable comb filter.
///
/// Implements a universal (feedforward + feedback) comb around an integer
/// delay `D = round(sample_rate / freq)`:
///
/// ```text
///   xh[n] = x[n] + feedback * xh[n-D]
///   wet   = xh[n] - depth * xh[n-D]
///   y[n]  = (1-mix) * x[n] + mix * wet
/// ```
///
/// With `feedback = 0, depth = 1` the transfer function is `1 - z^-D`, which
/// places evenly spaced spectral **notches** at integer multiples of
/// `freq = sample_rate / D`. Positive `feedback` adds resonant peaks at those
/// same multiples, giving the classic metallic/flanger-adjacent comb tone.
#[audio_node]
#[node(name = "Comb", doc = "docs/modules/comb.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    freq(
        Control,
        Audio,
        min = 20.0,
        max = 8000.0,
        default = 220.0,
        unit = "Hz",
        doc = "Comb tuning frequency; notches/peaks land at its integer multiples"
    ),
    feedback(
        Control,
        Audio,
        min = -0.95,
        max = 0.95,
        default = 0.0,
        doc = "Recursive feedback; positive values create resonant peaks"
    ),
    depth(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 1.0,
        doc = "Feedforward notch depth (1.0 = full nulls)"
    ),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 1.0,
        doc = "Dry/wet blend"
    )
)]
#[outputs(out(Audio, required, doc = "Audio output"))]
#[derive(Debug)]
pub struct CombNode {
    /// Active sample rate in Hz for accurate delay and tail sizing.
    pub sample_rate: f32,
    /// Per-channel circular delay lines holding the post-feedback signal `xh`.
    pub delay: Vec<Vec<f32>>,
    /// Per-channel write cursor into `delay`.
    pub write_pos: Vec<usize>,
    pub smoothed_freq: f32,
    pub smoothed_feedback: f32,
    pub smoothed_depth: f32,
    pub smoothed_mix: f32,
    pub smoother_initialized: bool,
}

impl Default for CombNode {
    fn default() -> Self {
        Self {
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            delay: vec![vec![0.0; DEFAULT_MAX_DELAY]; MAX_CHANNELS],
            write_pos: vec![0; MAX_CHANNELS],
            freq: 220.0,
            feedback: 0.0,
            depth: 1.0,
            mix: 1.0,
            smoothed_freq: 220.0,
            smoothed_feedback: 0.0,
            smoothed_depth: 1.0,
            smoothed_mix: 1.0,
            smoother_initialized: false,
        }
    }
}

impl CombNode {
    /// Pre-allocates power-of-two per-channel delay buffers for `sample_rate` across all
    /// `MAX_CHANNELS` slots so steady-state `process()` performs zero heap allocations.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate);
        self.sample_rate = sr;
        let delay_len = comb_delay_len_for_sr(sr);
        if self.delay.len() < MAX_CHANNELS {
            self.delay
                .resize_with(MAX_CHANNELS, || vec![0.0; delay_len]);
        }
        for line in &mut self.delay {
            if line.len() == delay_len {
                line.fill(0.0);
            } else {
                line.resize(delay_len, 0.0);
            }
        }
        if self.write_pos.len() < MAX_CHANNELS {
            self.write_pos.resize(MAX_CHANNELS, 0);
        } else {
            self.write_pos.fill(0);
        }
        self.smoother_initialized = false;
    }

    pub fn reset_impl(&mut self) {
        for line in &mut self.delay {
            line.fill(0.0);
        }
        self.write_pos.fill(0);
        self.smoother_initialized = false;
    }

    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        if self.mix <= 0.0 {
            return 0;
        }
        let sr = if self.sample_rate.is_finite() && self.sample_rate > 0.0 {
            self.sample_rate
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        let freq = self.freq.clamp(MIN_FREQ, MAX_FREQ);
        let max_delay = self
            .delay
            .first()
            .map_or(DEFAULT_MAX_DELAY, Vec::len)
            .max(4);
        let delay_samples = (sr / freq).fast_round().clamp(1.0, (max_delay - 2) as f32) as u32;
        let fb = self.feedback.abs().clamp(0.0, MAX_FEEDBACK);
        if fb <= 0.001 {
            return if self.depth > 0.0 { delay_samples } else { 0 };
        }
        let mut gain = 1.0_f32;
        let mut reps = 1_u32;
        while gain > 0.001 && reps < 10_000 {
            gain *= fb;
            reps += 1;
        }
        delay_samples.saturating_mul(reps)
    }

    pub(crate) fn process(
        &mut self,
        inputs: CombNodeInputs,
        outputs: &mut CombNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();

        let mut audio_buf = inputs
            .input
            .unwrap_or_zeroed(frames, context.channels, pool);

        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        let channels = context
            .channels
            .min(self.delay.len())
            .min(self.write_pos.len());
        let delay_len = self.delay.first().map_or(0, Vec::len);
        if channels == 0 || delay_len < 4 || !delay_len.is_power_of_two() {
            outputs.set_out(audio_buf, pool);
            return;
        }
        let delay_mask = delay_len - 1;

        let sr = crate::fast_math::sample_rate_f32(context.sample_rate).max(1000.0);
        self.sample_rate = sr;
        let smooth_alpha = (1.0 - crate::fast_math::fast_exp(-1.0 / (0.002 * sr))).clamp(0.0, 1.0);
        self.freq = inputs.freq.base().clamp(MIN_FREQ, MAX_FREQ);
        self.feedback = inputs.feedback.base().clamp(-MAX_FEEDBACK, MAX_FEEDBACK);
        self.depth = inputs.depth.base().clamp(0.0, 1.0);
        self.mix = inputs.mix.base().clamp(0.0, 1.0);

        if !self.smoother_initialized {
            self.smoothed_freq = inputs.freq.at(0).clamp(MIN_FREQ, MAX_FREQ);
            self.smoothed_feedback = inputs.feedback.at(0).clamp(-MAX_FEEDBACK, MAX_FEEDBACK);
            self.smoothed_depth = inputs.depth.at(0).clamp(0.0, 1.0);
            self.smoothed_mix = inputs.mix.at(0).clamp(0.0, 1.0);
            self.smoother_initialized = true;
        }

        for (i, frame) in audio_buf.frames_iter_mut().enumerate() {
            let target_freq = inputs.freq.at(i).clamp(MIN_FREQ, MAX_FREQ);
            let target_feedback = inputs.feedback.at(i).clamp(-MAX_FEEDBACK, MAX_FEEDBACK);
            let target_depth = inputs.depth.at(i).clamp(0.0, 1.0);
            let target_mix = inputs.mix.at(i).clamp(0.0, 1.0);

            self.smoothed_freq += smooth_alpha * (target_freq - self.smoothed_freq);
            self.smoothed_feedback += smooth_alpha * (target_feedback - self.smoothed_feedback);
            self.smoothed_depth += smooth_alpha * (target_depth - self.smoothed_depth);
            self.smoothed_mix += smooth_alpha * (target_mix - self.smoothed_mix);

            let freq = self.smoothed_freq;
            let feedback = self.smoothed_feedback;
            let depth = self.smoothed_depth;
            let mix = self.smoothed_mix;
            let delay_samples = (sr / freq).clamp(1.0, (delay_len - 2) as f32);
            let delay_int = delay_samples.fast_floor() as usize;
            let frac = delay_samples - (delay_int as f32);

            for (ch, sample) in frame.iter_mut().enumerate() {
                if ch >= channels {
                    break;
                }
                let raw_in = *sample;
                let x = if raw_in.is_finite() { raw_in } else { 0.0 };

                let wp = self.write_pos[ch] & delay_mask;
                let rp0 = (wp + delay_len - delay_int) & delay_mask;
                let rp1 = (wp + delay_len - delay_int - 1) & delay_mask;
                let line = &mut self.delay[ch];
                let raw_delayed = line[rp0] * (1.0 - frac) + line[rp1] * frac;
                let delayed = if raw_delayed.is_finite() {
                    raw_delayed
                } else {
                    0.0
                };

                let xh = x + feedback * delayed;
                let xh_safe = if xh.is_finite() { xh } else { 0.0 };
                line[wp] = xh_safe;
                self.write_pos[ch] = (wp + 1) & delay_mask;

                let eff_depth = depth * (1.0 - FEEDBACK_NOTCH_RELEASE * feedback.abs()).max(0.0);
                let wet = xh_safe - eff_depth * delayed;
                let out = x * (1.0 - mix) + wet * mix;
                *sample = if out.is_finite() { out } else { 0.0 };
            }
        }

        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    /// Drive a fresh comb (feedforward-notch config) with a continuous sine at
    /// `freq_hz` and return the RMS of the settled last block.
    fn comb_rms_at(freq_hz: f32, comb_freq: f32, sample_rate: f32) -> f32 {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let block = 512;
        let num_blocks = 6;
        let mut node = CombNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: f64::from(sample_rate),
            ..ProcessContext::default()
        };

        let mut phase = 0usize;
        let mut last: alloc::vec::Vec<f32> = alloc::vec::Vec::new();
        for _ in 0..num_blocks {
            let mut in_buf = pool.get_audio_buffer(block, 1);
            for i in 0..block {
                let t = phase as f32 / sample_rate;
                in_buf.as_raw_mut()[i] = (core::f32::consts::TAU * freq_hz * t).sin();
                phase += 1;
            }
            let batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(comb_freq), // freq
                DataValue::Control(0.0),       // feedback (pure feedforward)
                DataValue::Control(1.0),       // depth (full notch)
                DataValue::Control(1.0),       // mix (fully wet)
            ]);
            let out = node.process_buffer(batch, block, &mut pool, &ctx);
            let Some(DataValue::Audio(b)) = out.get(0) else {
                panic!("Expected audio buffer")
            };
            last = b.as_raw().to_vec();
        }

        crate::buffer_pool::set_allow_pool_expansion(false);

        let sum_sq: f32 = last.iter().map(|s| s * s).sum();
        (sum_sq / last.len() as f32).sqrt()
    }

    /// The feedforward comb `1 - z^-D` must null its tuning frequency and its
    /// integer multiples while passing the frequencies half-way between them.
    #[test]
    fn test_comb_notches_at_multiples_of_tuning() {
        let sample_rate = 48000.0;
        // 480 Hz -> D = 100 exactly, so notches are precisely at 480/960/... Hz.
        let comb_freq = 480.0;

        let notch_f0 = comb_rms_at(480.0, comb_freq, sample_rate);
        let notch_2f0 = comb_rms_at(960.0, comb_freq, sample_rate);
        let peak_half = comb_rms_at(240.0, comb_freq, sample_rate);

        // Half-way frequency sits on a comb peak and should pass with large gain.
        assert!(
            peak_half > 0.6,
            "Frequency between notches should pass, got RMS {peak_half}"
        );
        // The tuning frequency and its 2nd multiple must be deeply attenuated.
        assert!(
            notch_f0 < 0.1 * peak_half,
            "Tuning frequency should be notched: notch {notch_f0} vs peak {peak_half}"
        );
        assert!(
            notch_2f0 < 0.1 * peak_half,
            "2nd multiple should be notched: notch {notch_2f0} vs peak {peak_half}"
        );
    }

    #[test]
    fn test_comb_silence_passthrough() {
        let mut node = CombNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 48000.0,
            ..ProcessContext::default()
        };
        let in_buf = pool.get_audio_buffer_zeroed(64, 1);
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(220.0),
            DataValue::Control(0.5),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
        ]);
        let out = node.process_buffer(batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(b)) = out.get(0) else {
            panic!("Expected audio buffer")
        };
        for &s in b.as_raw() {
            assert!(s.abs() < f32::EPSILON, "Silence in -> silence out, got {s}");
        }
    }

    #[test]
    fn test_comb_zero_frames() {
        let mut node = CombNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 48000.0,
            ..ProcessContext::default()
        };
        let in_buf = pool.get_audio_buffer_zeroed(0, 1);
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(220.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
        ]);
        node.process_buffer(batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_sq_fx_comb_positive_feedback_creates_resonant_peaks_at_tuning_multiples() {
        const SR_HZ: f32 = 48_000.0;
        const F0_HZ: f32 = 174.6;
        const FEEDBACK: f32 = 0.46;
        const DEFAULT_DEPTH: f32 = 1.0;
        const BLOCK: usize = 512;
        const BLOCKS: usize = 10;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let measure_rms = |test_hz: f32| -> f32 {
            let mut node = CombNode::default();
            node.activate_impl(f64::from(SR_HZ), BLOCK);
            let mut pool = AudioBufferPool::new();
            let ctx = ProcessContext {
                channels: 1,
                sample_rate: f64::from(SR_HZ),
                ..ProcessContext::default()
            };
            let mut last = alloc::vec::Vec::new();
            for blk in 0..BLOCKS {
                let mut in_buf = pool.get_audio_buffer(BLOCK, 1);
                for (i, slot) in in_buf.as_raw_mut().iter_mut().enumerate() {
                    let t = ((blk * BLOCK + i) as f32) / SR_HZ;
                    *slot = libm::sinf(core::f32::consts::TAU * test_hz * t);
                }
                let batch = DataBatch::new(vec![
                    DataValue::Audio(in_buf),
                    DataValue::Control(F0_HZ),
                    DataValue::Control(FEEDBACK),
                    DataValue::Control(DEFAULT_DEPTH),
                    DataValue::Control(1.0),
                ]);
                let out = node.process_buffer(batch, BLOCK, &mut pool, &ctx);
                if blk + 1 == BLOCKS
                    && let Some(DataValue::Audio(b)) = out.get(0)
                {
                    last = b.as_raw().to_vec();
                }
                out.return_to_pool(&mut pool);
            }
            libm::sqrtf(last.iter().map(|s| s * s).sum::<f32>() / (last.len() as f32))
        };

        let rms_f0 = measure_rms(F0_HZ);
        let rms_2f0 = measure_rms(F0_HZ * 2.0);
        let rms_valley = measure_rms(F0_HZ * 1.5);
        crate::buffer_pool::set_allow_pool_expansion(false);

        assert!(
            rms_f0 > 1.15 && rms_2f0 > 1.15 && rms_f0 > rms_valley * 2.0,
            "Positive feedback must place resonant peaks at f0/2*f0 rather than nulling f0: rms_f0={rms_f0:.3}, rms_2f0={rms_2f0:.3}, valley={rms_valley:.3}"
        );

        let mut node_48k = CombNode {
            freq: 200.0,
            feedback: 0.5,
            ..CombNode::default()
        };
        node_48k.activate_impl(48_000.0, BLOCK);
        let mut node_96k = CombNode {
            freq: 200.0,
            feedback: 0.5,
            ..CombNode::default()
        };
        node_96k.activate_impl(96_000.0, BLOCK);
        assert!(
            node_96k.tail_samples_impl() >= node_48k.tail_samples_impl() * 2 - 8,
            "CombNode tail_samples_impl must scale with active sample_rate: 48k={}, 96k={}",
            node_48k.tail_samples_impl(),
            node_96k.tail_samples_impl()
        );
    }
}
