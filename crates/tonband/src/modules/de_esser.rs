use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferExt, AudioBufferPool, ProcessContext};

/// Default sibilance threshold in decibels (`-20.0 dB`, equivalent to `0.1` linear amplitude).
pub const DEFAULT_THRESHOLD_DB: f32 = -20.0;
/// Minimum configurable sibilance threshold in decibels (`-60.0 dB`).
pub const MIN_THRESHOLD_DB: f32 = -60.0;
/// Maximum configurable sibilance threshold in decibels (`0.0 dB`).
pub const MAX_THRESHOLD_DB: f32 = 0.0;
/// Default compression ratio (`5.0:1`).
pub const DEFAULT_RATIO: f32 = 5.0;
/// Minimum compression ratio (`1.0:1`).
pub const MIN_RATIO: f32 = 1.0;
/// Maximum compression ratio (`20.0:1`).
pub const MAX_RATIO: f32 = 20.0;

/// High-pass filter cutoff frequency for isolating sibilance (Hz).
const SIBILANCE_HP_CUTOFF_HZ: f32 = 6000.0;
/// Time constant of the sibilance envelope follower. Equals the 100-sample follower the
/// node was calibrated with at 44.1 kHz, now held constant in time at every sample rate.
const ENVELOPE_TIME_CONSTANT_MS: f32 = 100.0 / 44.1;
const MS_TO_SECONDS: f32 = 0.001;
/// Scale factor converting `log10(envelope / threshold)` to decibels.
const LINEAR_TO_DB_SCALE: f32 = 20.0;
/// Scale factor converting decibels to a `10^x` amplitude exponent (`1.0 / 20.0`).
const DB_TO_EXP10_SCALE: f32 = 0.05;
/// Base-10 radix for exact decibel conversions.
const DECIBEL_RADIX: f32 = 10.0;
/// Maximum number of channels supported by the de-esser's internal buffers.
const MAX_CHANNELS: usize = 16;
/// Minimum gain allowed to prevent complete silence.
const MIN_GAIN: f32 = 0.1;
/// Lower clamp bound for the sibilance high-pass cutoff (Hz).
const MIN_HP_CUTOFF_HZ: f32 = 20.0;
/// Upper Nyquist fraction clamp for the sibilance high-pass cutoff.
const MAX_HP_NYQUIST_FRAC: f32 = 0.45;

#[derive(Clone, Copy)]
struct DeEsserBlockCoeffs {
    stride: usize,
    channels: usize,
    hp_b0: f32,
    hp_a1: f32,
    envelope_smooth: f32,
    envelope_input: f32,
}

/// An audio node that dynamically attenuates high-frequency sibilance above a decibel threshold.
#[audio_node]
#[node(name = "De-esser", doc = "docs/modules/de_esser.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    threshold(
        Control,
        Audio,
        min = -60.0,
        max = 0.0,
        default = -20.0,
        unit = "dB",
        doc = "Sibilance threshold (dB)"
    ),
    ratio(
        Control,
        Audio,
        min = 1.0,
        max = 20.0,
        default = 5.0,
        doc = "Compression ratio"
    )
)]
#[outputs(out(Audio, required, doc = "De-essed audio output"))]
#[derive(Debug, Clone)]
pub struct DeEsserNode {
    pub threshold: f32,
    pub ratio: f32,
    pub prev_in: Vec<f32>,
    pub prev_hp: Vec<f32>,
    pub envelope: Vec<f32>,
}

impl Default for DeEsserNode {
    fn default() -> Self {
        Self {
            threshold: DEFAULT_THRESHOLD_DB,
            ratio: DEFAULT_RATIO,
            prev_in: vec![0.0; MAX_CHANNELS],
            prev_hp: vec![0.0; MAX_CHANNELS],
            envelope: vec![0.0; MAX_CHANNELS],
        }
    }
}

impl DeEsserNode {
    pub fn activate_impl(&mut self, _sample_rate: f64, _max_frames: usize) {
        // Buffers are already pre-allocated to max channels
        self.prev_in.fill(0.0);
        self.prev_hp.fill(0.0);
        self.envelope.fill(0.0);
    }

    #[inline]
    #[must_use]
    const fn finite_or_zero(x: f32) -> f32 {
        if x.is_finite() { x } else { 0.0 }
    }

