//! Real-time zero-allocation `PhaseVocoder` and `ElastiqueStretch` STFT kernels (`no_std + alloc`).
//!
//! Upgrades over classic phase vocoders:
//! - Fractional `f64` synthesis-hop remainder tracking eliminating integer-hop rounding A/V drift.
//! - Identity Phase Locking (IPL) around local spectral peaks (`±4` bins).
//! - Configurable transient energy & sensitivity detection snapping vertical phase coherence on attacks.
//! - 3-pass Röbel–Rodet True-Envelope real-cepstrum vocal-tract formant preservation (`F1`–`F4`).
//! - Zero-allocation `process_stereo_block` locking L/R master phase increments and transients so
//!   stereo imaging and Mid/Side balance never wander.

use alloc::{vec, vec::Vec};
use core::marker::PhantomData;

use num_complex::Complex;

#[cfg(not(feature = "std"))]
use crate::{dsp::microfft_wrapper::FftImpl, fast_math::FastMathExt};
#[cfg(feature = "std")]
use crate::{dsp::microfft_wrapper::FftImpl, fast_math::ext::FastMathExt};

/// Minimum allowed time stretch ratio.
pub const MIN_TIME_RATIO: f32 = 0.1;
/// Maximum allowed time stretch ratio.
pub const MAX_TIME_RATIO: f32 = 10.0;
/// Minimum allowed pitch shift ratio (below this, clamp).
const MIN_PITCH_RATIO: f32 = 0.01;
/// Default transient sensitivity (`0.5` reproduces historical `4.0×` / `3.0×` energy thresholds).
pub const DEFAULT_TRANSIENT_SENSITIVITY: f32 = 0.5;
/// Output accumulator size as a multiple of FFT size.
const OUTPUT_ACCUM_FACTOR: usize = 4;
/// Default divisor of FFT size determining the vocal-tract cepstral lifter cutoff quefrency (`~1.77 ms`).
pub const DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR: usize = 24;
/// Minimum allowed cepstral quefrency divisor.
const MIN_CEPSTRAL_QUEFRENCY_DIVISOR: usize = 8;
/// Maximum allowed cepstral quefrency divisor.
const MAX_CEPSTRAL_QUEFRENCY_DIVISOR: usize = 96;
/// Minimum low-quefrency bins retained by the cepstral formant lifter.
const MIN_CEPSTRAL_CUTOFF_BINS: usize = 8;
/// Number of Röbel–Rodet True-Envelope iterative cepstral refinement passes.
const TRUE_ENVELOPE_CEPSTRAL_PASSES: usize = 3;
/// Relative dynamic-range floor below the frame peak magnitude for log-spectrum computation (`-80 dB`).
const LOG_MAG_PEAK_REL_FLOOR: f32 = 1.0e-4;
/// Noise floor for formant envelope (prevents division by zero and `log(0)`).
const FORMANT_NOISE_FLOOR: f32 = 1e-6;
/// Minimum clamp for formant gain correction.
pub const FORMANT_GAIN_CLAMP_MIN: f32 = 1.5;
/// Maximum clamp for cepstral formant gain correction (`~27.6 dB` vocal formant range).
pub const FORMANT_GAIN_CLAMP_MAX: f32 = 24.0;
/// Maximum energy-normalization scale applied after formant re-coloring.
const MAX_FORMANT_RMS_NORM: f32 = 2.5;
/// Minimum energy-normalization scale applied after formant re-coloring.
const MIN_FORMANT_RMS_NORM: f32 = 0.4;
/// Epsilon for pitch ratio near-unity detection.
const PITCH_NEAR_UNITY_EPSILON: f32 = 0.001;

#[inline]
fn pv_transient_thresholds(sensitivity: f32) -> (f32, f32) {
    let s = if sensitivity.is_finite() {
        sensitivity.clamp(0.0, 1.0)
    } else {
        DEFAULT_TRANSIENT_SENSITIVITY
    };
    // Maps s=0.0 -> (6.4, 0.025), s=0.5 -> exact (4.0, 0.01), s=1.0 -> (1.6, 0.003).
    let mult = 6.4 - 4.8 * s;
    let floor = if s <= 0.5 {
        0.025 - 0.030 * s
    } else {
        0.010 - 0.014 * (s - 0.5)
    };
    (mult, floor.max(1.0e-4))
}

#[inline]
fn elastique_transient_thresholds(sensitivity: f32) -> (f32, f32) {
    let s = if sensitivity.is_finite() {
        sensitivity.clamp(0.0, 1.0)
    } else {
        DEFAULT_TRANSIENT_SENSITIVITY
    };
    // Maps s=0.0 -> (5.0, 0.09), s=0.5 -> exact (3.0, 0.05), s=1.0 -> (1.5, 0.01).
    let mult = if s <= 0.5 {
        5.0 - 4.0 * s
    } else {
        3.0 - 3.0 * (s - 0.5)
    };
    let floor = 0.09 - 0.08 * s;
    (mult, floor.max(1.0e-3))
}

/// Borrowed input and output sample slices for zero-allocation stereo block time-stretching.
#[derive(Debug)]
pub struct StereoBlockBuffers<'a> {
    /// Left-channel input samples.
    pub left_in: &'a [f32],
    /// Right-channel input samples.
    pub right_in: &'a [f32],
    /// Left-channel output destination slice.
    pub left_out: &'a mut [f32],
    /// Right-channel output destination slice.
    pub right_out: &'a mut [f32],
}

