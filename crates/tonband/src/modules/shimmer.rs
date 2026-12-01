use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use super::grain_delay::{
    DualGrainReader, GrainGeometry, advance_grain_phase, butterworth_lp4_coeffs,
    butterworth_lp4_step,
};
use crate::{
    fast_math::ext::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

/// Buffer size: 4 seconds at 96 kHz / 2 seconds at 192 kHz (shimmer needs long tails).
const BUFFER_SIZE: usize = if cfg!(target_os = "none") {
    22_050
} else {
    192_000 * 2
};

/// Prime-number base delay lengths for the 4 reverb taps (in samples).
const TAP_PRIMES: [usize; 4] = [1019, 2063, 3089, 4093];

/// Sample rate at which `TAP_PRIMES` were tuned; taps are rescaled from this rate.
const TAP_TUNING_SAMPLE_RATE: f32 = crate::constants::DEFAULT_SAMPLE_RATE;

/// Pitch ratio of the shimmer layer (one octave up).
const SHIMMER_PITCH_RATIO: f32 = 2.0;
/// Shimmer grain length in seconds (40 ms = 1920 samples at 48 kHz; half-grain 960 is
/// a common multiple of 32 and 48 samples).
pub const SHIMMER_GRAIN_SECONDS: f32 = 0.040;
/// Minimum shimmer grain length in samples.
const MIN_SHIMMER_GRAIN_SAMPLES: f32 = 256.0;
/// Index of the tap prime that sets the octave layer's base delay.
const OCTAVE_BASE_TAP: usize = 1;
/// Feedback weight of the summed diffused taps.
const REVERB_FEEDBACK_WEIGHT: f32 = 0.6;
/// Feedback weight of the octave layer.
const SHIMMER_FEEDBACK_WEIGHT: f32 = 0.4;
/// Output weight of the octave layer.
const SHIMMER_OUTPUT_WEIGHT: f32 = 0.3;
/// All-pass diffusion coefficient of each tap.
const TAP_DIFFUSION: f32 = 0.5;
/// Time constant (seconds) of the size/shimmer gain smoothers.
const GAIN_SMOOTH_SECONDS: f32 = 0.02;
/// Time constant (seconds) of the dry/wet mix smoother (fast enough to track audio-rate ramps).
const MIX_SMOOTH_SECONDS: f32 = 0.0015;
/// Minimum `size` value.
const MIN_SIZE: f32 = 0.1;
/// Maximum `size` value.
const MAX_SIZE: f32 = 0.999;
/// Cutoff frequency (Hz) of the 1-pole feedback DC blocker preventing regenerative DC buildup.
const FEEDBACK_DC_BLOCK_HZ: f32 = 20.0;

/// Crossfade length in seconds used when a reverb tap moves to a new delay.
pub const TAP_CROSSFADE_SECONDS: f32 = 0.02;
/// Smallest tap move (samples) that triggers a crossfade.
const TAP_MOVE_THRESHOLD_SAMPLES: f32 = 0.5;

/// A fixed reverb tap that never jumps: when its target delay moves it crossfades from
/// the old read position to the new one, so size/decay changes are click-free and free
/// of Doppler pitch sweeps.
#[derive(Debug, Clone, Copy, Default)]
pub struct CrossfadeTap {
    active_delay: f32,
    pending_delay: f32,
    /// Crossfade progress from `active_delay` to `pending_delay` (`0` = idle).
    fade: f32,
    fading: bool,
    primed: bool,
}

impl CrossfadeTap {
    /// Creates a tap that snaps to the first target it is read with.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            active_delay: 0.0,
            pending_delay: 0.0,
            fade: 0.0,
            fading: false,
            primed: false,
        }
    }

    /// Forgets the current position; the next read snaps to its target.
    pub const fn reset(&mut self) {
        self.primed = false;
        self.fading = false;
        self.fade = 0.0;
    }

    /// Reads the tap for `target_delay` samples. A move starts a crossfade lasting
    /// `1 / fade_step` samples; targets arriving mid-fade are taken up afterwards.
    pub fn read(&mut self, target_delay: f32, fade_step: f32, read_at: impl Fn(f32) -> f32) -> f32 {
        if !self.primed {
            self.active_delay = target_delay;
            self.primed = true;
        }
        if !self.fading && (target_delay - self.active_delay).abs() > TAP_MOVE_THRESHOLD_SAMPLES {
            self.pending_delay = target_delay;
            self.fade = 0.0;
            self.fading = true;
        }
        if !self.fading {
            return read_at(self.active_delay);
        }
        self.fade = (self.fade + fade_step).min(1.0);
        let out = read_at(self.active_delay) * (1.0 - self.fade)
            + read_at(self.pending_delay) * self.fade;
        if self.fade >= 1.0 {
            self.active_delay = self.pending_delay;
            self.fading = false;
        }
        out
    }
}

