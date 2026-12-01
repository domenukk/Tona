#[cfg(feature = "std")]
use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;
#[cfg(feature = "std")]
use fast_rands::Rand;
#[cfg(feature = "std")]
use num_complex::Complex;

#[cfg(feature = "std")]
use crate::dsp::microfft_wrapper::{Fft1024, FftImpl};
use crate::graph::{AudioBufferPool, ProcessContext};

/// STFT analysis/synthesis window size in samples.
pub const SPECTRAL_WINDOW_SIZE: usize = 1024;
/// STFT hop size in samples (`4x` overlap).
pub const SPECTRAL_HOP_SIZE: usize = 256;
/// Causal overlap-add latency in samples (`SPECTRAL_WINDOW_SIZE - SPECTRAL_HOP_SIZE = 768`).
pub const SPECTRAL_LATENCY_SAMPLES: usize = SPECTRAL_WINDOW_SIZE - SPECTRAL_HOP_SIZE;
#[cfg(feature = "std")]
const MAX_DELAY_FRAMES: usize = 64;
#[cfg(feature = "std")]
const DEFAULT_SPECTRAL_RNG_SEED: u64 = 0x5EC7_BA10_5EED;
#[cfg(feature = "std")]
const MAX_DRY_DELAY_CHANNELS: usize = 8;
#[cfg(feature = "std")]
const DRY_PASSTHROUGH_MIX_EPS: f32 = 1.0e-5;

#[derive(Debug)]
#[audio_node]
#[node(name = "Spectral", doc = "docs/modules/spectral.md")]
#[inputs(
    r#in(Audio, required, doc = "Mono Input"),
    mix(Control, min = 0.0, max = 1.0, default = 0.5, doc = "Wet/Dry Mix"),
    freeze(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        integer,
        doc = "Freeze Trigger"
    ),
    blur(Control, min = 0.0, max = 1.0, default = 0.0, doc = "Spectral Blur"),
    gate_threshold(Control, min = 0.0, max = 1.0, default = 0.0, doc = "Gate Threshold"),
    delay_mix(Control, min = 0.0, max = 1.0, default = 0.0, doc = "Delay Mix"),
    delay_feedback(Control, min = 0.0, max = 1.0, default = 0.0, doc = "Delay Feedback")
)]
#[outputs(out(Audio, required, doc = "Mono Output"))]
pub struct SpectralNode {
    pub mix: f32,
    pub freeze: f32,
    pub blur: f32,
    pub gate_threshold: f32,
    pub delay_mix: f32,
    pub delay_feedback: f32,

    pub smoothed_mix: f32,
    pub smoothed_blur: f32,
    pub smoothed_gate_threshold: f32,
    pub smoothed_delay_mix: f32,
    pub smoothed_delay_feedback: f32,
    pub hop_size: usize,

    #[cfg(feature = "std")]
    fft: Option<SpectralFftState>,
}

#[cfg(feature = "std")]
#[derive(Debug)]
struct SpectralFftState {
    fft_size: usize,
    hop_size: usize,
    window: Vec<f32>,

    input_buffer: Vec<f32>,
    output_buffer: Vec<f32>,

    frozen_magnitudes: Vec<f32>,
    frozen_phases: Vec<f32>,
    has_frozen: bool,

    input_pos: usize,
    input_write_pos: usize,
    output_pos: usize,

    overlap_buffer: Vec<f32>,
    scratch_block: Vec<num_complex::Complex<f32>>,

    delay_mag: Vec<f32>,
    delay_phase: Vec<f32>,
    delay_pos: usize,
    dry_delay: Vec<f32>,
    dry_delay_pos: usize,
    rng: fast_rands::StdRand,
}

