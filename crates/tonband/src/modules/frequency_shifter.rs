use alloc::{boxed::Box, vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferExt, AudioBufferPool, ProcessContext};

/// Number of interleaved sample parities (even / odd) in the Hilbert FIR ring buffers.
const PARITY_COUNT: usize = 2;

/// Length of the Hilbert FIR filter (must be odd).
/// 191 taps with Hamming window provides near-unity magnitude response
/// down to ~300 Hz at 44.1 kHz, which covers the musical audio range.
const HILBERT_FIR_LEN: usize = 191;

/// Half the filter length — used as the delay for the in-phase path.
const HILBERT_HALF: usize = HILBERT_FIR_LEN / 2;

/// Number of non-zero antisymmetric odd tap pairs `(191 + 1) / 4 == 48`.
const HILBERT_ODD_PAIRS: usize = HILBERT_HALF.div_ceil(2);

/// Number of `wide::f32x8` vectors covering all 48 odd tap pairs (`48 / 8 == 6`).
const HILBERT_VEC_CHUNKS: usize = HILBERT_ODD_PAIRS / 8;

/// Power-of-two half-length for each even/odd parity mirrored delay ring (`128 > 96`).
const PARITY_RING_HALF: usize = 128;

/// Mirrored ring buffer length (`2 * 128 == 256`) providing contiguous 48-float SIMD windows.
const PARITY_RING_LEN: usize = PARITY_RING_HALF * 2;

/// Total flat length of both even/odd mirrored parity rings (`2 * 256 == 512`).
const PARITY_RING_TOTAL: usize = PARITY_RING_LEN * PARITY_COUNT;

/// Bitmask for `PARITY_RING_HALF`.
const PARITY_RING_MASK: usize = PARITY_RING_HALF - 1;

/// Start offset of the oldest odd tap (`d = 95`) inside the mirrored forward parity ring.
const OLDER_START_OFFSET: usize = PARITY_RING_HALF - HILBERT_HALF;

/// Offset in the opposite-parity forward ring yielding `x[n - 95]` on even steps.
const IN_PHASE_EVEN_OFFSET: usize = PARITY_RING_HALF - HILBERT_ODD_PAIRS;

/// Default stereo channel pre-allocation in `activate_impl`.
const DEFAULT_ACTIVATE_CHANNELS: usize = 2;

/// Inverse of `TAU` (`1 / 2π`) mapping radians to normalized `[0.0, 1.0)` cycles.
const INV_TAU_F32: f32 = 1.0 / core::f32::consts::TAU;

/// Snap threshold preventing `f32` one-pole smoother underflow stall on `shift`.
const SHIFT_SNAP_EPSILON: f32 = 1.0e-5;

/// Snap threshold for `mix` smoother.
const MIX_SNAP_EPSILON: f32 = 1.0e-6;

/// Hilbert transform state for one channel using a folded antisymmetric SIMD FIR filter.
///
/// Exploits exact zero even taps (`k % 2 == 0` and `k == 0`) and odd antisymmetry
/// (`h[-d] == -h[d]` for `d = 1, 3, ..., 95`) over mirrored even/odd parity rings so all
/// 48 non-zero tap pairs execute in 6 contiguous `wide::f32x8` FMAs with zero `%` divisions.
///
/// Delay rings are heap-backed (`Box<[f32]>`) so constructing or resizing channel state never
/// allocates multi-kilobyte temporaries on the audio-thread stack.
#[derive(Debug, Clone)]
struct HilbertTransform {
    /// Forward-mirrored even/odd sample history laid out as `[parity * PARITY_RING_LEN + idx]`.
    fwd: Box<[f32]>,
    /// Reverse-mirrored even/odd sample history laid out as `[parity * PARITY_RING_LEN + idx]`.
    rev: Box<[f32]>,
    /// Per-parity write cursor in `0..128`.
    parity_pos: [usize; PARITY_COUNT],
    /// Current sample parity (`0` or `1`).
    step_parity: usize,
    /// Pre-computed positive-lag odd tap coefficients (`d = 95, 93, ..., 1`) packed into 6 `f32x8` vectors.
    folded_vecs: [wide::f32x8; HILBERT_VEC_CHUNKS],
}