/// Phase Vocoder for real-time and offline time-stretching and pitch-shifting.
///
/// Implements:
/// 1. Identity Phase Locking (IPL) around spectral maxima to eliminate phasiness.
/// 2. Fractional `f64` synthesis-hop accumulation preventing cumulative A/V timing drift.
/// 3. Transient detection & vertical phase resets to prevent attack smearing.
/// 4. True-Envelope cepstral formant preservation for natural vocal/instrument pitch shifting.
/// 5. Zero-allocation stereo phase locking (`process_stereo_block`) preserving inter-channel phase.
#[derive(Clone)]
pub struct PhaseVocoder<F: FftImpl> {
    hop_size: usize,
    window: Vec<f32>,
    previous_phase: Vec<f32>,
    phase_accumulator: Vec<f32>,

    input_ring: Vec<f32>,
    input_write: usize,
    input_pending: usize,

    output_accum: Vec<f32>,
    pub(crate) output_read: usize,
    pub(crate) output_write: usize,
    pub(crate) initial_output_write: usize,
    synthesis_hop_rem: f64,

    complex_buf: Vec<Complex<f32>>,

    mag: Vec<f32>,
    phase: Vec<f32>,
    true_freq: Vec<f32>,
    peaks: Vec<bool>,
    peak_phase_diff: Vec<f32>,
    new_mag: Vec<f32>,
    new_phase: Vec<f32>,
    envelope: Vec<f32>,

    norm_factor: f32,
    prev_energy: f32,

    /// Minimum clamp for formant gain correction (configurable).
    pub formant_gain_clamp_min: f32,
    /// Maximum clamp for formant gain correction (configurable).
    pub formant_gain_clamp_max: f32,
    /// Transient locking sensitivity in `[0.0, 1.0]` (`0.5` default).
    pub transient_sensitivity: f32,
    /// Vocal-tract cepstral lifter divisor (`24` default; smaller retains finer spectral detail).
    pub cepstral_quefrency_divisor: usize,

    _fft: PhantomData<F>,
}

impl<F: FftImpl> core::fmt::Debug for PhaseVocoder<F> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PhaseVocoder")
            .field("fft_size", &F::SIZE)
            .field("hop_size", &self.hop_size)
            .finish_non_exhaustive()
    }
}

impl<F: FftImpl> PhaseVocoder<F> {
    /// Creates a new `PhaseVocoder` with `hop_size` analysis stride.
    #[must_use]
    pub fn new(hop_size: usize) -> Self {
        let fft_size = F::SIZE;
        let safe_hop = hop_size.clamp(1, fft_size);

        let mut window = vec![0.0f32; fft_size];
        for (i, w) in window.iter_mut().enumerate() {
            *w = 0.5
                - 0.5
                    * crate::fast_math::fast_cos(
                        core::f32::consts::PI * 2.0 * (i as f32) / (fft_size as f32 - 1.0),
                    );
        }

        let mut win_sq_sum = 0.0f32;
        let overlap_count = (fft_size / safe_hop).max(1);
        for i in 0..fft_size {
            let mut s = 0.0f32;
            for k in 0..overlap_count {
                let idx = (i + k * safe_hop) % fft_size;
                s += window[idx] * window[idx];
            }
            win_sq_sum = win_sq_sum.max(s);
        }
        let norm_factor = if win_sq_sum > 0.0 {
            1.0 / win_sq_sum
        } else {
            1.0
        };

        let output_accum_len = fft_size * OUTPUT_ACCUM_FACTOR;

        Self {
            hop_size: safe_hop,
            window,
            previous_phase: vec![0.0; fft_size],
            phase_accumulator: vec![0.0; fft_size],

            input_ring: vec![0.0; fft_size * 2],
            input_write: 0,
            input_pending: 0,

            output_accum: vec![0.0; output_accum_len],
            output_read: 0,
            output_write: 0,
            initial_output_write: 0,
            synthesis_hop_rem: 0.0,

            complex_buf: vec![Complex::new(0.0, 0.0); fft_size],

            mag: vec![0.0; fft_size],
            phase: vec![0.0; fft_size],
            true_freq: vec![0.0; fft_size],
            peaks: vec![false; fft_size],
            peak_phase_diff: vec![0.0; fft_size],
            new_mag: vec![0.0; fft_size],
            new_phase: vec![0.0; fft_size],
            envelope: vec![0.0; fft_size],

            norm_factor,
            prev_energy: 0.0,
            formant_gain_clamp_min: FORMANT_GAIN_CLAMP_MIN,
            formant_gain_clamp_max: FORMANT_GAIN_CLAMP_MAX,
            transient_sensitivity: DEFAULT_TRANSIENT_SENSITIVITY,
            cepstral_quefrency_divisor: DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR,
            _fft: PhantomData,
        }
    }

    /// Creates a streaming `PhaseVocoder` pre-primed by `hop_size` samples so causal OLA latency
    /// equals `F::SIZE` across every host block size (`1..=max_frames`).
    #[must_use]
    pub fn new_streaming(hop_size: usize) -> Self {
        let mut pv = Self::new(hop_size);
        pv.initial_output_write = pv.hop_size;
        pv.output_write = pv.hop_size;
        pv
    }

    /// Returns the causal STFT overlap-add latency in samples.
    #[inline]
    #[must_use]
    pub const fn latency_samples(&self) -> usize {
        F::SIZE.saturating_sub(self.hop_size) + self.initial_output_write
    }

    /// Resets all phase accumulators, fractional hop state, and OLA ring buffers.
    pub fn reset(&mut self) {
        self.previous_phase.fill(0.0);
        self.phase_accumulator.fill(0.0);
        self.input_ring.fill(0.0);
        self.input_write = 0;
        self.input_pending = 0;
        self.output_accum.fill(0.0);
        self.output_read = 0;
        self.output_write = self.initial_output_write;
        self.synthesis_hop_rem = 0.0;
        self.prev_energy = 0.0;
        self.mag.fill(0.0);
        self.phase.fill(0.0);
        self.true_freq.fill(0.0);
        self.peaks.fill(false);
        self.peak_phase_diff.fill(0.0);
        self.new_mag.fill(0.0);
        self.new_phase.fill(0.0);
        self.envelope.fill(0.0);
    }