/// Octave-up shimmer grain length in samples for `sample_rate`, bounded by `buf_len`.
#[inline]
#[must_use]
pub fn shimmer_grain_len(sample_rate: f32, buf_len: usize) -> f32 {
    (SHIMMER_GRAIN_SECONDS * sample_rate).clamp(
        MIN_SHIMMER_GRAIN_SAMPLES,
        (buf_len / 4).max(MIN_SHIMMER_GRAIN_SAMPLES as usize) as f32,
    )
}

/// Shimmer reverb with pitched feedback and all-pass diffusion.
#[audio_node]
#[node(name = "Shimmer", doc = "docs/modules/shimmer.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    size(
        Control,
        Audio,
        min = 0.1,
        max = 0.999,
        default = 0.5,
        doc = "Reverb size / decay"
    ),
    shimmer(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Octave-up shimmer amount"
    ),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.3,
        doc = "Dry/Wet mix"
    )
)]
#[outputs(out(Audio, required, doc = "Audio output"))]
#[derive(Debug)]
pub struct ShimmerNode {
    pub sample_rate: f32,
    pub buffer: Vec<f32>,
    /// Bandlimited delay buffer (`< 0.21 * sr`) feeding the octave-up grain reader without Nyquist foldback.
    shimmer_buf: Vec<f32>,
    pub write_cursor: usize,
    /// Normalised grain phase of the octave layer (`[0, 1)`).
    pub phase: f32,
    pub diffusion: [f32; 4],
    /// 4th-order Butterworth TPT SVF state pre-filtering the octave-up buffer.
    shimmer_aa_state: [f32; 4],
    /// Feedback 1-pole DC blocker state (`x[n - 1]`, `y[n - 1]`).
    dc_prev_in: f32,
    dc_prev_out: f32,
    /// Crossfading reverb taps (tap delays follow `size`).
    pub taps: [CrossfadeTap; 4],
    /// Octave-up grain heads.
    pub grains: DualGrainReader,
    pub size_smoother: crate::dsp::ParameterSmoother,
    pub shimmer_smoother: crate::dsp::ParameterSmoother,
    pub mix_smoother: crate::dsp::ParameterSmoother,
    /// Whether the next `process` call snaps the smoothers to their targets.
    first_process: bool,
}

impl Default for ShimmerNode {
    fn default() -> Self {
        let default_sr = crate::constants::DEFAULT_SAMPLE_RATE;
        let smoother = |value: f32| {
            crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                value,
                GAIN_SMOOTH_SECONDS,
                default_sr,
            )
        };
        Self {
            sample_rate: default_sr,
            buffer: vec![0.0; BUFFER_SIZE],
            shimmer_buf: vec![0.0; BUFFER_SIZE],
            write_cursor: 0,
            phase: 0.0,
            diffusion: [0.0; 4],
            shimmer_aa_state: [0.0; 4],
            dc_prev_in: 0.0,
            dc_prev_out: 0.0,
            taps: [CrossfadeTap::new(); 4],
            grains: DualGrainReader::new(),
            size_smoother: smoother(0.5),
            shimmer_smoother: smoother(0.5),
            mix_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                0.3,
                MIX_SMOOTH_SECONDS,
                default_sr,
            ),
            first_process: true,
            size: 0.5,
            shimmer: 0.5,
            mix: 0.3,
        }
    }
}