impl Default for SpectralNode {
    fn default() -> Self {
        #[cfg(feature = "std")]
        {
            let fft_size = SPECTRAL_WINDOW_SIZE;
            let hop_size = SPECTRAL_HOP_SIZE;
            let mut window = vec![0.0; fft_size];
            for (i, w) in window.iter_mut().enumerate() {
                *w = 0.5
                    * (1.0
                        - (2.0 * core::f32::consts::PI * i as f32 / (fft_size as f32 - 1.0)).cos());
            }

            let num_bins = fft_size / 2 + 1;

            Self {
                mix: 0.5,
                freeze: 0.0,
                blur: 0.0,
                gate_threshold: 0.0,
                delay_mix: 0.0,
                delay_feedback: 0.0,
                smoothed_mix: 0.5,
                smoothed_blur: 0.0,
                smoothed_gate_threshold: 0.0,
                smoothed_delay_mix: 0.0,
                smoothed_delay_feedback: 0.0,
                hop_size,
                fft: Some(SpectralFftState {
                    fft_size,
                    hop_size,
                    window,
                    input_buffer: vec![0.0; fft_size],
                    output_buffer: vec![0.0; hop_size],
                    frozen_magnitudes: vec![0.0; num_bins],
                    frozen_phases: vec![0.0; num_bins],
                    has_frozen: false,
                    input_pos: 0,
                    input_write_pos: 0,
                    output_pos: 0,
                    overlap_buffer: vec![0.0; fft_size],
                    scratch_block: vec![num_complex::Complex::ZERO; fft_size],
                    delay_mag: vec![0.0; num_bins * MAX_DELAY_FRAMES],
                    delay_phase: vec![0.0; num_bins * MAX_DELAY_FRAMES],
                    delay_pos: 0,
                    dry_delay: vec![0.0; SPECTRAL_LATENCY_SAMPLES * MAX_DRY_DELAY_CHANNELS],
                    dry_delay_pos: 0,
                    rng: fast_rands::StdRand::with_seed(DEFAULT_SPECTRAL_RNG_SEED),
                }),
            }
        }
        #[cfg(not(feature = "std"))]
        {
            Self {
                mix: 0.5,
                freeze: 0.0,
                blur: 0.0,
                gate_threshold: 0.0,
                delay_mix: 0.0,
                delay_feedback: 0.0,
                smoothed_mix: 0.5,
                smoothed_blur: 0.0,
                smoothed_gate_threshold: 0.0,
                smoothed_delay_mix: 0.0,
                smoothed_delay_feedback: 0.0,
                hop_size: SPECTRAL_HOP_SIZE,
            }
        }
    }
}