    #[inline]
    fn next_fractional_synthesis_hop(&mut self, time_ratio: f32) -> usize {
        let exact =
            f64::from(self.hop_size as u32) * f64::from(time_ratio) + self.synthesis_hop_rem;
        let rounded = libm::round(exact).max(1.0);
        self.synthesis_hop_rem = exact - rounded;
        rounded as usize
    }

    /// Processes a mono block of audio samples with fractional-hop OLA and optional formant preservation.
    pub fn process_block(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        time_ratio: f32,
        pitch_ratio: f32,
        formant_preserve: bool,
    ) {
        let time_ratio = if time_ratio.is_finite() {
            time_ratio.clamp(MIN_TIME_RATIO, MAX_TIME_RATIO)
        } else {
            1.0
        };

        let analysis_hop = self.hop_size;
        let max_syn_hop = ((analysis_hop as f32 * time_ratio).fast_ceil().max(1.0) as usize) + 1;

        let ring_len = self.input_ring.len();
        let accum_len = self.output_accum.len();

        let mut in_idx = 0;
        let mut out_idx = 0;

        while out_idx < output.len() {
            let mut fed_this_step = false;
            while in_idx < input.len() && (!fed_this_step || self.output_read >= self.output_write)
            {
                if (self.output_write + max_syn_hop + F::SIZE).saturating_sub(self.output_read)
                    > accum_len
                {
                    break;
                }
                let raw_in = input[in_idx];
                self.input_ring[self.input_write % ring_len] =
                    if raw_in.is_finite() { raw_in } else { 0.0 };
                self.input_write += 1;
                self.input_pending += 1;
                in_idx += 1;
                fed_this_step = true;

                if self.input_pending >= analysis_hop {
                    self.input_pending -= analysis_hop;
                    let syn_hop = self.next_fractional_synthesis_hop(time_ratio);
                    self.process_frame(syn_hop, pitch_ratio, formant_preserve);
                }
            }

            if self.output_read < self.output_write {
                let read_pos = self.output_read % accum_len;
                let raw_out = self.output_accum[read_pos];
                output[out_idx] = if raw_out.is_finite() { raw_out } else { 0.0 };
                self.output_accum[read_pos] = 0.0;
                self.output_read += 1;
            } else {
                output[out_idx] = 0.0;
            }
            out_idx += 1;
        }

        while in_idx < input.len() {
            if (self.output_write + max_syn_hop + F::SIZE).saturating_sub(self.output_read)
                > accum_len
            {
                let read_pos = self.output_read % accum_len;
                self.output_accum[read_pos] = 0.0;
                self.output_read += 1;
            }
            let raw_in = input[in_idx];
            self.input_ring[self.input_write % ring_len] =
                if raw_in.is_finite() { raw_in } else { 0.0 };
            self.input_write += 1;
            self.input_pending += 1;
            in_idx += 1;

            if self.input_pending >= analysis_hop {
                self.input_pending -= analysis_hop;
                let syn_hop = self.next_fractional_synthesis_hop(time_ratio);
                self.process_frame(syn_hop, pitch_ratio, formant_preserve);
            }
        }
    }

    /// Processes a stereo `(left, right)` block pair with zero heap allocations and locked
    /// inter-channel phase deltas (`φ_R[k] - φ_L[k]` preserved across every STFT frame).
    pub fn process_stereo_block(
        &mut self,
        right: &mut Self,
        buffers: StereoBlockBuffers<'_>,
        time_ratio: f32,
        pitch_ratio: f32,
        formant_preserve: bool,
    ) {
        let StereoBlockBuffers {
            left_in,
            right_in,
            left_out,
            right_out,
        } = buffers;
        let time_ratio = if time_ratio.is_finite() {
            time_ratio.clamp(MIN_TIME_RATIO, MAX_TIME_RATIO)
        } else {
            1.0
        };
        let in_len = left_in.len().min(right_in.len());
        let out_len = left_out.len().min(right_out.len());
        let analysis_hop = self.hop_size;
        let max_syn_hop = ((analysis_hop as f32 * time_ratio).fast_ceil().max(1.0) as usize) + 1;
        let ring_len = self.input_ring.len();
        let accum_len = self.output_accum.len();

        let mut in_idx = 0;
        let mut out_idx = 0;

        while out_idx < out_len {
            let mut fed_this_step = false;
            while in_idx < in_len && (!fed_this_step || self.output_read >= self.output_write) {
                if (self.output_write + max_syn_hop + F::SIZE).saturating_sub(self.output_read)
                    > accum_len
                {
                    break;
                }
                let l_s = left_in[in_idx];
                let r_s = right_in[in_idx];
                let pos = self.input_write % ring_len;
                self.input_ring[pos] = if l_s.is_finite() { l_s } else { 0.0 };
                right.input_ring[pos] = if r_s.is_finite() { r_s } else { 0.0 };
                self.input_write += 1;
                right.input_write = self.input_write;
                self.input_pending += 1;
                right.input_pending = self.input_pending;
                in_idx += 1;
                fed_this_step = true;

                if self.input_pending >= analysis_hop {
                    self.input_pending -= analysis_hop;
                    right.input_pending = self.input_pending;
                    let syn_hop = self.next_fractional_synthesis_hop(time_ratio);
                    right.synthesis_hop_rem = self.synthesis_hop_rem;
                    self.process_stereo_frame(right, syn_hop, pitch_ratio, formant_preserve);
                }
            }

            if self.output_read < self.output_write {
                let read_pos = self.output_read % accum_len;
                let l_out = self.output_accum[read_pos];
                let r_out = right.output_accum[read_pos];
                left_out[out_idx] = if l_out.is_finite() { l_out } else { 0.0 };
                right_out[out_idx] = if r_out.is_finite() { r_out } else { 0.0 };
                self.output_accum[read_pos] = 0.0;
                right.output_accum[read_pos] = 0.0;
                self.output_read += 1;
                right.output_read = self.output_read;
            } else {
                left_out[out_idx] = 0.0;
                right_out[out_idx] = 0.0;
            }
            out_idx += 1;
        }

        while in_idx < in_len {
            if (self.output_write + max_syn_hop + F::SIZE).saturating_sub(self.output_read)
                > accum_len
            {
                let read_pos = self.output_read % accum_len;
                self.output_accum[read_pos] = 0.0;
                right.output_accum[read_pos] = 0.0;
                self.output_read += 1;
                right.output_read = self.output_read;
            }
            let l_s = left_in[in_idx];
            let r_s = right_in[in_idx];
            let pos = self.input_write % ring_len;
            self.input_ring[pos] = if l_s.is_finite() { l_s } else { 0.0 };
            right.input_ring[pos] = if r_s.is_finite() { r_s } else { 0.0 };
            self.input_write += 1;
            right.input_write = self.input_write;
            self.input_pending += 1;
            right.input_pending = self.input_pending;
            in_idx += 1;

            if self.input_pending >= analysis_hop {
                self.input_pending -= analysis_hop;
                right.input_pending = self.input_pending;
                let syn_hop = self.next_fractional_synthesis_hop(time_ratio);
                right.synthesis_hop_rem = self.synthesis_hop_rem;
                self.process_stereo_frame(right, syn_hop, pitch_ratio, formant_preserve);
            }
        }
    }