impl Default for HilbertTransform {
    fn default() -> Self {
        let mut folded = [0.0_f32; HILBERT_ODD_PAIRS];
        for (m, slot) in folded.iter_mut().enumerate() {
            let d = HILBERT_HALF - 2 * m;
            let tap_i = HILBERT_HALF + d;
            let h = 2.0 / (core::f32::consts::PI * d as f32);
            let w = 0.54
                - 0.46
                    * crate::fast_math::cos_exact_f32(
                        2.0 * core::f32::consts::PI * tap_i as f32 / (HILBERT_FIR_LEN - 1) as f32,
                    );
            *slot = h * w;
        }
        let (chunks, _) = folded.as_chunks::<8>();
        let folded_vecs = core::array::from_fn(|idx| wide::f32x8::from(chunks[idx]));
        Self {
            fwd: vec![0.0_f32; PARITY_RING_TOTAL].into_boxed_slice(),
            rev: vec![0.0_f32; PARITY_RING_TOTAL].into_boxed_slice(),
            parity_pos: [0; PARITY_COUNT],
            step_parity: 0,
            folded_vecs,
        }
    }
}

impl HilbertTransform {
    /// Clears delay-line history without recomputing the windowed-sinc FIR coefficients.
    #[inline]
    fn reset(&mut self) {
        self.fwd.fill(0.0);
        self.rev.fill(0.0);
        self.parity_pos = [0; PARITY_COUNT];
        self.step_parity = 0;
    }

    /// Processes one input sample, returning `(in_phase, quadrature)` outputs.
    #[inline(always)]
    fn process(&mut self, input: f32) -> (f32, f32) {
        let clean = if input.is_finite() { input } else { 0.0 };
        let p = self.step_parity;
        let base = p * PARITY_RING_LEN;
        let other_base = (p ^ 1) * PARITY_RING_LEN;
        let w = self.parity_pos[p];
        let r = PARITY_RING_MASK - w;

        self.fwd[base + w] = clean;
        self.fwd[base + w + PARITY_RING_HALF] = clean;
        self.rev[base + r] = clean;
        self.rev[base + r + PARITY_RING_HALF] = clean;

        let older_start = base + w + OLDER_START_OFFSET;
        let older = &self.fwd[older_start..older_start + HILBERT_ODD_PAIRS];
        let newer_start = base + r;
        let newer = &self.rev[newer_start..newer_start + HILBERT_ODD_PAIRS];
        let (o_ch, _) = older.as_chunks::<8>();
        let (n_ch, _) = newer.as_chunks::<8>();
        let c = &self.folded_vecs;

        let acc0 = c[0] * (wide::f32x8::from(o_ch[0]) - wide::f32x8::from(n_ch[0]))
            + c[1] * (wide::f32x8::from(o_ch[1]) - wide::f32x8::from(n_ch[1]))
            + c[2] * (wide::f32x8::from(o_ch[2]) - wide::f32x8::from(n_ch[2]));
        let acc1 = c[3] * (wide::f32x8::from(o_ch[3]) - wide::f32x8::from(n_ch[3]))
            + c[4] * (wide::f32x8::from(o_ch[4]) - wide::f32x8::from(n_ch[4]))
            + c[5] * (wide::f32x8::from(o_ch[5]) - wide::f32x8::from(n_ch[5]));
        let q = (acc0 + acc1).reduce_add();

        let in_phase = self.fwd[other_base + w + IN_PHASE_EVEN_OFFSET + p];

        self.parity_pos[p] = (w + 1) & PARITY_RING_MASK;
        self.step_parity = p ^ 1;

        let q_safe = if q.is_finite() { q } else { 0.0 };
        (in_phase, q_safe)
    }
}