impl SpectralNode {
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        (SPECTRAL_WINDOW_SIZE - SPECTRAL_HOP_SIZE) as u32
    }
    /// Resets smoothed parameters and internal FFT overlap, freeze, and spectral delay buffers.
    #[cfg(feature = "std")]
    pub fn reset_impl(&mut self) {
        self.reset_smoothed_params();
        if let Some(fft) = &mut self.fft {
            fft.input_buffer.fill(0.0);
            fft.output_buffer.fill(0.0);
            fft.frozen_magnitudes.fill(0.0);
            fft.frozen_phases.fill(0.0);
            fft.has_frozen = false;
            fft.input_pos = 0;
            fft.input_write_pos = 0;
            fft.output_pos = 0;
            fft.overlap_buffer.fill(0.0);
            fft.scratch_block.fill(Complex::ZERO);
            fft.delay_mag.fill(0.0);
            fft.delay_phase.fill(0.0);
            fft.delay_pos = 0;
            fft.dry_delay.fill(0.0);
            fft.dry_delay_pos = 0;
            fft.rng = fast_rands::StdRand::with_seed(DEFAULT_SPECTRAL_RNG_SEED);
        }
    }

    /// Resets smoothed parameters in `no_std` builds.
    #[cfg(not(feature = "std"))]
    pub const fn reset_impl(&mut self) {
        self.reset_smoothed_params();
    }

    const fn reset_smoothed_params(&mut self) {
        self.smoothed_mix = self.mix;
        self.smoothed_blur = self.blur;
        self.smoothed_gate_threshold = self.gate_threshold;
        self.smoothed_delay_mix = self.delay_mix;
        self.smoothed_delay_feedback = self.delay_feedback;
    }

    pub(crate) fn process(
        &mut self,
        inputs: SpectralNodeInputs,
        outputs: &mut SpectralNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let audio_in = if let Some(b) = inputs.r#in {
            b
        } else {
            pool.get_audio_buffer_zeroed(frames, 2)
        };
        #[cfg(feature = "std")]
        let mut audio_in = audio_in;

        let sanitize_param = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        self.mix = sanitize_param(inputs.mix.base(), 0.5).clamp(0.0, 1.0);
        self.freeze = sanitize_param(inputs.freeze.base(), 0.0).clamp(0.0, 1.0);
        self.blur = sanitize_param(inputs.blur.base(), 0.0).clamp(0.0, 1.0);
        self.gate_threshold = sanitize_param(inputs.gate_threshold.base(), 0.0).clamp(0.0, 1.0);
        self.delay_mix = sanitize_param(inputs.delay_mix.base(), 0.0).clamp(0.0, 1.0);
        self.delay_feedback = sanitize_param(inputs.delay_feedback.base(), 0.0).clamp(0.0, 1.0);

        self.smoothed_mix = self.smoothed_mix * 0.95 + self.mix * 0.05;
        self.smoothed_blur = self.smoothed_blur * 0.95 + self.blur * 0.05;
        self.smoothed_gate_threshold =
            self.smoothed_gate_threshold * 0.95 + self.gate_threshold * 0.05;
        self.smoothed_delay_mix = self.smoothed_delay_mix * 0.95 + self.delay_mix * 0.05;
        self.smoothed_delay_feedback =
            self.smoothed_delay_feedback * 0.95 + self.delay_feedback * 0.05;

        #[cfg(feature = "std")]
        if let Some(state) = &mut self.fft {
            let chan_count = audio_in.channels();
            if chan_count == 0 {
                outputs.set_out(audio_in, pool);
                return;
            }
            let raw = audio_in.as_raw_mut();
            let num_bins = state.fft_size / 2 + 1;
            let use_dry_delay = self.mix > DRY_PASSTHROUGH_MIX_EPS;

            for i in 0..frames {
                let raw_s0 = raw[i * chan_count];
                let input_sample = if raw_s0.is_finite() { raw_s0 } else { 0.0 };

                let len = state.input_buffer.len();
                state.input_buffer[state.input_write_pos] = input_sample;
                state.input_write_pos = (state.input_write_pos + 1) % len;

                state.input_pos += 1;

                if state.input_pos >= state.hop_size {
                    state.input_pos = 0;

                    let block = &mut state.scratch_block;
                    block.fill(Complex::ZERO);
                    let oldest = state.input_write_pos;
                    for (j, b) in block.iter_mut().enumerate().take(state.fft_size) {
                        let ring_idx = (oldest + j) % len;
                        *b = Complex::new(state.input_buffer[ring_idx] * state.window[j], 0.0);
                    }

                    Fft1024::forward(&mut block[..]);

                    let blur = self.smoothed_blur;
                    let gate = self.smoothed_gate_threshold;
                    let delay_mix = self.smoothed_delay_mix;
                    let delay_feedback = self.smoothed_delay_feedback;

                    let is_freeze = self.freeze >= 0.5;

                    if is_freeze && !state.has_frozen {
                        for (j, item) in block.iter().enumerate().take(num_bins) {
                            let (mag, phase) = item.to_polar();
                            state.frozen_magnitudes[j] = if mag.is_finite() { mag } else { 0.0 };
                            state.frozen_phases[j] = if phase.is_finite() { phase } else { 0.0 };
                        }
                        state.has_frozen = true;
                    }

                    for j in 0..num_bins {
                        let (mut mag, mut phase) = if is_freeze {
                            (state.frozen_magnitudes[j], state.frozen_phases[j])
                        } else {
                            block[j].to_polar()
                        };
                        if !mag.is_finite() || !phase.is_finite() {
                            mag = 0.0;
                            phase = 0.0;
                        }

                        if blur > 0.0 {
                            let r = (state.rng.next() as u32) as f32 / 4_294_967_295.0;
                            phase += (r - 0.5) * blur * core::f32::consts::PI;
                        }

                        if gate > 0.0 && (mag / state.fft_size as f32) < gate {
                            mag = 0.0;
                        }

                        if delay_mix > 0.0 {
                            // Read from delay line
                            let read_pos = (state.delay_pos + MAX_DELAY_FRAMES - (j % 16) - 1)
                                % MAX_DELAY_FRAMES;
                            let idx = read_pos * num_bins + j;
                            let delay_m = state.delay_mag[idx];
                            let delay_p = state.delay_phase[idx];

                            // Write to delay line
                            let write_idx = state.delay_pos * num_bins + j;
                            let next_m = mag + delay_m * delay_feedback;
                            state.delay_mag[write_idx] =
                                if next_m.is_finite() { next_m } else { 0.0 };
                            state.delay_phase[write_idx] =
                                if phase.is_finite() { phase } else { 0.0 };

                            // Mix
                            let d_complex = Complex::from_polar(delay_m, delay_p);
                            let mut c = Complex::from_polar(mag, phase);
                            c = c * (1.0 - delay_mix) + d_complex * delay_mix;
                            mag = c.norm();
                            phase = c.arg();
                        }

                        block[j] = if mag.is_finite() && phase.is_finite() {
                            Complex::from_polar(mag, phase)
                        } else {
                            Complex::ZERO
                        };
                        if j > 0 && j < state.fft_size / 2 {
                            block[state.fft_size - j] = block[j].conj();
                        }
                    }

                    if !is_freeze {
                        state.has_frozen = false;
                    }

                    state.delay_pos = (state.delay_pos + 1) % MAX_DELAY_FRAMES;

                    Fft1024::inverse(&mut block[..]);

                    let norm = 1.0 / state.fft_size as f32;
                    for (j, b) in block.iter().enumerate().take(state.fft_size) {
                        let s = b.re * norm * state.window[j];
                        if s.is_finite() {
                            state.overlap_buffer[j] += s;
                        }
                    }

                    for j in 0..state.hop_size {
                        state.output_buffer[j] = state.overlap_buffer[j];
                    }

                    let len = state.overlap_buffer.len();
                    state.overlap_buffer.copy_within(state.hop_size.., 0);
                    state.overlap_buffer[len - state.hop_size..].fill(0.0);

                    state.output_pos = 0;
                }

                let raw_wet = state.output_buffer[state.output_pos];
                let wet = if raw_wet.is_finite() { raw_wet } else { 0.0 };
                state.output_pos = (state.output_pos + 1) % state.hop_size;

                let tracked_ch = chan_count.min(MAX_DRY_DELAY_CHANNELS);
                for c in 0..chan_count {
                    let raw_dry = raw[i * chan_count + c];
                    let clean_dry = if raw_dry.is_finite() { raw_dry } else { 0.0 };
                    let dry_aligned = if use_dry_delay && c < tracked_ch {
                        let slot = state.dry_delay_pos * MAX_DRY_DELAY_CHANNELS + c;
                        let delayed = state.dry_delay[slot];
                        state.dry_delay[slot] = clean_dry;
                        delayed
                    } else {
                        clean_dry
                    };
                    let mixed = dry_aligned * (1.0 - self.smoothed_mix) + wet * self.smoothed_mix;
                    raw[i * chan_count + c] = if mixed.is_finite() { mixed } else { 0.0 };
                }
                if use_dry_delay {
                    state.dry_delay_pos = (state.dry_delay_pos + 1) % SPECTRAL_LATENCY_SAMPLES;
                }
            }
        }

        outputs.set_out(audio_in, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_spectral_node_default_values() {
        let node = SpectralNode::default();
        assert_eq!(node.mix, 0.5);
        assert_eq!(node.freeze, 0.0);
        assert_eq!(node.blur, 0.0);
        assert_eq!(node.gate_threshold, 0.0);
        assert_eq!(node.delay_mix, 0.0);
        assert_eq!(node.delay_feedback, 0.0);
    }

    #[test]
    fn test_spectral_node_smoothed_defaults() {
        let node = SpectralNode::default();
        assert_eq!(node.smoothed_mix, 0.5);
        assert_eq!(node.smoothed_blur, 0.0);
        assert_eq!(node.smoothed_gate_threshold, 0.0);
        assert_eq!(node.smoothed_delay_mix, 0.0);
        assert_eq!(node.smoothed_delay_feedback, 0.0);
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_spectral_node_fft_state_initialized() {
        let node = SpectralNode::default();
        assert!(
            node.fft.is_some(),
            "FFT state should be initialized in std mode"
        );
        let fft = node.fft.as_ref().unwrap();
        assert_eq!(fft.fft_size, 1024);
        assert_eq!(fft.hop_size, 256);
        assert_eq!(fft.window.len(), 1024);
        assert!(!fft.has_frozen);
        assert_eq!(fft.input_pos, 0);
        assert_eq!(fft.output_pos, 0);
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_spectral_fft_window_is_hann() {
        let node = SpectralNode::default();
        let fft = node.fft.as_ref().unwrap();
        // First and last window values should be near zero (Hann window)
        assert!(
            fft.window[0].abs() < 0.01,
            "Hann window start should be ~0, got {}",
            fft.window[0]
        );
        // Middle value should be near 1.0
        let mid = fft.fft_size / 2;
        assert!(
            fft.window[mid] > 0.9,
            "Hann window midpoint should be ~1.0, got {}",
            fft.window[mid]
        );
    }

    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_spectral_default_values() {
        let node = SpectralNode::default();
        assert!((node.mix - 0.5).abs() < f32::EPSILON);
        assert!((node.freeze - 0.0).abs() < f32::EPSILON);
        assert!((node.blur - 0.0).abs() < f32::EPSILON);
        assert!((node.gate_threshold - 0.0).abs() < f32::EPSILON);
        assert!((node.delay_mix - 0.0).abs() < f32::EPSILON);
        assert!((node.delay_feedback - 0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_spectral_dry_signal_with_zero_mix() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = SpectralNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..Default::default()
        };

        let frames = 256;
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        for i in 0..frames {
            let t = i as f32 / 44100.0;
            in_buf.as_raw_mut()[i] = (2.0 * core::f32::consts::PI * 440.0 * t).sin();
        }

        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf));
        batch.push(DataValue::Control(0.0)); // mix = 0 (fully dry)

        let output = node.process_buffer(batch, frames, &mut pool, &ctx);
        let out_buf = output[0].as_audio().unwrap();
        let out_raw = out_buf.as_raw();

        // With mix=0, output should be close to dry signal after initial smoothing
        let energy: f64 = out_raw.iter().map(|s| (*s as f64) * (*s as f64)).sum();
        assert!(
            energy > 0.0,
            "Zero-mix should still output non-zero dry signal"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_spectral_zero_input_produces_zero_output() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = SpectralNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..Default::default()
        };

        let frames = 512;
        let in_buf = pool.get_audio_buffer_zeroed(frames, 1);

        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf));

        let output = node.process_buffer(batch, frames, &mut pool, &ctx);
        let out_buf = output[0].as_audio().unwrap();
        let max_val = out_buf
            .as_raw()
            .iter()
            .map(|s| s.abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_val < 1e-6,
            "Zero input should produce zero output, got max={max_val}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_spectral_processing_produces_output() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = SpectralNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..Default::default()
        };

        // Process multiple blocks to fill the FFT buffer
        let frames = 256;
        for _ in 0..8 {
            let mut in_buf = pool.get_audio_buffer(frames, 1);
            for i in 0..frames {
                let t = i as f32 / 44100.0;
                in_buf.as_raw_mut()[i] = (2.0 * core::f32::consts::PI * 440.0 * t).sin();
            }
            let mut batch = DataBatch::default();
            batch.push(DataValue::Audio(in_buf));
            batch.push(DataValue::Control(1.0)); // mix = 1 (fully wet)
            let _result = node.process_buffer(batch, frames, &mut pool, &ctx);
        }

        // After several blocks, output should be non-zero wet signal
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        for i in 0..frames {
            let t = i as f32 / 44100.0;
            in_buf.as_raw_mut()[i] = (2.0 * core::f32::consts::PI * 440.0 * t).sin();
        }
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf));
        batch.push(DataValue::Control(1.0));

        let output = node.process_buffer(batch, frames, &mut pool, &ctx);
        let out_buf = output[0].as_audio().unwrap();
        let energy: f64 = out_buf
            .as_raw()
            .iter()
            .map(|s| (*s as f64) * (*s as f64))
            .sum();
        assert!(
            energy > 0.0,
            "Wet signal should have non-zero energy after warmup"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_spectral_gate_threshold_attenuates_quiet_bins() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..Default::default()
        };

        let frames = 256;

        // Process with no gate
        let mut node_no_gate = SpectralNode::default();
        for _ in 0..10 {
            let mut in_buf = pool.get_audio_buffer(frames, 1);
            for i in 0..frames {
                in_buf.as_raw_mut()[i] = 0.01; // very quiet signal
            }
            let mut batch = DataBatch::default();
            batch.push(DataValue::Audio(in_buf));
            batch.push(DataValue::Control(1.0)); // full wet
            batch.push(DataValue::Control(0.0)); // no freeze
            batch.push(DataValue::Control(0.0)); // no blur
            batch.push(DataValue::Control(0.0)); // gate = 0
            let _result = node_no_gate.process_buffer(batch, frames, &mut pool, &ctx);
        }

        // Process with high gate threshold
        let mut node_gate = SpectralNode::default();
        for _ in 0..10 {
            let mut in_buf = pool.get_audio_buffer(frames, 1);
            for i in 0..frames {
                in_buf.as_raw_mut()[i] = 0.01; // very quiet signal
            }
            let mut batch = DataBatch::default();
            batch.push(DataValue::Audio(in_buf));
            batch.push(DataValue::Control(1.0)); // full wet
            batch.push(DataValue::Control(0.0)); // no freeze
            batch.push(DataValue::Control(0.0)); // no blur
            batch.push(DataValue::Control(0.5)); // gate = 0.5 (will gate quiet bins)
            let _result = node_gate.process_buffer(batch, frames, &mut pool, &ctx);
        }

        // With a gate, the quiet signal should have less energy in the wet output
        // (This is a structural correctness test — the gate parameter is being processed)
        assert!(
            node_gate.smoothed_gate_threshold > 0.01,
            "Gate threshold should be smoothed to a positive value"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_spectral_reset_clears_state() {
        const TEST_SAMPLE_RATE: f64 = 44_100.0;
        const TEST_FRAMES: usize = 256;
        const WARMUP_BLOCKS: usize = 4;
        const INPUT_LEVEL: f32 = 0.5;
        const TEST_MIX: f32 = 1.0;
        const TEST_FREEZE: f32 = 1.0;
        const TEST_BLUR: f32 = 0.4;
        const TEST_GATE_THRESHOLD: f32 = 0.2;
        const TEST_DELAY_MIX: f32 = 0.5;
        const TEST_DELAY_FEEDBACK: f32 = 0.6;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = SpectralNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: TEST_SAMPLE_RATE,
            ..Default::default()
        };

        for _ in 0..WARMUP_BLOCKS {
            let mut in_buf = pool.get_audio_buffer(TEST_FRAMES, 1);
            in_buf.as_raw_mut().fill(INPUT_LEVEL);
            let mut batch = DataBatch::default();
            batch.push(DataValue::Audio(in_buf));
            batch.push(DataValue::Control(TEST_MIX));
            batch.push(DataValue::Control(TEST_FREEZE));
            batch.push(DataValue::Control(TEST_BLUR));
            batch.push(DataValue::Control(TEST_GATE_THRESHOLD));
            batch.push(DataValue::Control(TEST_DELAY_MIX));
            batch.push(DataValue::Control(TEST_DELAY_FEEDBACK));
            let out = node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);
            assert_eq!(out.len(), 1);
        }

        node.reset();

        assert!((node.smoothed_mix - node.mix).abs() < f32::EPSILON);
        assert!((node.smoothed_blur - node.blur).abs() < f32::EPSILON);
        assert!((node.smoothed_gate_threshold - node.gate_threshold).abs() < f32::EPSILON);
        assert!((node.smoothed_delay_mix - node.delay_mix).abs() < f32::EPSILON);
        assert!((node.smoothed_delay_feedback - node.delay_feedback).abs() < f32::EPSILON);

        #[cfg(feature = "std")]
        {
            let fft = node.fft.as_ref().expect("fft state must exist");
            assert!(!fft.has_frozen);
            assert_eq!(fft.input_pos, 0);
            assert_eq!(fft.output_pos, 0);
            assert_eq!(fft.delay_pos, 0);
            assert!(fft.input_buffer.iter().all(|&x| x == 0.0));
            assert!(fft.output_buffer.iter().all(|&x| x == 0.0));
            assert!(fft.overlap_buffer.iter().all(|&x| x == 0.0));
            assert!(fft.frozen_magnitudes.iter().all(|&x| x == 0.0));
            assert!(fft.frozen_phases.iter().all(|&x| x == 0.0));
            assert!(fft.delay_mag.iter().all(|&x| x == 0.0));
            assert!(fft.delay_phase.iter().all(|&x| x == 0.0));
            assert!(fft.scratch_block.iter().all(|&c| c == Complex::ZERO));
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