    fn process_stereo_frame(
        &mut self,
        right: &mut Self,
        synthesis_hop: usize,
        pitch_ratio: f32,
        formant_preserve: bool,
    ) {
        let pitch_ratio = if pitch_ratio.is_finite() && pitch_ratio > MIN_PITCH_RATIO {
            pitch_ratio
        } else {
            MIN_PITCH_RATIO
        };
        let n = F::SIZE;
        let analysis_hop = self.hop_size;
        let freq_per_bin = core::f32::consts::TAU / (n as f32);

        let energy_l = self.window_and_analyze(n);
        let energy_r = right.window_and_analyze(n);
        let combined_energy = f32::midpoint(energy_l, energy_r);

        let (mult, floor) = pv_transient_thresholds(self.transient_sensitivity);
        let is_transient = combined_energy > self.prev_energy * mult && combined_energy > floor;
        self.prev_energy = combined_energy;
        right.prev_energy = combined_energy;

        if is_transient {
            self.phase_accumulator[..n].copy_from_slice(&self.phase[..n]);
            right.phase_accumulator[..n].copy_from_slice(&right.phase[..n]);
        } else {
            const SUBORDINATE_LOCK_MIN_RATIO: f32 = 0.25;
            // Use joint stereo magnitude `(|L| + |R|)` for peak detection and per-bin dominant
            // channel for master phase evolution (reusing pre-allocated scratch buffers so this
            // path stays allocation-free), then lock the subordinate channel's inter-channel delta.
            for k in 0..n {
                let use_right = right.mag[k] > self.mag[k];
                right.peaks[k] = use_right;
                right.new_mag[k] = self.mag[k] + right.mag[k];
                if use_right {
                    self.new_mag[k] = right.phase[k];
                    self.new_phase[k] = right.previous_phase[k];
                    right.new_phase[k] = right.phase_accumulator[k];
                } else {
                    self.new_mag[k] = self.phase[k];
                    self.new_phase[k] = self.previous_phase[k];
                    right.new_phase[k] = self.phase_accumulator[k];
                }
            }
            Self::calculate_phases_tonal(&mut TonalPhaseParams {
                n,
                analysis_hop,
                synthesis_hop,
                freq_per_bin,
                phase: &self.new_mag,
                mag: &right.new_mag,
                previous_phase: &self.new_phase,
                phase_accumulator: &mut right.new_phase,
                true_freq: &mut self.true_freq,
                peaks: &mut self.peaks,
                peak_phase_diff: &mut self.peak_phase_diff,
            });
            let two_pi = core::f32::consts::TAU;
            let hop_ratio = synthesis_hop as f32 / analysis_hop as f32;
            for k in 0..n {
                let master_out = right.new_phase[k];
                let (master, sub) = if right.peaks[k] {
                    (&mut *right, &mut *self)
                } else {
                    (&mut *self, &mut *right)
                };
                master.phase_accumulator[k] = master_out;
                let mut next = if sub.mag[k] >= master.mag[k] * SUBORDINATE_LOCK_MIN_RATIO {
                    master_out + (sub.phase[k] - master.phase[k])
                } else {
                    let expected = freq_per_bin * (k as f32) * (analysis_hop as f32);
                    let mut delta = sub.phase[k] - sub.previous_phase[k] - expected;
                    delta -= two_pi * (delta / two_pi).fast_round();
                    sub.phase_accumulator[k] + (expected + delta) * hop_ratio
                };
                next -= two_pi * (next / two_pi).fast_floor();
                sub.phase_accumulator[k] = next;
            }
        }

        self.previous_phase[..n].copy_from_slice(&self.phase[..n]);
        right.previous_phase[..n].copy_from_slice(&right.phase[..n]);

        self.finish_formant_and_ola(n, synthesis_hop, pitch_ratio, formant_preserve);
        right.cepstral_quefrency_divisor = self.cepstral_quefrency_divisor;
        right.finish_formant_and_ola(n, synthesis_hop, pitch_ratio, formant_preserve);
    }