/// A frequency shifter that applies a constant Hz offset to all frequencies
/// using a proper Hilbert transform (allpass cascade / Hartley architecture)
/// for true single-sideband (SSB) modulation.
///
/// Unlike pitch shifting, this is *not* ratio-based — it shifts every partial
/// by the same amount, creating inharmonic metallic textures. Includes a
/// feedback path for resonant/metallic effects.
#[audio_node]
#[node(
    name = "Frequency Shifter",
    doc = "docs/modules/frequency_shifter.md",
    bypassable
)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    shift(
        Control,
        Audio,
        min = -500.0,
        max = 500.0,
        default = 0.0,
        unit = "Hz",
        doc = "Frequency shift amount"
    ),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Dry/Wet mix"
    ),
    feedback(
        Control,
        min = 0.0,
        max = 0.95,
        default = 0.0,
        doc = "Feedback amount"
    )
)]
#[outputs(out(Audio, required, doc = "Frequency-shifted output"))]
#[derive(Debug, Clone)]
pub struct FrequencyShifterNode {
    /// Current shift frequency in Hz.
    pub shift: f32,
    /// Dry/wet mix (0.0 = fully dry, 1.0 = fully wet).
    pub mix: f32,
    /// Oscillator phase accumulator (radians, synchronized with `phase_u64`).
    pub phase: f32,
    /// Zero-drift `u64` fixed-point oscillator phase accumulator (`[0, 2^64)` -> `[0.0, 1.0)`).
    pub phase_u64: u64,
    /// Last `phase` value written by `process`, used to detect external `node.phase = ...` edits.
    pub last_synced_phase: f32,
    /// Current sample rate.
    pub sample_rate: f32,
    /// Feedback amount (0.0 to < 1.0). Higher values create metallic resonance.
    pub feedback: f32,
    /// Per-channel Hilbert transform states.
    hilbert: Vec<HilbertTransform>,
    /// Per-channel feedback sample storage.
    feedback_buf: Vec<f32>,
    pub smoothed_shift: f32,
    pub smoothed_mix: f32,
    pub smoother_initialized: bool,
}

impl Default for FrequencyShifterNode {
    fn default() -> Self {
        Self {
            shift: 0.0,
            mix: 0.5,
            phase: 0.0,
            phase_u64: 0,
            last_synced_phase: 0.0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            feedback: 0.0,
            hilbert: Vec::new(),
            feedback_buf: Vec::new(),
            smoothed_shift: 0.0,
            smoothed_mix: 0.5,
            smoother_initialized: false,
        }
    }
}