    #[inline]
    #[must_use]
    const fn sanitize_threshold_db(raw_threshold: f32) -> f32 {
        if raw_threshold.is_finite() {
            raw_threshold.clamp(MIN_THRESHOLD_DB, MAX_THRESHOLD_DB)
        } else {
            DEFAULT_THRESHOLD_DB
        }
    }

    #[inline]
    #[must_use]
    const fn sanitize_ratio(raw_ratio: f32) -> f32 {
        if raw_ratio.is_finite() {
            raw_ratio.clamp(MIN_RATIO, MAX_RATIO)
        } else {
            DEFAULT_RATIO
        }
    }

    #[inline]
    fn process_frame(
        &mut self,
        out_raw: &mut [f32],
        frame_idx: usize,
        coeffs: &DeEsserBlockCoeffs,
        threshold_linear: f32,
        compression_slope: f32,
    ) {
        for ch in 0..coeffs.channels {
            let idx = frame_idx * coeffs.stride + ch;
            if idx >= out_raw.len() {
                break;
            }
            let input_sample = Self::finite_or_zero(out_raw[idx]);
            let prev_in = Self::finite_or_zero(self.prev_in[ch]);
            let prev_hp = Self::finite_or_zero(self.prev_hp[ch]);
            let hp = Self::finite_or_zero(
                coeffs.hp_b0 * (input_sample - prev_in) + coeffs.hp_a1 * prev_hp,
            );
            self.prev_in[ch] = input_sample;
            self.prev_hp[ch] = hp;

            let prev_env = Self::finite_or_zero(self.envelope[ch]);
            self.envelope[ch] = Self::finite_or_zero(
                prev_env * coeffs.envelope_smooth + hp.abs() * coeffs.envelope_input,
            );

            let mut gain: f32 = 1.0;
            if compression_slope > 0.0
                && self.envelope[ch] > threshold_linear
                && threshold_linear > 0.0
            {
                let over_db =
                    LINEAR_TO_DB_SCALE * libm::log10f(self.envelope[ch] / threshold_linear);
                let gain_reduction_db = over_db * compression_slope;
                let target_gain = libm::powf(DECIBEL_RADIX, -gain_reduction_db * DB_TO_EXP10_SCALE);
                gain = target_gain.clamp(MIN_GAIN, 1.0);
            }

            // Split-band sibilance attenuation: preserve low/mid band `(input_sample - hp)`
            // while attenuating only the sibilant high-pass band `hp * gain`.
            out_raw[idx] = Self::finite_or_zero((input_sample - hp) + hp * gain);
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: DeEsserNodeInputs,
        outputs: &mut DeEsserNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let mut audio_buf = inputs
            .input
            .unwrap_or_zeroed(frames, context.channels, pool);

        let threshold_constant = inputs.threshold.is_constant();
        let ratio_constant = inputs.ratio.is_constant();
        self.threshold = Self::sanitize_threshold_db(inputs.threshold.base());
        self.ratio = Self::sanitize_ratio(inputs.ratio.base());
        let mut threshold_linear = libm::powf(DECIBEL_RADIX, self.threshold * DB_TO_EXP10_SCALE);
        let mut compression_slope = 1.0 - (1.0 / self.ratio);

        let stride = context.channels.max(1);
        let channels = stride.min(MAX_CHANNELS);
        let out_raw = audio_buf.as_raw_mut();
        let fs = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        let w = core::f32::consts::PI
            * SIBILANCE_HP_CUTOFF_HZ.clamp(MIN_HP_CUTOFF_HZ, MAX_HP_NYQUIST_FRAC * fs)
            / fs;
        let k = crate::fast_math::tan_svf_f32(w);
        let hp_b0 = 1.0 / (1.0 + k);
        let hp_a1 = (1.0 - k) / (1.0 + k);
        let envelope_smooth =
            crate::fast_math::fast_exp(-1.0 / (ENVELOPE_TIME_CONSTANT_MS * MS_TO_SECONDS * fs));
        let coeffs = DeEsserBlockCoeffs {
            stride,
            channels,
            hp_b0,
            hp_a1,
            envelope_smooth,
            envelope_input: 1.0 - envelope_smooth,
        };

        if threshold_constant && ratio_constant {
            for i in 0..frames {
                self.process_frame(out_raw, i, &coeffs, threshold_linear, compression_slope);
            }
        } else {
            for i in 0..frames {
                if !threshold_constant {
                    self.threshold = Self::sanitize_threshold_db(inputs.threshold.at(i));
                    threshold_linear =
                        libm::powf(DECIBEL_RADIX, self.threshold * DB_TO_EXP10_SCALE);
                }
                if !ratio_constant {
                    self.ratio = Self::sanitize_ratio(inputs.ratio.at(i));
                    compression_slope = 1.0 - (1.0 / self.ratio);
                }
                self.process_frame(out_raw, i, &coeffs, threshold_linear, compression_slope);
            }
        }

        outputs.set_out(audio_buf, pool);
    }

    /// Resets the internal high-pass filter history and envelope follower while preserving parameters.
    pub fn reset_impl(&mut self) {
        self.prev_in.fill(0.0);
        self.prev_hp.fill(0.0);
        self.envelope.fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

    const SAMPLE_RATE: f64 = 44100.0;
    const FRAMES: usize = 256;
    const AGGRESSIVE_THRESHOLD_DB: f32 = -26.0;
    const HIGH_RATIO: f32 = 10.0;

    #[test]
    fn test_de_esser_attenuates_high_frequency() {
        // A sibilant signal at 8kHz (above the 6kHz HP cutoff) should be
        // detected and attenuated by the de-esser.
        let mut node = DeEsserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Process several blocks to let the envelope stabilize
        for _ in 0..20 {
            let in_buf =
                crate::test_utils::sine_buffer_with(&mut pool, 8000.0, 0.8, FRAMES, 1, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(AGGRESSIVE_THRESHOLD_DB),
                DataValue::Control(HIGH_RATIO),
            ]);
            let warm_out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
            assert_ne!(warm_out.len(), 0);
        }

        // Now measure the output level
        let in_buf =
            crate::test_utils::sine_buffer_with(&mut pool, 8000.0, 0.8, FRAMES, 1, SAMPLE_RATE);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(AGGRESSIVE_THRESHOLD_DB),
            DataValue::Control(HIGH_RATIO),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };

        let out_energy: f64 = out_buf.as_raw().iter().map(|&s| f64::from(s).powi(2)).sum();
        let in_energy: f64 = (0..FRAMES)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                let s = (core::f32::consts::TAU * 8000.0 * t).sin() * 0.8;
                f64::from(s).powi(2)
            })
            .sum();

        // The de-esser should reduce the energy of the high-frequency signal
        assert!(
            out_energy < in_energy * 0.95,
            "De-esser should attenuate 8kHz signal: in_energy={in_energy}, out_energy={out_energy}"
        );
    }

    #[test]
    fn test_de_esser_low_frequency_passes_through() {
        // A low-frequency signal at 200Hz should mostly pass through
        // because the HP filter rejects it before envelope detection.
        let mut node = DeEsserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Warm up
        for _ in 0..10 {
            let in_buf =
                crate::test_utils::sine_buffer_with(&mut pool, 200.0, 0.5, FRAMES, 1, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(DEFAULT_THRESHOLD_DB),
                DataValue::Control(DEFAULT_RATIO),
            ]);
            let warm_out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
            assert_ne!(warm_out.len(), 0);
        }

        let in_buf =
            crate::test_utils::sine_buffer_with(&mut pool, 200.0, 0.5, FRAMES, 1, SAMPLE_RATE);
        let dry_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(DEFAULT_THRESHOLD_DB),
            DataValue::Control(DEFAULT_RATIO),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };

        // Compare: for low-freq, most samples should be close to the input.
        // Use the second half to avoid filter transient at start.
        let half = FRAMES / 2;
        let diff_energy: f64 = dry_copy[half..]
            .iter()
            .zip(out_buf.as_raw()[half..].iter())
            .map(|(d, w)| (f64::from(*d) - f64::from(*w)).powi(2))
            .sum();
        let in_energy: f64 = dry_copy[half..].iter().map(|&s| f64::from(s).powi(2)).sum();

        // The low-frequency signal should pass with less than 10% energy difference
        let ratio = diff_energy / in_energy.max(1e-12);
        assert!(
            ratio < 0.15,
            "200Hz signal should largely pass through, energy ratio={ratio}"
        );
    }

    #[test]
    fn test_de_esser_silence_produces_silence() {
        let mut node = DeEsserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(DEFAULT_THRESHOLD_DB),
            DataValue::Control(DEFAULT_RATIO),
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
    fn test_de_esser_activate_resets_state() {
        let mut node = DeEsserNode::default();
        node.prev_in.fill(0.5);
        node.prev_hp.fill(0.3);
        node.envelope.fill(0.2);

        node.activate_impl(SAMPLE_RATE, FRAMES);

        assert!(
            node.prev_in.iter().all(|&s| s == 0.0),
            "activate should zero prev_in"
        );
        assert!(
            node.prev_hp.iter().all(|&s| s == 0.0),
            "activate should zero prev_hp"
        );
        assert!(
            node.envelope.iter().all(|&s| s == 0.0),
            "activate should zero envelope"
        );
    }

    #[test]
    fn test_de_esser_default_values() {
        let node = DeEsserNode::default();
        assert_eq!(node.threshold, DEFAULT_THRESHOLD_DB);
        assert_eq!(node.ratio, DEFAULT_RATIO);
        assert_eq!(node.prev_in.len(), MAX_CHANNELS);
        assert_eq!(node.prev_hp.len(), MAX_CHANNELS);
        assert_eq!(node.envelope.len(), MAX_CHANNELS);
        let defs = node.parameters();
        let thresh_def = defs
            .iter()
            .find(|d| d.name == DeEsserNode::PARAM_THRESHOLD)
            .expect("threshold parameter definition");
        assert_eq!(thresh_def.unit, "dB");
        assert_eq!(thresh_def.unit_kind(), crate::graph::ParamUnit::Decibels);
        assert_eq!(thresh_def.min, MIN_THRESHOLD_DB);
        assert_eq!(thresh_def.max, MAX_THRESHOLD_DB);
        assert_eq!(thresh_def.default, DEFAULT_THRESHOLD_DB);
    }

    #[test]
    fn test_de_esser_reset_clears_state_and_restores_fresh_output() {
        const SIBILANCE_FREQ_HZ: f32 = 8000.0;
        const SIBILANCE_AMP: f32 = 0.8;
        const TARGET_THRESHOLD_DB: f32 = -26.0;
        const TARGET_RATIO: f32 = 10.0;

        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let mut node = DeEsserNode::default();
        let dirty_in = crate::test_utils::sine_buffer_with(
            &mut pool,
            SIBILANCE_FREQ_HZ,
            SIBILANCE_AMP,
            FRAMES,
            1,
            SAMPLE_RATE,
        );
        let dirty_out = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(dirty_in),
                DataValue::Control(TARGET_THRESHOLD_DB),
                DataValue::Control(TARGET_RATIO),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        assert_ne!(dirty_out.len(), 0);
        assert!(node.envelope[0] > 0.0);

        node.reset();

        assert!(node.prev_in.iter().all(|&s| s.abs() < f32::EPSILON));
        assert!(node.prev_hp.iter().all(|&s| s.abs() < f32::EPSILON));
        assert!(node.envelope.iter().all(|&s| s.abs() < f32::EPSILON));
        assert!((node.threshold - TARGET_THRESHOLD_DB).abs() < f32::EPSILON);
        assert!((node.ratio - TARGET_RATIO).abs() < f32::EPSILON);

        let mut fresh = DeEsserNode::default();
        let in_reset = crate::test_utils::sine_buffer_with(
            &mut pool,
            SIBILANCE_FREQ_HZ,
            SIBILANCE_AMP,
            FRAMES,
            1,
            SAMPLE_RATE,
        );
        let in_fresh = crate::test_utils::sine_buffer_with(
            &mut pool,
            SIBILANCE_FREQ_HZ,
            SIBILANCE_AMP,
            FRAMES,
            1,
            SAMPLE_RATE,
        );

        let out_reset = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_reset),
                DataValue::Control(TARGET_THRESHOLD_DB),
                DataValue::Control(TARGET_RATIO),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let out_fresh = fresh.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_fresh),
                DataValue::Control(TARGET_THRESHOLD_DB),
                DataValue::Control(TARGET_RATIO),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );

        let Some(DataValue::Audio(buf_reset)) = out_reset.get(0) else {
            panic!("Expected audio output after reset");
        };
        let Some(DataValue::Audio(buf_fresh)) = out_fresh.get(0) else {
            panic!("Expected audio output from fresh node");
        };
        for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
            assert!(
                (a - b).abs() < 1e-6,
                "DeEsser mismatch after reset: {a} vs {b}"
            );
        }
    }

    #[test]
    fn test_de_esser_sibilant_burst_above_and_below_minus_26db_threshold() {
        const SIBILANT_BURST_HZ: f32 = 7_000.0;
        const THRESHOLD_DB: f32 = -26.0;
        const RATIO: f32 = 8.0;
        const ABOVE_THRESHOLD_AMP: f32 = 0.35;
        const BELOW_THRESHOLD_AMP: f32 = 0.03;
        const BURST_BLOCKS: usize = 12;
        const MAX_ATTENUATED_RMS_RATIO: f64 = 0.88;

        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let measure_burst = |pool: &mut AudioBufferPool, amplitude: f32| -> (f64, f64, f32) {
            let mut node = DeEsserNode::default();
            let mut last_in_rms = 0.0_f64;
            let mut last_out_rms = 0.0_f64;
            let mut max_abs_diff = 0.0_f32;
            for _ in 0..BURST_BLOCKS {
                let in_buf = crate::test_utils::sine_buffer_with(
                    pool,
                    SIBILANT_BURST_HZ,
                    amplitude,
                    FRAMES,
                    1,
                    SAMPLE_RATE,
                );
                let dry: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();
                let out = node.process_buffer(
                    DataBatch::new(alloc::vec![
                        DataValue::Audio(in_buf),
                        DataValue::Control(THRESHOLD_DB),
                        DataValue::Control(RATIO),
                    ]),
                    FRAMES,
                    pool,
                    &ctx,
                );
                let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                    panic!("Expected audio output from DeEsserNode");
                };
                last_in_rms =
                    (dry.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / FRAMES as f64).sqrt();
                last_out_rms = (out_buf
                    .as_raw()
                    .iter()
                    .map(|&s| f64::from(s).powi(2))
                    .sum::<f64>()
                    / FRAMES as f64)
                    .sqrt();
                max_abs_diff = dry
                    .iter()
                    .zip(out_buf.as_raw().iter())
                    .fold(0.0_f32, |m, (&d, &w)| m.max((d - w).abs()));
            }
            (last_in_rms, last_out_rms, max_abs_diff)
        };

        let (above_in_rms, above_out_rms, _) = measure_burst(&mut pool, ABOVE_THRESHOLD_AMP);
        assert!(
            above_out_rms < above_in_rms * MAX_ATTENUATED_RMS_RATIO,
            "7 kHz burst above -26 dB threshold must be attenuated: in_rms={above_in_rms:.5}, out_rms={above_out_rms:.5}"
        );

        let (below_in_rms, below_out_rms, below_max_diff) =
            measure_burst(&mut pool, BELOW_THRESHOLD_AMP);
        assert!(
            (below_out_rms - below_in_rms).abs() < 1e-6 && below_max_diff < 1e-6,
            "7 kHz burst below -26 dB threshold must pass unattenuated: in_rms={below_in_rms:.6}, out_rms={below_out_rms:.6}, max_diff={below_max_diff:.6}"
        );
    }

    #[test]
    fn test_de_esser_recovers_from_nan_and_inf_inputs() {
        let mut node = DeEsserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);
        let mut poison = pool.get_audio_buffer_zeroed(FRAMES, 2);
        for (i, s) in poison.as_raw_mut().iter_mut().enumerate() {
            *s = match i % 3 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                _ => f32::NEG_INFINITY,
            };
        }
        let p_out = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(poison),
                DataValue::Control(f32::NAN),
                DataValue::Control(f32::INFINITY),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        pool.return_data_batch(p_out);

        let clean =
            crate::test_utils::sine_buffer_with(&mut pool, 4000.0, 0.5, FRAMES, 2, SAMPLE_RATE);
        let mut c_out = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(clean),
                DataValue::Control(DEFAULT_THRESHOLD_DB),
                DataValue::Control(DEFAULT_RATIO),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        if let Some(buf) = c_out.take_audio(0, &mut pool) {
            assert!(buf.as_raw().iter().all(|s| s.is_finite()));
            pool.return_audio_buffer(buf);
        }
        pool.return_data_batch(c_out);
    }

    #[test]
    fn test_de_esser_sample_accurate_audio_rate_threshold_and_ratio() {
        const SIBILANCE_HZ: f32 = 8_000.0;
        const SIBILANCE_AMP: f32 = 0.6;
        const DEEP_THRESHOLD_DB: f32 = -52.0;
        const WARMUP_BLOCKS: usize = 12;
        const TAIL_START: usize = 64;
        const MAX_MODULATED_RMS_RATIO: f64 = 0.85;

        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let mut node_thresh = DeEsserNode::default();
        for _ in 0..WARMUP_BLOCKS {
            let in_buf = crate::test_utils::sine_buffer_with(
                &mut pool,
                SIBILANCE_HZ,
                SIBILANCE_AMP,
                FRAMES,
                1,
                SAMPLE_RATE,
            );
            let warm_out = node_thresh.process_buffer(
                DataBatch::new(alloc::vec![
                    DataValue::Audio(in_buf),
                    DataValue::Control(MAX_THRESHOLD_DB),
                    DataValue::Control(MAX_RATIO),
                ]),
                FRAMES,
                &mut pool,
                &ctx,
            );
            pool.return_data_batch(warm_out);
        }

        let in_thresh = crate::test_utils::sine_buffer_with(
            &mut pool,
            SIBILANCE_HZ,
            SIBILANCE_AMP,
            FRAMES,
            1,
            SAMPLE_RATE,
        );
        let dry_thresh = in_thresh.as_raw().to_vec();
        let mut thresh_mod = pool.get_audio_buffer_zeroed(FRAMES, 1);
        thresh_mod.as_raw_mut()[0] = MAX_THRESHOLD_DB;
        thresh_mod.as_raw_mut()[1..FRAMES].fill(DEEP_THRESHOLD_DB);
        let mut out_thresh = node_thresh.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_thresh),
                DataValue::Audio(thresh_mod),
                DataValue::Control(MAX_RATIO),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let buf_thresh = out_thresh
            .take_audio(0, &mut pool)
            .expect("expected threshold-modulated output");
        let dry_rms: f64 = (dry_thresh[TAIL_START..FRAMES]
            .iter()
            .map(|&s| f64::from(s).powi(2))
            .sum::<f64>()
            / (FRAMES - TAIL_START) as f64)
            .sqrt();
        let wet_thresh_rms: f64 = (buf_thresh.as_raw()[TAIL_START..FRAMES]
            .iter()
            .map(|&s| f64::from(s).powi(2))
            .sum::<f64>()
            / (FRAMES - TAIL_START) as f64)
            .sqrt();
        assert!(
            wet_thresh_rms < dry_rms * MAX_MODULATED_RMS_RATIO,
            "audio-rate threshold step after frame 0 must attenuate tail: dry={dry_rms:.5}, wet={wet_thresh_rms:.5}"
        );
        pool.return_audio_buffer(buf_thresh);
        pool.return_data_batch(out_thresh);

        let mut node_ratio = DeEsserNode::default();
        for _ in 0..WARMUP_BLOCKS {
            let in_buf = crate::test_utils::sine_buffer_with(
                &mut pool,
                SIBILANCE_HZ,
                SIBILANCE_AMP,
                FRAMES,
                1,
                SAMPLE_RATE,
            );
            let warm_out = node_ratio.process_buffer(
                DataBatch::new(alloc::vec![
                    DataValue::Audio(in_buf),
                    DataValue::Control(DEEP_THRESHOLD_DB),
                    DataValue::Control(MIN_RATIO),
                ]),
                FRAMES,
                &mut pool,
                &ctx,
            );
            pool.return_data_batch(warm_out);
        }

        let in_ratio = crate::test_utils::sine_buffer_with(
            &mut pool,
            SIBILANCE_HZ,
            SIBILANCE_AMP,
            FRAMES,
            1,
            SAMPLE_RATE,
        );
        let mut ratio_mod = pool.get_audio_buffer_zeroed(FRAMES, 1);
        ratio_mod.as_raw_mut()[0] = MIN_RATIO;
        ratio_mod.as_raw_mut()[1..FRAMES].fill(MAX_RATIO);
        let mut out_ratio = node_ratio.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_ratio),
                DataValue::Control(DEEP_THRESHOLD_DB),
                DataValue::Audio(ratio_mod),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let buf_ratio = out_ratio
            .take_audio(0, &mut pool)
            .expect("expected ratio-modulated output");
        let wet_ratio_rms: f64 = (buf_ratio.as_raw()[TAIL_START..FRAMES]
            .iter()
            .map(|&s| f64::from(s).powi(2))
            .sum::<f64>()
            / (FRAMES - TAIL_START) as f64)
            .sqrt();
        assert!(
            wet_ratio_rms < dry_rms * MAX_MODULATED_RMS_RATIO,
            "audio-rate ratio step (1.0 -> 20.0) after frame 0 must attenuate tail: dry={dry_rms:.5}, wet={wet_ratio_rms:.5}"
        );
        pool.return_audio_buffer(buf_ratio);
        pool.return_data_batch(out_ratio);
    }
}