    fn process_frame(&mut self, synthesis_hop: usize, pitch_ratio: f32, formant_preserve: bool) {
        let pitch_ratio = if pitch_ratio.is_finite() && pitch_ratio > MIN_PITCH_RATIO {
            pitch_ratio
        } else {
            MIN_PITCH_RATIO
        };
        let n = F::SIZE;
        let analysis_hop = self.hop_size;
        let freq_per_bin = core::f32::consts::PI * 2.0 / n as f32;

        let current_energy = self.window_and_analyze(n);

        let (mult, floor) = pv_transient_thresholds(self.transient_sensitivity);
        let is_transient = current_energy > self.prev_energy * mult && current_energy > floor;
        self.prev_energy = current_energy;

        if is_transient {
            self.phase_accumulator[..n].copy_from_slice(&self.phase[..n]);
            for (k, tf) in self.true_freq[..n].iter_mut().enumerate() {
                *tf = freq_per_bin * k as f32;
            }
        } else {
            Self::calculate_phases_tonal(&mut TonalPhaseParams {
                n,
                analysis_hop,
                synthesis_hop,
                freq_per_bin,
                phase: &self.phase,
                mag: &self.mag,
                previous_phase: &self.previous_phase,
                phase_accumulator: &mut self.phase_accumulator,
                true_freq: &mut self.true_freq,
                peaks: &mut self.peaks,
                peak_phase_diff: &mut self.peak_phase_diff,
            });
        }

        self.previous_phase[..n].copy_from_slice(&self.phase[..n]);
        self.finish_formant_and_ola(n, synthesis_hop, pitch_ratio, formant_preserve);
    }

    fn finish_formant_and_ola(
        &mut self,
        n: usize,
        synthesis_hop: usize,
        pitch_ratio: f32,
        formant_preserve: bool,
    ) {
        Self::apply_formant_preservation(&mut FormantParams {
            n,
            pitch_ratio,
            formant_preserve,
            cepstral_divisor: self.cepstral_quefrency_divisor,
            mag: &self.mag,
            phase_accumulator: &self.phase_accumulator,
            envelope: &mut self.envelope,
            log_mag_scratch: &mut self.true_freq,
            cepstrum_scratch: &mut self.complex_buf,
            new_mag: &mut self.new_mag,
            new_phase: &mut self.new_phase,
            formant_gain_clamp_min: self.formant_gain_clamp_min,
            formant_gain_clamp_max: self.formant_gain_clamp_max,
        });

        self.reconstruct_complex(n);
        self.synthesize_and_overlap_add(n, synthesis_hop);
    }

    fn window_and_analyze(&mut self, n: usize) -> f32 {
        let ring_len = self.input_ring.len();
        let read_start = self.input_write.wrapping_sub(n);
        for i in 0..n {
            let ring_idx = (read_start.wrapping_add(i)) % ring_len;
            let windowed = self.input_ring[ring_idx] * self.window[i];
            self.complex_buf[i] = Complex::new(windowed, 0.0);
        }

        F::forward(&mut self.complex_buf[..]);

        let mut current_energy = 0.0;
        for (k, c) in self.complex_buf[..n].iter().enumerate() {
            let re = c.re;
            let im = c.im;
            self.mag[k] = (re * re + im * im).fast_sqrt();
            self.phase[k] = libm::atan2f(im, re);
            current_energy += self.mag[k] * self.mag[k];
        }
        current_energy
    }

    fn reconstruct_complex(&mut self, n: usize) {
        for ((c, &m), &p) in self.complex_buf[..n]
            .iter_mut()
            .zip(self.new_mag[..n].iter())
            .zip(self.new_phase[..n].iter())
        {
            *c = Complex::new(
                m * crate::fast_math::fast_cos(p),
                m * crate::fast_math::fast_sin(p),
            );
        }
    }

    fn synthesize_and_overlap_add(&mut self, n: usize, synthesis_hop: usize) {
        let accum_len = self.output_accum.len();

        F::inverse(&mut self.complex_buf[..]);

        for (i, (c, &w)) in self.complex_buf[..n]
            .iter()
            .zip(self.window[..n].iter())
            .enumerate()
        {
            let sample = c.re * w * self.norm_factor;
            if sample.is_finite() {
                let write_pos = (self.output_write + i) % accum_len;
                self.output_accum[write_pos] += sample;
            }
        }

        self.output_write += synthesis_hop;
    }

    fn calculate_phases_tonal(p: &mut TonalPhaseParams<'_>) {
        let two_pi = core::f32::consts::PI * 2.0;

        p.peaks[..p.n].fill(false);
        for k in 2..p.n - 2 {
            if p.mag[k] > p.mag[k - 1]
                && p.mag[k] > p.mag[k + 1]
                && p.mag[k] > p.mag[k - 2]
                && p.mag[k] > p.mag[k + 2]
            {
                p.peaks[k] = true;
            }
        }

        p.peak_phase_diff[..p.n].fill(0.0);
        for k in 0..p.n {
            let expected = p.freq_per_bin * k as f32 * p.analysis_hop as f32;
            let mut delta = p.phase[k] - p.previous_phase[k] - expected;
            delta -= two_pi * (delta / two_pi).fast_round();
            p.true_freq[k] = expected + delta;
            if p.peaks[k] {
                p.peak_phase_diff[k] = delta;
            }
        }

        for k in 0..p.n {
            let mut nearest_peak = k;
            let mut min_dist = p.n;
            let start = k.saturating_sub(4);
            let end = (k + 4).min(p.n - 1);
            for (offset, &is_peak) in p.peaks[start..=end].iter().enumerate() {
                if is_peak {
                    let idx = start + offset;
                    let dist = k.abs_diff(idx);
                    if dist < min_dist {
                        min_dist = dist;
                        nearest_peak = idx;
                    }
                }
            }

            if min_dist < p.n {
                let expected = p.freq_per_bin * k as f32 * p.analysis_hop as f32;
                p.true_freq[k] = expected + p.peak_phase_diff[nearest_peak];
            }

            let mut new_phase = p.phase_accumulator[k]
                + p.true_freq[k] * (p.synthesis_hop as f32 / p.analysis_hop as f32);

            new_phase -= two_pi * (new_phase / two_pi).fast_floor();
            p.phase_accumulator[k] = new_phase;
        }
    }