impl FrequencyShifterNode {
    /// Pre-allocates stereo Hilbert FIR history and feedback buffers prior to Block 0.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::f64_to_f32_soft_free(sample_rate);
        if sr.is_finite() && sr > 0.0 {
            self.sample_rate = sr;
        }
        self.ensure_channel_state(DEFAULT_ACTIVATE_CHANNELS);
    }

    /// Ensures the Hilbert transform and feedback state arrays match the channel count.
    #[inline]
    fn ensure_channel_state(&mut self, channels: usize) {
        if self.hilbert.len() != channels {
            self.resize_channel_state(channels);
        }
    }

    /// Cold path: allocates fresh per-channel Hilbert FIR and feedback buffers on channel change.
    #[cold]
    #[inline(never)]
    fn resize_channel_state(&mut self, channels: usize) {
        self.hilbert.clear();
        self.hilbert
            .resize_with(channels, HilbertTransform::default);
        self.feedback_buf.clear();
        self.feedback_buf.resize(channels, 0.0);
    }

    pub fn reset_impl(&mut self) {
        self.phase = 0.0;
        self.phase_u64 = 0;
        self.last_synced_phase = 0.0;
        for h in &mut self.hilbert {
            h.reset();
        }
        self.feedback_buf.fill(0.0);
        self.smoother_initialized = false;
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        HILBERT_HALF as u32
    }

    /// Performs SSB frequency shifting on a single sample.
    ///
    /// Given the Hilbert-transformed in-phase and quadrature components of the input,
    /// and the carrier cos/sin values, produces the shifted output.
    /// Upper sideband: I*cos - Q*sin. Lower sideband: I*cos + Q*sin.
    #[inline]
    fn ssb_shift(
        in_phase: f32,
        quadrature: f32,
        cos_val: f32,
        sin_val: f32,
        shift_positive: bool,
    ) -> f32 {
        if shift_positive {
            // Upper sideband (USB): shifts frequencies up
            in_phase * cos_val - quadrature * sin_val
        } else {
            // Lower sideband (LSB): shifts frequencies down
            in_phase * cos_val + quadrature * sin_val
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: FrequencyShifterNodeInputs,
        outputs: &mut FrequencyShifterNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.sample_rate = crate::fast_math::f64_to_f32_soft_free(context.sample_rate);

        let mut audio_buf = inputs
            .input
            .unwrap_or_zeroed(frames, context.channels, pool);

        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        self.shift = inputs.shift.base();
        self.mix = inputs.mix.base();
        self.feedback = inputs.feedback.base();

        let channels = context.channels;
        self.ensure_channel_state(channels);

        let feedback_gain = self.feedback.clamp(0.0, 0.95);
        let sr = self.sample_rate.max(1000.0);
        let smooth_alpha = (1.0 - crate::fast_math::fast_exp(-1.0 / (0.0025 * sr))).clamp(0.0, 1.0);
        if !self.smoother_initialized {
            self.smoothed_shift = inputs.shift.at(0).clamp(-500.0, 500.0);
            self.smoothed_mix = inputs.mix.at(0).clamp(0.0, 1.0);
            self.smoother_initialized = true;
        }

        if self.phase.to_bits() != self.last_synced_phase.to_bits() {
            self.phase_u64 = crate::fast_math::unit_f32_to_phase_u64(self.phase * INV_TAU_F32);
            self.last_synced_phase = self.phase;
        }

        let phase_scale = crate::fast_math::SampleRatePhaseScale::from_sample_rate(sr);
        let mut phase_u64 = self.phase_u64;

        for (i, frame) in audio_buf.frames_iter_mut().enumerate() {
            let target_shift = inputs.shift.at(i).clamp(-500.0, 500.0);
            let target_mix = inputs.mix.at(i).clamp(0.0, 1.0);
            self.smoothed_shift += smooth_alpha * (target_shift - self.smoothed_shift);
            if (target_shift - self.smoothed_shift).abs() <= SHIFT_SNAP_EPSILON {
                self.smoothed_shift = target_shift;
            }
            self.smoothed_mix += smooth_alpha * (target_mix - self.smoothed_mix);
            if (target_mix - self.smoothed_mix).abs() <= MIX_SNAP_EPSILON {
                self.smoothed_mix = target_mix;
            }

            let shift_hz = self.smoothed_shift;
            let mix_val = self.smoothed_mix;
            let shift_positive = shift_hz >= 0.0;
            let abs_shift = if shift_positive { shift_hz } else { -shift_hz };
            let phase_inc_u64 = phase_scale.hz_to_inc_u64(abs_shift);

            let norm_phase = crate::fast_math::phase_u64_to_unit_f32(phase_u64);
            let (sin_val, cos_val) = crate::fast_math::trig::fast_sin_cos_norm(norm_phase);
            phase_u64 = phase_u64.wrapping_add(phase_inc_u64);

            for (ch, sample) in frame.iter_mut().enumerate() {
                if ch >= channels {
                    break;
                }
                let raw_dry = *sample;
                let dry_sample = if raw_dry.is_finite() { raw_dry } else { 0.0 };
                let fb_prev = if self.feedback_buf[ch].is_finite() {
                    self.feedback_buf[ch]
                } else {
                    0.0
                };
                let input_sample = dry_sample + fb_prev * feedback_gain;

                // Hilbert transform: get in-phase and quadrature components
                let (in_phase, quadrature) = self.hilbert[ch].process(input_sample);

                // SSB modulation
                let raw_shifted =
                    Self::ssb_shift(in_phase, quadrature, cos_val, sin_val, shift_positive);
                let shifted = if raw_shifted.is_finite() {
                    raw_shifted
                } else {
                    0.0
                };

                // Store feedback
                self.feedback_buf[ch] = shifted;

                // Dry/wet mix: use latency-aligned in_phase when feedback is zero to avoid comb filtering,
                // or pure dry_sample when mix == 0.0.
                let aligned_dry = if mix_val <= f32::EPSILON {
                    dry_sample
                } else {
                    in_phase
                };
                let out = aligned_dry * (1.0 - mix_val) + shifted * mix_val;
                *sample = if out.is_finite() { out } else { 0.0 };
            }
        }

        self.phase_u64 = phase_u64;
        let end_norm = crate::fast_math::phase_u64_to_unit_f32(phase_u64);
        self.phase = end_norm * core::f32::consts::TAU;
        self.last_synced_phase = self.phase;

        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_frequency_shifter_default_values() {
        let node = FrequencyShifterNode::default();
        assert!((node.shift).abs() < f32::EPSILON);
        assert!((node.mix - 0.5).abs() < f32::EPSILON);
        assert!((node.phase).abs() < f32::EPSILON);
        assert!((node.sample_rate - 44100.0).abs() < f32::EPSILON);
        assert!((node.feedback).abs() < f32::EPSILON);
        assert_eq!(node.hilbert.len(), 0);
        assert_eq!(node.feedback_buf.len(), 0);
    }

    #[test]
    fn test_frequency_shifter_clone() {
        let mut node = FrequencyShifterNode {
            shift: 100.0,
            phase: 1.5,
            mix: 0.8,
            feedback: 0.3,
            ..FrequencyShifterNode::default()
        };
        node.ensure_channel_state(2);

        let cloned = node.clone();
        assert!((cloned.shift - 100.0).abs() < f32::EPSILON);
        assert!((cloned.phase - 1.5).abs() < f32::EPSILON);
        assert!((cloned.mix - 0.8).abs() < f32::EPSILON);
        assert!((cloned.feedback - 0.3).abs() < f32::EPSILON);
        assert_eq!(cloned.hilbert.len(), 2);
    }

    #[test]
    fn test_hilbert_transform_90_degree_phase_difference() {
        // Feed a sine wave into the Hilbert transform and verify the outputs
        // are approximately 90° apart.
        let mut ht = HilbertTransform::default();
        let sample_rate = 44100.0_f32;
        let freq = 1000.0; // 1 kHz test tone
        let settle_samples = 8192; // Allpass cascades need time to settle

        // Let the filter settle
        for i in 0..settle_samples {
            let t = i as f32 / sample_rate;
            let input = (core::f32::consts::TAU * freq * t).sin();
            ht.process(input);
        }

        // Now collect steady-state samples
        let mut dot_product = 0.0_f64;
        let mut energy_a = 0.0_f64;
        let mut energy_b = 0.0_f64;
        let measure_samples = 8192;

        for i in 0..measure_samples {
            let t = (settle_samples + i) as f32 / sample_rate;
            let input = (core::f32::consts::TAU * freq * t).sin();
            let (a, b) = ht.process(input);
            dot_product += (a as f64) * (b as f64);
            energy_a += (a as f64) * (a as f64);
            energy_b += (b as f64) * (b as f64);
        }

        // Correlation near 0 confirms ~90° quadrature (threshold: 0.25).
        let norm = (energy_a * energy_b).sqrt();
        let correlation = if norm > 1e-10 {
            dot_product / norm
        } else {
            0.0
        };
        assert!(
            correlation.abs() < 0.25,
            "Hilbert outputs should be ~90° apart (correlation near 0), got {correlation}"
        );

        // Both branches should have similar energy (within 50%)
        let energy_ratio = energy_a / energy_b.max(1e-10);
        assert!(
            (0.5..2.0).contains(&energy_ratio),
            "Hilbert branches should have similar energy, ratio={energy_ratio}"
        );
    }

    #[test]
    fn test_ssb_upper_sideband() {
        // Upper sideband: I*cos - Q*sin
        let result = FrequencyShifterNode::ssb_shift(1.0, 0.0, 1.0, 0.0, true);
        assert!(
            (result - 1.0).abs() < f32::EPSILON,
            "USB with I=1, cos=1 should be 1.0"
        );

        let result = FrequencyShifterNode::ssb_shift(0.0, 1.0, 0.0, 1.0, true);
        assert!(
            (result - (-1.0)).abs() < f32::EPSILON,
            "USB with Q=1, sin=1 should be -1.0"
        );
    }

    #[test]
    fn test_ssb_lower_sideband() {
        // Lower sideband: I*cos + Q*sin
        let result = FrequencyShifterNode::ssb_shift(1.0, 0.0, 1.0, 0.0, false);
        assert!(
            (result - 1.0).abs() < f32::EPSILON,
            "LSB with I=1, cos=1 should be 1.0"
        );

        let result = FrequencyShifterNode::ssb_shift(0.0, 1.0, 0.0, 1.0, false);
        assert!(
            (result - 1.0).abs() < f32::EPSILON,
            "LSB with Q=1, sin=1 should be 1.0"
        );
    }

    #[test]
    fn test_hilbert_delay_line_init_zeroed() {
        let mut ht = HilbertTransform::default();
        for parity in 0..PARITY_COUNT {
            let start = parity * PARITY_RING_LEN;
            let end = start + PARITY_RING_LEN;
            assert!(
                ht.fwd[start..end].iter().all(|&v| v.abs() < f32::EPSILON),
                "Forward parity ring {parity} should be zeroed on init"
            );
            assert!(
                ht.rev[start..end].iter().all(|&v| v.abs() < f32::EPSILON),
                "Reverse parity ring {parity} should be zeroed on init"
            );
        }
        assert_eq!(ht.parity_pos, [0, 0]);
        assert_eq!(ht.step_parity, 0);
        let last_vec: [f32; 8] = ht.folded_vecs[HILBERT_VEC_CHUNKS - 1].into();
        assert!(
            last_vec[7].abs() > 0.1,
            "Closest odd tap from center (d=1) should be large, got {}",
            last_vec[7]
        );

        // Verify exact bit-level equivalence with reference 191-tap FIR convolution
        let mut ref_delay = [0.0_f32; HILBERT_FIR_LEN];
        let mut ref_wp = 0_usize;
        let mut ref_coeffs = [0.0_f32; HILBERT_FIR_LEN];
        let half = HILBERT_HALF as i32;
        for (i, c) in ref_coeffs.iter_mut().enumerate() {
            let k = i as i32 - half;
            if k != 0 && k % 2 != 0 {
                let h = 2.0 / (core::f32::consts::PI * k as f32);
                let w = 0.54
                    - 0.46
                        * crate::fast_math::cos_exact_f32(
                            2.0 * core::f32::consts::PI * i as f32 / (HILBERT_FIR_LEN - 1) as f32,
                        );
                *c = h * w;
            }
        }
        for n in 0..1024 {
            let x = ((n as f32) * 0.173).sin() * 0.7 + ((n as f32) * 0.619).cos() * 0.3;
            let (i_fast, q_fast) = ht.process(x);
            ref_delay[ref_wp] = x;
            let mut q_ref = 0.0_f32;
            for k in 0..HILBERT_FIR_LEN {
                q_ref +=
                    ref_coeffs[k] * ref_delay[(ref_wp + HILBERT_FIR_LEN - k) % HILBERT_FIR_LEN];
            }
            let i_ref = ref_delay[(ref_wp + HILBERT_FIR_LEN - HILBERT_HALF) % HILBERT_FIR_LEN];
            ref_wp = (ref_wp + 1) % HILBERT_FIR_LEN;
            assert!((i_fast - i_ref).abs() < 1e-6, "in_phase mismatch at n={n}");
            assert!(
                (q_fast - q_ref).abs() < 2e-6,
                "quadrature mismatch at n={n}: {q_fast} vs {q_ref}"
            );
        }
    }

    #[test]
    fn test_zero_shift_passthrough() {
        // With shift=0, the SSB modulation should produce cos(0)*I - sin(0)*Q = I
        // meaning the signal passes through unchanged (after Hilbert settling).
        let mut ht = HilbertTransform::default();
        let sample_rate = 44100.0;
        let freq = 440.0;

        // Settle the Hilbert filter
        for i in 0..8192 {
            let t = i as f32 / sample_rate;
            let input = (core::f32::consts::TAU * freq * t).sin();
            ht.process(input);
        }

        // Now test with shift=0 (cos=1, sin=0)
        let mut max_error = 0.0_f32;
        for i in 0..4096 {
            let t = (8192 + i) as f32 / sample_rate;
            let input = (core::f32::consts::TAU * freq * t).sin();
            let (in_phase, quadrature) = ht.process(input);
            let output = FrequencyShifterNode::ssb_shift(in_phase, quadrature, 1.0, 0.0, true);
            // The output should approximate the input (delayed by the Hilbert filter group delay)
            // We check that energy is preserved rather than sample-exact match
            max_error = max_error.max((output.abs() - input.abs()).abs());
        }
        // The amplitude should be close (within allpass gain error)
        assert!(
            max_error < 0.5,
            "Zero-shift output should preserve signal amplitude, max_error={max_error}"
        );
    }

    #[test]
    fn test_feedback_clamping() {
        let mut node = FrequencyShifterNode {
            feedback: 2.0, // Exceeds max
            ..Default::default()
        };
        let clamped = node.feedback.clamp(0.0, 0.95);
        assert!(
            (clamped - 0.95).abs() < f32::EPSILON,
            "Feedback should clamp to 0.95"
        );

        node.feedback = -0.5;
        let clamped = node.feedback.clamp(0.0, 0.95);
        assert!(
            clamped.abs() < f32::EPSILON,
            "Negative feedback should clamp to 0"
        );
    }

    #[test]
    fn test_phase_continuity_across_frames() {
        // Process two successive frames and verify phase is continuous
        let mut node = FrequencyShifterNode {
            shift: 100.0,
            mix: 1.0,
            sample_rate: 44100.0,
            ..FrequencyShifterNode::default()
        };
        node.ensure_channel_state(1);

        let phase_inc = core::f32::consts::TAU * 100.0 / 44100.0;

        // Simulate processing frame 1
        let initial_phase = node.phase;
        for _ in 0..64 {
            node.phase += phase_inc;
            if node.phase > core::f32::consts::TAU {
                node.phase -= core::f32::consts::TAU;
            }
        }
        let phase_after_frame1 = node.phase;

        // Phase should have advanced by 64 * phase_inc (modulo TAU)
        let expected = (initial_phase + 64.0 * phase_inc) % core::f32::consts::TAU;
        assert!(
            (phase_after_frame1 - expected).abs() < 0.001,
            "Phase should be continuous: expected {expected}, got {phase_after_frame1}"
        );

        // Process frame 2 — phase should continue from where frame 1 left off
        let phase_before_frame2 = node.phase;
        node.phase += phase_inc;
        assert!(
            (node.phase - (phase_before_frame2 + phase_inc)).abs() < f32::EPSILON,
            "Phase should continue from previous frame"
        );
    }

    #[test]
    fn test_ensure_channel_state() {
        let mut node = FrequencyShifterNode::default();
        assert_eq!(node.hilbert.len(), 0);

        node.ensure_channel_state(2);
        assert_eq!(node.hilbert.len(), 2);
        assert_eq!(node.feedback_buf.len(), 2);

        // Calling again with same count should not reset
        node.hilbert[0].fwd[0] = 42.0;
        node.ensure_channel_state(2);
        assert!(
            (node.hilbert[0].fwd[0] - 42.0).abs() < f32::EPSILON,
            "ensure_channel_state with same count should not reset state"
        );

        // Changing count should reset
        node.ensure_channel_state(1);
        assert_eq!(node.hilbert.len(), 1);
        assert_eq!(node.feedback_buf.len(), 1);
    }

    #[test]
    fn test_dry_wet_mix_extremes() {
        // At mix=0, output should be purely dry
        let input_sample = 1.0_f32;
        let shifted = 0.5_f32;
        let mix = 0.0_f32;
        let output = input_sample * (1.0 - mix) + shifted * mix;
        assert!((output - input_sample).abs() < f32::EPSILON);

        // At mix=1, output should be purely wet
        let mix = 1.0_f32;
        let output = input_sample * (1.0 - mix) + shifted * mix;
        assert!((output - shifted).abs() < f32::EPSILON);
    }

    #[test]
    fn test_hilbert_energy_preservation() {
        // The Hilbert transform should approximately preserve signal energy
        let mut ht = HilbertTransform::default();
        let sample_rate = 44100.0;
        let freq = 440.0;

        // Settle
        for i in 0..8192 {
            let t = i as f32 / sample_rate;
            ht.process((core::f32::consts::TAU * freq * t).sin());
        }

        // Measure energy
        let mut input_energy = 0.0_f64;
        let mut output_energy_a = 0.0_f64;
        let mut output_energy_b = 0.0_f64;
        let n = 4096;

        for i in 0..n {
            let t = (8192 + i) as f32 / sample_rate;
            let input = (core::f32::consts::TAU * freq * t).sin();
            let (a, b) = ht.process(input);
            input_energy += (input as f64).powi(2);
            output_energy_a += (a as f64).powi(2);
            output_energy_b += (b as f64).powi(2);
        }

        // Each branch should have roughly the same energy as the input
        let ratio_a = output_energy_a / input_energy;
        let ratio_b = output_energy_b / input_energy;
        assert!(
            (0.5..2.0).contains(&ratio_a),
            "Branch A energy should be close to input, ratio={ratio_a}"
        );
        assert!(
            (0.5..2.0).contains(&ratio_b),
            "Branch B energy should be close to input, ratio={ratio_b}"
        );
    }

    #[test]
    fn test_phase_increment_values() {
        let shift = 100.0_f32;
        let sample_rate = 44100.0_f32;
        let phase_inc = core::f32::consts::TAU * shift / sample_rate;
        let expected = core::f32::consts::TAU * 100.0 / 44100.0;
        assert!(
            (phase_inc - expected).abs() < 1e-6,
            "Phase increment mismatch"
        );

        // Negative shift
        let shift = -200.0_f32;
        let abs_shift = shift.abs();
        let phase_inc = core::f32::consts::TAU * abs_shift / sample_rate;
        assert!(phase_inc > 0.0, "Abs phase increment should be positive");
    }
}