impl ShimmerNode {
    /// Resets all internal DSP state without changing parameter values.
    pub fn reset_impl(&mut self) {
        self.buffer.fill(0.0);
        self.shimmer_buf.fill(0.0);
        self.write_cursor = 0;
        self.phase = 0.0;
        self.diffusion = [0.0; 4];
        self.shimmer_aa_state = [0.0; 4];
        self.dc_prev_in = 0.0;
        self.dc_prev_out = 0.0;
        for tap in &mut self.taps {
            tap.reset();
        }
        self.grains.reset();
        self.first_process = true;
    }

    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        if self.mix <= 0.0 {
            return 0;
        }
        let sr_scale = (self.sample_rate.max(1.0) / TAP_TUNING_SAMPLE_RATE).max(0.1);
        let size = self.size.clamp(MIN_SIZE, MAX_SIZE);
        let max_tap = ((TAP_PRIMES[3] as f32 * sr_scale * size) as u32).max(1);
        let mut gain = 1.0_f32;
        let mut reps = 1_u32;
        while gain > 0.001 && reps < 10_000 {
            gain *= size;
            reps += 1;
        }
        max_tap.saturating_mul(reps)
    }

    /// Reads a sample from the buffer using linear interpolation.
    #[inline]
    fn read_interpolated(buffer: &[f32], pos_f: f32) -> f32 {
        let buf_len = buffer.len();
        let pos_f = crate::dsp::rem_euclid_f32(pos_f, buf_len as f32);
        let idx_a = pos_f.fast_floor() as usize % buf_len;
        let idx_b = (idx_a + 1) % buf_len;
        let frac = pos_f - pos_f.fast_floor();
        buffer[idx_a] + frac * (buffer[idx_b] - buffer[idx_a])
    }

    /// Updates the smoother rates for `sample_rate` and snaps them on the first block.
    fn prepare_smoothers(&mut self, sample_rate: f32) {
        if (sample_rate - self.sample_rate).abs() > f32::EPSILON {
            self.sample_rate = sample_rate;
            for smoother in [&mut self.size_smoother, &mut self.shimmer_smoother] {
                smoother.set_alpha_from_time_constant_f32(GAIN_SMOOTH_SECONDS, sample_rate);
            }
            self.mix_smoother
                .set_alpha_from_time_constant_f32(MIX_SMOOTH_SECONDS, sample_rate);
        }
        if self.first_process {
            self.size_smoother.set_immediate(self.size);
            self.shimmer_smoother.set_immediate(self.shimmer);
            self.mix_smoother.set_immediate(self.mix);
            self.first_process = false;
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: ShimmerNodeInputs,
        outputs: &mut ShimmerNodeOutputsWriter,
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

        self.size = inputs.size.base().clamp(MIN_SIZE, MAX_SIZE);
        self.shimmer = inputs.shimmer.base().clamp(0.0, 1.0);
        self.mix = inputs.mix.base().clamp(0.0, 1.0);
        self.prepare_smoothers(crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0));

        let channels = context.channels;
        let out_raw = audio_buf.as_raw_mut();
        let buf_len = self.buffer.len();
        let sr_scale = self.sample_rate / TAP_TUNING_SAMPLE_RATE;
        let fade_step = 1.0 / (TAP_CROSSFADE_SECONDS * self.sample_rate).max(1.0);
        let grain_len = shimmer_grain_len(self.sample_rate, buf_len);
        let max_tap_delay = (buf_len / 2) as f32;
        let aa_coeffs = butterworth_lp4_coeffs(self.sample_rate, SHIMMER_PITCH_RATIO);
        let dc_r = libm::expf(-core::f32::consts::TAU * FEEDBACK_DC_BLOCK_HZ / self.sample_rate)
            .clamp(0.9, 0.9999);
        if self.shimmer_buf.len() != buf_len {
            self.shimmer_buf.resize(buf_len, 0.0);
        }

        for i in 0..frames {
            let size_target = inputs.size.at(i).clamp(MIN_SIZE, MAX_SIZE);
            self.size_smoother.set_target(size_target);
            self.shimmer_smoother
                .set_target(inputs.shimmer.at(i).clamp(0.0, 1.0));
            self.mix_smoother
                .set_target(inputs.mix.at(i).clamp(0.0, 1.0));
            let size = self.size_smoother.process();
            let shimmer_amt = self.shimmer_smoother.process();
            let mix = self.mix_smoother.process();

            let frame = out_raw.get(i * channels..(i + 1) * channels).unwrap_or(&[]);
            let input_mono = if frame.is_empty() {
                0.0
            } else {
                frame.iter().sum::<f32>() / frame.len() as f32
            };

            // Read 4 crossfading delay taps with HF-damping diffusion.
            let mut diff_vals = [0.0_f32; 4];
            let buffer = &self.buffer;
            let write_pos = self.write_cursor as f32;
            for (tap_i, &prime) in TAP_PRIMES.iter().enumerate() {
                let target = (prime as f32 * sr_scale * size_target).clamp(1.0, max_tap_delay);
                let tap_val = self.taps[tap_i].read(target, fade_step, |delay| {
                    Self::read_interpolated(buffer, write_pos - delay)
                });
                let diff_val =
                    tap_val * (1.0 - TAP_DIFFUSION) + self.diffusion[tap_i] * TAP_DIFFUSION;
                let diff_val = if diff_val.is_finite() { diff_val } else { 0.0 };
                self.diffusion[tap_i] = diff_val;
                diff_vals[tap_i] = diff_val;
            }

            // Octave-up layer: read pre-bandlimited shimmer buffer so > fs/4 harmonics never fold back.
            let octave = GrainGeometry {
                base_delay_samples: (TAP_PRIMES[OCTAVE_BASE_TAP] as f32 * sr_scale * size_target)
                    .clamp(1.0, max_tap_delay),
                pitch_ratio: SHIMMER_PITCH_RATIO,
                grain_len_samples: grain_len,
            };
            let shifted_sample =
                self.grains
                    .read(&self.shimmer_buf, self.write_cursor, self.phase, octave);

            // Combine reverb + shimmer feedback, DC-block regenerative feedback, and write back.
            let reverb_mono_sum = diff_vals.iter().sum::<f32>() / diff_vals.len() as f32;
            let raw_feedback = reverb_mono_sum * REVERB_FEEDBACK_WEIGHT
                + shifted_sample * shimmer_amt * SHIMMER_FEEDBACK_WEIGHT;
            let feedback_in = if raw_feedback.is_finite() {
                raw_feedback
            } else {
                0.0
            };
            let dc_blocked_fb = feedback_in - self.dc_prev_in + dc_r * self.dc_prev_out;
            self.dc_prev_in = feedback_in;
            self.dc_prev_out = if dc_blocked_fb.is_finite() {
                dc_blocked_fb
            } else {
                0.0
            };
            let next_val = input_mono + self.dc_prev_out * size;
            let clean_next = if next_val.is_finite() { next_val } else { 0.0 };
            self.buffer[self.write_cursor] = clean_next;
            let aa_next = butterworth_lp4_step(&mut self.shimmer_aa_state, clean_next, aa_coeffs);
            self.shimmer_buf[self.write_cursor] = if aa_next.is_finite() { aa_next } else { 0.0 };

            // Orthogonal 4-tap stereo diffusion matrix:
            // L receives (T0, T2) dominant; R receives (T1, T3) dominant
            let rev_l =
                diff_vals[0] * 0.4 + diff_vals[1] * 0.1 + diff_vals[2] * 0.4 - diff_vals[3] * 0.1;
            let rev_r =
                diff_vals[0] * 0.1 + diff_vals[1] * 0.4 - diff_vals[2] * 0.1 + diff_vals[3] * 0.4;
            let shimmer_wet = shifted_sample * shimmer_amt * SHIMMER_OUTPUT_WEIGHT;
            let wet_l = rev_l + shimmer_wet;
            let wet_r = rev_r + shimmer_wet;
            Self::mix_frame(out_raw, i, channels, (wet_l, wet_r), mix);

            self.phase = advance_grain_phase(self.phase, grain_len);
            self.write_cursor = (self.write_cursor + 1) % buf_len;
        }

        outputs.set_out(audio_buf, pool);
    }

    /// Applies the wet/dry mix to frame `i`: L/R get their own wet signal, extra channels
    /// alternate, and mono receives the L/R average.
    #[inline]
    fn mix_frame(
        out_raw: &mut [f32],
        i: usize,
        channels: usize,
        (wet_l, wet_r): (f32, f32),
        mix: f32,
    ) {
        let Some(frame) = out_raw.get_mut(i * channels..(i + 1) * channels) else {
            return;
        };
        if channels == 1 {
            frame[0] = frame[0] * (1.0 - mix) + f32::midpoint(wet_l, wet_r) * mix;
            return;
        }
        for (ch, sample) in frame.iter_mut().enumerate() {
            let wet = if ch % 2 == 0 { wet_l } else { wet_r };
            *sample = *sample * (1.0 - mix) + wet * mix;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

    const SAMPLE_RATE: f64 = 44100.0;
    const FRAMES: usize = 256;

    #[test]
    fn test_shimmer_transforms_audio() {
        let mut node = ShimmerNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Warm up
        for _ in 0..20 {
            let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.5),
                DataValue::Control(0.5),
                DataValue::Control(0.5),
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
            "Shimmer should modify the signal, diff_energy={diff_energy}"
        );
    }

    #[test]
    fn test_shimmer_silence_passthrough() {
        let mut node = ShimmerNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.3),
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
            "Silence input should produce near-silence, max_abs={max_abs}"
        );
    }

    #[test]
    fn test_shimmer_zero_frames() {
        let mut node = ShimmerNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let in_buf = pool.get_audio_buffer_zeroed(0, 1);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.3),
        ]);
        // Must not panic
        node.process_buffer(batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_shimmer_reset_clears_state() {
        let mut node = ShimmerNode::default();
        node.buffer.fill(0.42);
        node.write_cursor = 1000;
        node.phase = 42.0;
        node.diffusion = [0.5; 4];

        node.reset_impl();

        assert!(node.buffer.iter().all(|&s| s == 0.0));
        assert_eq!(node.write_cursor, 0);
        assert_eq!(node.phase, 0.0);
        assert_eq!(node.diffusion, [0.0; 4]);
    }

    #[test]
    fn test_shimmer_stereo_decorrelation() {
        let mut node = ShimmerNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

        let mut lr_diff_energy = 0.0_f32;

        for block in 0..20 {
            let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, 2);
            if block == 0 {
                in_buf.as_raw_mut()[0] = 1.0;
                in_buf.as_raw_mut()[1] = 1.0;
            }
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.5),
                DataValue::Control(0.5),
                DataValue::Control(1.0), // 100% wet
            ]);
            let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio output");
            };
            let raw = out_buf.as_raw();
            for i in 0..FRAMES {
                let diff = raw[i * 2] - raw[i * 2 + 1];
                lr_diff_energy += diff * diff;
            }
        }

        assert!(
            lr_diff_energy > 0.0001,
            "ShimmerNode wet output must be decorrelated in stereo (L - R != 0), got diff energy: {lr_diff_energy}"
        );
    }

    #[test]
    fn test_sq_fx_shimmer_node_nyquist_burst_unconditional_stability() {
        const TOTAL_BLOCKS: usize = 360;
        const BURST_BLOCKS: usize = 2;
        const BURST_AMP: f32 = 0.9;
        const HIGH_SIZE: f32 = MAX_SIZE;
        const FULL_SHIMMER: f32 = 1.0;
        const MAX_SAFE_PEAK: f32 = 1.5;

        let mut node = ShimmerNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);
        let mut late_peak = 0.0_f32;

        for blk in 0..TOTAL_BLOCKS {
            let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, 2);
            if blk < BURST_BLOCKS {
                for (i, pair) in in_buf
                    .as_raw_mut()
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .enumerate()
                {
                    let v = if i % 2 == 0 { BURST_AMP } else { -BURST_AMP };
                    *pair = [v, v];
                }
            }
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(HIGH_SIZE),
                DataValue::Control(FULL_SHIMMER),
                DataValue::Control(1.0),
            ]);
            let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
            if let Some(DataValue::Audio(ob)) = out.get(0) {
                for &s in ob.as_raw() {
                    assert!(
                        s.is_finite(),
                        "ShimmerNode emitted non-finite sample at blk {blk}"
                    );
                    assert!(
                        s.abs() < MAX_SAFE_PEAK,
                        "ShimmerNode Nyquist feedback loop amplified past {MAX_SAFE_PEAK} at blk {blk}: {s}"
                    );
                    if blk >= TOTAL_BLOCKS - 20 {
                        late_peak = late_peak.max(s.abs());
                    }
                }
            }
            out.return_to_pool(&mut pool);
        }
        assert!(
            late_peak < 0.05,
            "ShimmerNode Nyquist burst failed to decay cleanly: late_peak={late_peak}"
        );
    }
}