    fn apply_formant_preservation(f: &mut FormantParams<'_>) {
        f.new_mag[..f.n].fill(0.0);
        f.new_phase[..f.n].fill(0.0);

        let apply_envelope = (f.pitch_ratio - 1.0).abs() > PITCH_NEAR_UNITY_EPSILON
            || (f.formant_preserve && f.cepstral_divisor != DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR);
        if (f.pitch_ratio - 1.0).abs() > PITCH_NEAR_UNITY_EPSILON {
            f.envelope[..f.n].fill(0.0);
            if f.formant_preserve {
                extract_cepstral_envelope_with_divisor::<F>(
                    &f.mag[..f.n],
                    &mut f.envelope[..f.n],
                    &mut f.log_mag_scratch[..f.n],
                    &mut f.cepstrum_scratch[..f.n],
                    f.cepstral_divisor,
                );
            }

            let half = f.n / 2;
            let max_g = f
                .formant_gain_clamp_max
                .max(f.formant_gain_clamp_min)
                .max(0.01);
            let min_g = (1.0 / max_g).min(1.0);
            let mut raw_energy = 0.0_f32;
            let mut shaped_energy = 0.0_f32;

            for k in 0..half {
                let source_bin_f = k as f32 / f.pitch_ratio;
                let source_bin = source_bin_f as usize;
                let frac = source_bin_f - source_bin as f32;

                if source_bin + 1 < half {
                    let raw_m = f.mag[source_bin] * (1.0 - frac) + f.mag[source_bin + 1] * frac;
                    let mut m = raw_m;
                    let p0 = f.phase_accumulator[source_bin];
                    let p1 = f.phase_accumulator[source_bin + 1];
                    let mut diff = p1 - p0;
                    diff -= core::f32::consts::TAU * (diff / core::f32::consts::TAU).fast_round();
                    let mut p = p0 + diff * frac;
                    p -= core::f32::consts::TAU * (p / core::f32::consts::TAU).fast_floor();

                    if f.formant_preserve {
                        let orig_env = f.envelope[source_bin] * (1.0 - frac)
                            + f.envelope[source_bin + 1] * frac;
                        if orig_env > FORMANT_NOISE_FLOOR {
                            let target_env = f.envelope[k].max(FORMANT_NOISE_FLOOR);
                            let gain = (target_env / orig_env).clamp(min_g, max_g);
                            m = raw_m * gain;
                        }
                    }

                    raw_energy += raw_m * raw_m;
                    shaped_energy += m * m;
                    f.new_mag[k] = m;
                    f.new_phase[k] = p;
                    if k > 0 {
                        f.new_mag[f.n - k] = m;
                        f.new_phase[f.n - k] = -p;
                    }
                }
            }

            if f.formant_preserve
                && shaped_energy > FORMANT_NOISE_FLOOR * FORMANT_NOISE_FLOOR
                && raw_energy > FORMANT_NOISE_FLOOR * FORMANT_NOISE_FLOOR
            {
                let norm = (raw_energy / shaped_energy)
                    .fast_sqrt()
                    .clamp(MIN_FORMANT_RMS_NORM, MAX_FORMANT_RMS_NORM);
                for k in 0..half {
                    let scaled = f.new_mag[k] * norm;
                    f.new_mag[k] = scaled;
                    if k > 0 {
                        f.new_mag[f.n - k] = scaled;
                    }
                }
            }
        } else if apply_envelope {
            // Unity-pitch Texture mode: gently blend spectral magnitudes toward smooth cepstral envelope.
            extract_cepstral_envelope_with_divisor::<F>(
                &f.mag[..f.n],
                &mut f.envelope[..f.n],
                &mut f.log_mag_scratch[..f.n],
                &mut f.cepstrum_scratch[..f.n],
                f.cepstral_divisor,
            );
            let blend = 0.18_f32;
            for k in 0..f.n {
                f.new_mag[k] = f.mag[k] * (1.0 - blend) + f.envelope[k] * blend;
            }
            f.new_phase[..f.n].copy_from_slice(&f.phase_accumulator[..f.n]);
        } else {
            f.new_mag[..f.n].copy_from_slice(&f.mag[..f.n]);
            f.new_phase[..f.n].copy_from_slice(&f.phase_accumulator[..f.n]);
        }
    }
}

/// Extracts a smooth vocal-tract formant spectral envelope `E[k]` via zero-allocation iterative
/// True-Envelope real-cepstrum liftering (`E[k] = exp(FFT(lifter(IFFT(log|X[k]|))))`, `M40.2`).
pub fn extract_cepstral_envelope<F: FftImpl>(
    mag: &[f32],
    env_out: &mut [f32],
    log_mag_scratch: &mut [f32],
    cepstrum_buf: &mut [Complex<f32>],
) {
    extract_cepstral_envelope_with_divisor::<F>(
        mag,
        env_out,
        log_mag_scratch,
        cepstrum_buf,
        DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR,
    );
}

/// Extracts a True-Envelope cepstral formant spectral envelope using a custom quefrency divisor.
pub fn extract_cepstral_envelope_with_divisor<F: FftImpl>(
    mag: &[f32],
    env_out: &mut [f32],
    log_mag_scratch: &mut [f32],
    cepstrum_buf: &mut [Complex<f32>],
    cepstral_divisor: usize,
) {
    let n = F::SIZE;
    if mag.len() < n
        || env_out.len() < n
        || log_mag_scratch.len() < n
        || cepstrum_buf.len() < n
        || n < 16
    {
        return;
    }
    let half = n / 2;
    let mut peak = FORMANT_NOISE_FLOOR;
    for &m in &mag[..=half] {
        if m.is_finite() && m > peak {
            peak = m;
        }
    }
    if peak <= FORMANT_NOISE_FLOOR * 2.0 {
        env_out[..n].fill(FORMANT_NOISE_FLOOR);
        return;
    }
    let floor = (peak * LOG_MAG_PEAK_REL_FLOOR).max(FORMANT_NOISE_FLOOR);
    for k in 0..=half {
        let m = if mag[k].is_finite() {
            mag[k].max(floor)
        } else {
            floor
        };
        let lm = libm::logf(m);
        log_mag_scratch[k] = lm;
        env_out[k] = lm;
        if k > 0 && k < half {
            log_mag_scratch[n - k] = lm;
            env_out[n - k] = lm;
        }
    }

    let safe_div = cepstral_divisor.clamp(
        MIN_CEPSTRAL_QUEFRENCY_DIVISOR,
        MAX_CEPSTRAL_QUEFRENCY_DIVISOR,
    );
    let q_cut = (n / safe_div).clamp(MIN_CEPSTRAL_CUTOFF_BINS, n / 4);
    let inv_q_cut = core::f32::consts::PI / (q_cut as f32);

    for pass in 0..TRUE_ENVELOPE_CEPSTRAL_PASSES {
        for (slot, &lm) in cepstrum_buf[..n].iter_mut().zip(env_out[..n].iter()) {
            *slot = Complex::new(lm, 0.0);
        }
        F::inverse(&mut cepstrum_buf[..n]);

        for q in 1..q_cut {
            let w = f32::midpoint(1.0, crate::fast_math::fast_cos((q as f32) * inv_q_cut));
            cepstrum_buf[q].re *= w;
            cepstrum_buf[q].im = 0.0;
            cepstrum_buf[n - q].re *= w;
            cepstrum_buf[n - q].im = 0.0;
        }
        cepstrum_buf[0].im = 0.0;
        for slot in &mut cepstrum_buf[q_cut..=(n - q_cut)] {
            *slot = Complex::new(0.0, 0.0);
        }

        F::forward(&mut cepstrum_buf[..n]);

        let is_final = pass + 1 == TRUE_ENVELOPE_CEPSTRAL_PASSES;
        for k in 0..=half {
            let smoothed = cepstrum_buf[k].re;
            let val = if is_final {
                libm::expf(smoothed.clamp(-20.0, 20.0)).max(FORMANT_NOISE_FLOOR)
            } else {
                log_mag_scratch[k].max(smoothed)
            };
            env_out[k] = val;
            if k > 0 && k < half {
                env_out[n - k] = val;
            }
        }
    }
}

struct TonalPhaseParams<'a> {
    n: usize,
    analysis_hop: usize,
    synthesis_hop: usize,
    freq_per_bin: f32,
    phase: &'a [f32],
    mag: &'a [f32],
    previous_phase: &'a [f32],
    phase_accumulator: &'a mut [f32],
    true_freq: &'a mut [f32],
    peaks: &'a mut [bool],
    peak_phase_diff: &'a mut [f32],
}

struct FormantParams<'a> {
    n: usize,
    pitch_ratio: f32,
    formant_preserve: bool,
    cepstral_divisor: usize,
    mag: &'a [f32],
    phase_accumulator: &'a [f32],
    envelope: &'a mut [f32],
    log_mag_scratch: &'a mut [f32],
    cepstrum_scratch: &'a mut [Complex<f32>],
    new_mag: &'a mut [f32],
    new_phase: &'a mut [f32],
    formant_gain_clamp_min: f32,
    formant_gain_clamp_max: f32,
}

/// Transient-aware STFT time-stretching and pitch-shifting wrapper (`ElastiqueStretch`).
#[derive(Clone)]
pub struct ElastiqueStretch<F: FftImpl> {
    pub tonal_vocoder: PhaseVocoder<F>,
    pub is_transient_active: bool,
    pub prev_energy: f32,
    /// Minimum clamp for formant gain correction (configurable).
    pub formant_gain_clamp_min: f32,
    /// Maximum clamp for formant gain correction (configurable).
    pub formant_gain_clamp_max: f32,
    /// Transient locking sensitivity in `[0.0, 1.0]` (`0.5` default).
    pub transient_sensitivity: f32,
    /// Cepstral quefrency divisor (`24` default).
    pub cepstral_quefrency_divisor: usize,
}

impl<F: FftImpl> core::fmt::Debug for ElastiqueStretch<F> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ElastiqueStretch")
            .field("tonal_vocoder", &self.tonal_vocoder)
            .finish_non_exhaustive()
    }
}

impl<F: FftImpl> ElastiqueStretch<F> {
    #[must_use]
    pub fn new(hop_size: usize) -> Self {
        Self {
            tonal_vocoder: PhaseVocoder::new(hop_size),
            is_transient_active: false,
            prev_energy: 0.0,
            formant_gain_clamp_min: FORMANT_GAIN_CLAMP_MIN,
            formant_gain_clamp_max: FORMANT_GAIN_CLAMP_MAX,
            transient_sensitivity: DEFAULT_TRANSIENT_SENSITIVITY,
            cepstral_quefrency_divisor: DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR,
        }
    }

    /// Creates a streaming `ElastiqueStretch` with block-size-invariant `F::SIZE` causal latency.
    #[must_use]
    pub fn new_streaming(hop_size: usize) -> Self {
        Self {
            tonal_vocoder: PhaseVocoder::new_streaming(hop_size),
            is_transient_active: false,
            prev_energy: 0.0,
            formant_gain_clamp_min: FORMANT_GAIN_CLAMP_MIN,
            formant_gain_clamp_max: FORMANT_GAIN_CLAMP_MAX,
            transient_sensitivity: DEFAULT_TRANSIENT_SENSITIVITY,
            cepstral_quefrency_divisor: DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR,
        }
    }

    /// Returns the causal overlap-add latency in samples.
    #[inline]
    #[must_use]
    pub const fn latency_samples(&self) -> usize {
        self.tonal_vocoder.latency_samples()
    }

    #[inline]
    pub fn reset(&mut self) {
        self.tonal_vocoder.reset();
        self.is_transient_active = false;
        self.prev_energy = 0.0;
    }

    const fn sync_vocoder_settings(&mut self) {
        self.tonal_vocoder.formant_gain_clamp_min = self.formant_gain_clamp_min;
        self.tonal_vocoder.formant_gain_clamp_max = self.formant_gain_clamp_max;
        self.tonal_vocoder.transient_sensitivity = self.transient_sensitivity;
        self.tonal_vocoder.cepstral_quefrency_divisor = self.cepstral_quefrency_divisor;
    }

    fn blend_transient_detail(input: &[f32], output: &mut [f32], sensitivity: f32) {
        if input.is_empty() || output.is_empty() {
            return;
        }
        let in_len = input.len();
        let out_len = output.len();
        let step = (in_len as f32) / (out_len as f32);
        let denom = (out_len.saturating_sub(1)).max(1) as f32;
        let peak_mix = (0.15 + 0.30 * sensitivity.clamp(0.0, 1.0)).clamp(0.05, 0.45);
        for (i, out_sample) in output.iter_mut().enumerate() {
            let src_pos = (i as f32) * step;
            let idx0 = (src_pos as usize).min(in_len - 1);
            let idx1 = (idx0 + 1).min(in_len - 1);
            let frac = src_pos - (idx0 as f32);
            let s0 = if input[idx0].is_finite() {
                input[idx0]
            } else {
                0.0
            };
            let s1 = if input[idx1].is_finite() {
                input[idx1]
            } else {
                0.0
            };
            let transient_sample = s0 + frac * (s1 - s0);
            let w = if out_len > 1 {
                0.5 - 0.5 * crate::fast_math::fast_cos(core::f32::consts::TAU * (i as f32) / denom)
            } else {
                0.0
            };
            let mix = peak_mix * w;
            *out_sample = *out_sample * (1.0 - mix) + transient_sample * mix;
        }
    }

    pub fn process_block(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        time_ratio: f32,
        pitch_ratio: f32,
        formant_preserve: bool,
    ) {
        let mut energy = 0.0;
        for &x in input {
            let clean = if x.is_finite() { x } else { 0.0 };
            energy += clean * clean;
        }

        let (mult, floor) = elastique_transient_thresholds(self.transient_sensitivity);
        let is_transient = energy > self.prev_energy * mult && energy > floor;
        self.prev_energy = energy;
        self.is_transient_active = is_transient;

        self.sync_vocoder_settings();
        self.tonal_vocoder
            .process_block(input, output, time_ratio, pitch_ratio, formant_preserve);

        // Preserve exact block-size-invariant causal latency in streaming mode (`initial_output_write > 0`).
        if self.is_transient_active
            && self.tonal_vocoder.initial_output_write == 0
            && self.tonal_vocoder.output_write > 0
        {
            Self::blend_transient_detail(input, output, self.transient_sensitivity);
        }
    }

    /// Processes a stereo `(left, right)` block pair with locked inter-channel phase deltas
    /// and shared stereo transient detection (`0` heap allocations).
    pub fn process_stereo_block(
        &mut self,
        right: &mut Self,
        buffers: StereoBlockBuffers<'_>,
        time_ratio: f32,
        pitch_ratio: f32,
        formant_preserve: bool,
    ) {
        let mut energy = 0.0;
        let n = buffers.left_in.len().min(buffers.right_in.len());
        for i in 0..n {
            let l = if buffers.left_in[i].is_finite() {
                buffers.left_in[i]
            } else {
                0.0
            };
            let r = if buffers.right_in[i].is_finite() {
                buffers.right_in[i]
            } else {
                0.0
            };
            energy += f32::midpoint(l * l, r * r);
        }
        let (mult, floor) = elastique_transient_thresholds(self.transient_sensitivity);
        let is_transient = energy > self.prev_energy * mult && energy > floor;
        self.prev_energy = energy;
        right.prev_energy = energy;
        self.is_transient_active = is_transient;
        right.is_transient_active = is_transient;

        self.sync_vocoder_settings();
        right.formant_gain_clamp_min = self.formant_gain_clamp_min;
        right.formant_gain_clamp_max = self.formant_gain_clamp_max;
        right.transient_sensitivity = self.transient_sensitivity;
        right.cepstral_quefrency_divisor = self.cepstral_quefrency_divisor;
        right.sync_vocoder_settings();

        self.tonal_vocoder.process_stereo_block(
            &mut right.tonal_vocoder,
            buffers,
            time_ratio,
            pitch_ratio,
            formant_preserve,
        );
    }
}
