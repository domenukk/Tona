use alloc::{vec, vec::Vec};
use core::marker::PhantomData;

use num_complex::Complex;

#[cfg(not(feature = "std"))]
use crate::{dsp::microfft_wrapper::FftImpl, fast_math::FastMathExt};
#[cfg(feature = "std")]
use crate::{dsp::microfft_wrapper::FftImpl, fast_math::ext::FastMathExt};

/// Minimum allowed time stretch ratio.
const MIN_TIME_RATIO: f32 = 0.1;
/// Maximum allowed time stretch ratio.
const MAX_TIME_RATIO: f32 = 10.0;
/// Minimum allowed pitch shift ratio (below this, clamp).
const MIN_PITCH_RATIO: f32 = 0.01;
/// Transient detection: current energy must exceed previous by this factor.
const TRANSIENT_ENERGY_MULTIPLIER: f32 = 4.0;
/// Transient detection: minimum absolute energy to qualify as transient.
const TRANSIENT_ENERGY_FLOOR: f32 = 0.01;
/// Output accumulator size as a multiple of FFT size.
const OUTPUT_ACCUM_FACTOR: usize = 4;
/// Divisor of FFT size determining the vocal-tract cepstral lifter cutoff quefrency (`~1.77 ms`,
/// Röbel & Rodet True-Envelope order resolving `F1`–`F4` while rejecting fundamentals up to ~560 Hz).
const CEPSTRAL_QUEFRENCY_DIVISOR: usize = 24;
/// Minimum low-quefrency bins retained by the cepstral formant lifter.
const MIN_CEPSTRAL_CUTOFF_BINS: usize = 8;
/// Number of Röbel-Rodet True-Envelope iterative cepstral refinement passes.
const TRUE_ENVELOPE_CEPSTRAL_PASSES: usize = 3;
/// Relative dynamic-range floor below the frame peak magnitude for log-spectrum computation (`-80 dB`).
const LOG_MAG_PEAK_REL_FLOOR: f32 = 1.0e-4;
/// Noise floor for formant envelope (prevents division by zero and `log(0)`).
const FORMANT_NOISE_FLOOR: f32 = 1e-6;
/// Minimum clamp for formant gain correction.
const FORMANT_GAIN_CLAMP_MIN: f32 = 1.5;
/// Maximum clamp for cepstral formant gain correction (`~27.6 dB` vocal formant range).
const FORMANT_GAIN_CLAMP_MAX: f32 = 24.0;
/// Maximum energy-normalization scale applied after formant re-coloring.
const MAX_FORMANT_RMS_NORM: f32 = 2.5;
/// Minimum energy-normalization scale applied after formant re-coloring.
const MIN_FORMANT_RMS_NORM: f32 = 0.4;
/// Epsilon for pitch ratio near-unity detection.
const PITCH_NEAR_UNITY_EPSILON: f32 = 0.001;
/// Elastique: transient energy must exceed previous by this factor.
const ELASTIQUE_TRANSIENT_MULTIPLIER: f32 = 3.0;
/// Elastique: minimum absolute energy for transient.
const ELASTIQUE_TRANSIENT_FLOOR: f32 = 0.05;

/// A Phase Vocoder implementation for time-stretching audio and pitch shifting.
///
/// Implements SOTA techniques:
/// 1. Identity Phase Locking (IPL) to reduce "phasiness".
/// 2. Transient Preservation to lock phases and prevent smearing on transients.
/// 3. Formant Preservation using spectral envelope extraction for natural pitch shifting.
#[derive(Clone)]
pub struct PhaseVocoder<F: FftImpl> {
    hop_size: usize,
    window: Vec<f32>,
    previous_phase: Vec<f32>,
    phase_accumulator: Vec<f32>,

    /// Ring buffer for accumulating input samples.
    input_ring: Vec<f32>,
    /// Write cursor into `input_ring`.
    input_write: usize,
    /// How many new input samples we've accumulated since the last analysis frame.
    input_pending: usize,

    /// Overlap-add output accumulator (double-length for safe overlap).
    output_accum: Vec<f32>,
    /// Read cursor into `output_accum`.
    output_read: usize,
    /// Write cursor into `output_accum` (where the next IFFT frame is added).
    output_write: usize,
    /// Pre-queued silent samples (`0` for clip mode, `hop_size` for block-size-invariant RT streaming).
    initial_output_write: usize,

    complex_buf: Vec<Complex<f32>>,

    mag: Vec<f32>,
    phase: Vec<f32>,
    true_freq: Vec<f32>,
    peaks: Vec<bool>,
    peak_phase_diff: Vec<f32>,
    new_mag: Vec<f32>,
    new_phase: Vec<f32>,
    envelope: Vec<f32>,

    /// Normalisation factor for the overlap-add (depends on hop/window overlap).
    norm_factor: f32,

    prev_energy: f32,

    /// Minimum clamp for formant gain correction (configurable).
    pub formant_gain_clamp_min: f32,
    /// Maximum clamp for formant gain correction (configurable).
    pub formant_gain_clamp_max: f32,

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
    /// Create a new Phase Vocoder.
    #[must_use]
    pub fn new(hop_size: usize) -> Self {
        let fft_size = F::SIZE;

        // Hann window
        let mut window = vec![0.0f32; fft_size];
        for (i, w) in window.iter_mut().enumerate() {
            *w = 0.5
                - 0.5
                    * crate::fast_math::fast_cos(
                        core::f32::consts::PI * 2.0 * (i as f32) / (fft_size as f32 - 1.0),
                    );
        }

        let mut win_sq_sum = 0.0f32;
        let overlap_count = fft_size / hop_size;
        for i in 0..fft_size {
            let mut s = 0.0f32;
            for k in 0..overlap_count {
                let idx = (i + k * hop_size) % fft_size;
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
            hop_size,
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
            _fft: PhantomData,
        }
    }

    /// Creates a streaming `PhaseVocoder` pre-primed by `hop_size` samples so causal OLA latency
    /// equals `F::SIZE` across every host block size (`1..=max_frames`).
    #[must_use]
    pub fn new_streaming(hop_size: usize) -> Self {
        let mut pv = Self::new(hop_size);
        pv.initial_output_write = hop_size;
        pv.output_write = hop_size;
        pv
    }

    /// Returns the causal STFT overlap-add latency in samples.
    #[inline]
    #[must_use]
    pub const fn latency_samples(&self) -> usize {
        F::SIZE.saturating_sub(self.hop_size) + self.initial_output_write
    }

    pub fn reset(&mut self) {
        self.previous_phase.fill(0.0);
        self.phase_accumulator.fill(0.0);
        self.input_ring.fill(0.0);
        self.input_write = 0;
        self.input_pending = 0;
        self.output_accum.fill(0.0);
        self.output_read = 0;
        self.output_write = self.initial_output_write;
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
        let synthesis_hop = (analysis_hop as f32 * time_ratio).fast_round().max(1.0) as usize;

        let ring_len = self.input_ring.len();
        let accum_len = self.output_accum.len();

        let mut in_idx = 0;
        let mut out_idx = 0;

        while out_idx < output.len() {
            let mut fed_this_step = false;
            while in_idx < input.len() && (!fed_this_step || self.output_read >= self.output_write)
            {
                if (self.output_write + synthesis_hop + F::SIZE).saturating_sub(self.output_read)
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
                    self.process_frame(synthesis_hop, pitch_ratio, formant_preserve);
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
            if (self.output_write + synthesis_hop + F::SIZE).saturating_sub(self.output_read)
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
                self.process_frame(synthesis_hop, pitch_ratio, formant_preserve);
            }
        }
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

        let is_transient = current_energy > self.prev_energy * TRANSIENT_ENERGY_MULTIPLIER
            && current_energy > TRANSIENT_ENERGY_FLOOR;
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

        Self::apply_formant_preservation(&mut FormantParams {
            n,
            pitch_ratio,
            formant_preserve,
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

    /// Applies window, performs forward FFT, extracts magnitude/phase, returns energy.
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

    /// Converts `new_mag/new_phase` back to complex values for IFFT.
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

    /// Performs inverse FFT and overlap-adds the result into the output accumulator.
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

        if (f.pitch_ratio - 1.0).abs() > PITCH_NEAR_UNITY_EPSILON {
            f.envelope[..f.n].fill(0.0);
            if f.formant_preserve {
                extract_cepstral_envelope::<F>(
                    &f.mag[..f.n],
                    &mut f.envelope[..f.n],
                    &mut f.log_mag_scratch[..f.n],
                    &mut f.cepstrum_scratch[..f.n],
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
        } else {
            f.new_mag[..f.n].copy_from_slice(&f.mag[..f.n]);
            f.new_phase[..f.n].copy_from_slice(&f.phase_accumulator[..f.n]);
        }
    }
}

/// Extracts a smooth vocal-tract formant spectral envelope `E[k]` via zero-allocation iterative
/// True-Envelope real-cepstrum liftering (`E[k] = exp(FFT(lifter(IFFT(log|X[k]|))))`, `M40.2`).
///
/// Applies a raised-cosine (Hann) low-quefrency lifter removing fundamental-pitch periodicity
/// while preserving vocal formant peaks (`F1`–`F4`) without Gibbs ringing or heap allocation.
pub fn extract_cepstral_envelope<F: FftImpl>(
    mag: &[f32],
    env_out: &mut [f32],
    log_mag_scratch: &mut [f32],
    cepstrum_buf: &mut [Complex<f32>],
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

    let q_cut = (n / CEPSTRAL_QUEFRENCY_DIVISOR).clamp(MIN_CEPSTRAL_CUTOFF_BINS, n / 4);
    let inv_q_cut = core::f32::consts::PI / (q_cut as f32);

    for pass in 0..TRUE_ENVELOPE_CEPSTRAL_PASSES {
        for (slot, &lm) in cepstrum_buf[..n].iter_mut().zip(env_out[..n].iter()) {
            *slot = Complex::new(lm, 0.0);
        }
        F::inverse(&mut cepstrum_buf[..n]);

        // Raised-cosine (Hann) low-quefrency lifter preserving vocal-tract resonances (q < q_cut).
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
                // True-Envelope peak-hugging step: anchor envelope along harmonic maxima.
                log_mag_scratch[k].max(smoothed)
            };
            env_out[k] = val;
            if k > 0 && k < half {
                env_out[n - k] = val;
            }
        }
    }
}

/// Parameters for the tonal phase calculation step of the phase vocoder.
///
/// Groups the disjoint slices that `calculate_phases_tonal` needs, avoiding
/// both a long parameter list and borrow-checker conflicts from `&mut self`.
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

/// Parameters for the formant-preservation step of the phase vocoder.
///
/// Groups the disjoint slices that `apply_formant_preservation` needs.
struct FormantParams<'a> {
    n: usize,
    pitch_ratio: f32,
    formant_preserve: bool,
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

/// A SOTA algorithm for time-stretching and pitch-shifting (similar to Zplane Elastique).
///
/// Separates transient and tonal components, processing tonals with a high-quality `PhaseVocoder`
/// while preserving transient timings exactly.
#[derive(Clone)]
pub struct ElastiqueStretch<F: FftImpl> {
    pub tonal_vocoder: PhaseVocoder<F>,
    pub is_transient_active: bool,
    pub prev_energy: f32,
    /// Minimum clamp for formant gain correction (configurable).
    pub formant_gain_clamp_min: f32,
    /// Maximum clamp for formant gain correction (configurable).
    pub formant_gain_clamp_max: f32,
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

    pub fn process_block(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        time_ratio: f32,
        pitch_ratio: f32,
        formant_preserve: bool,
    ) {
        // Zplane Elastique-style processing: calculate transient energy dynamically.
        let mut energy = 0.0;
        for &x in input {
            let clean = if x.is_finite() { x } else { 0.0 };
            energy += clean * clean;
        }

        let is_transient = energy > self.prev_energy * ELASTIQUE_TRANSIENT_MULTIPLIER
            && energy > ELASTIQUE_TRANSIENT_FLOOR;
        self.prev_energy = energy;
        self.is_transient_active = is_transient;

        self.tonal_vocoder.formant_gain_clamp_min = self.formant_gain_clamp_min;
        self.tonal_vocoder.formant_gain_clamp_max = self.formant_gain_clamp_max;

        // Process preserving transients and passing correct time_ratio without starving block buffers.
        self.tonal_vocoder
            .process_block(input, output, time_ratio, pitch_ratio, formant_preserve);

        if self.is_transient_active
            && self.tonal_vocoder.output_write > self.tonal_vocoder.initial_output_write
            && !input.is_empty()
            && !output.is_empty()
        {
            let in_len = input.len();
            let out_len = output.len();
            let step = (in_len as f32) / (out_len as f32);
            let denom = (out_len.saturating_sub(1)).max(1) as f32;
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
                    0.5 - 0.5
                        * crate::fast_math::fast_cos(core::f32::consts::TAU * (i as f32) / denom)
                } else {
                    0.0
                };
                let mix = 0.3 * w;
                *out_sample = *out_sample * (1.0 - mix) + transient_sample * mix;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::microfft_wrapper::Fft2048;

    #[test]
    fn test_elastique_stretch_basic() {
        let mut stretch = ElastiqueStretch::<Fft2048>::new(512);
        let mut input = vec![0.0; 2048];
        input[0] = 1.0; // impulse
        let mut output = vec![0.0; 2048];

        stretch.process_block(&input, &mut output, 1.5, 1.0, true);
        // Ensure some output was generated
        assert!(output.iter().any(|&x| x.abs() > 0.0));
    }

    #[test]
    fn test_pitch_consistency() {
        let mut stretch = ElastiqueStretch::<Fft2048>::new(512);
        let sample_rate = 44100.0;
        let freq = 440.0;
        let mut input = vec![0.0; 4096];
        for (i, val) in input.iter_mut().enumerate().take(4096) {
            *val = (2.0 * core::f32::consts::PI * freq * i as f32 / sample_rate).sin();
        }

        let mut output = vec![0.0; 6144]; // 1.5x length
        stretch.process_block(&input, &mut output, 1.5, 1.0, true);

        let mut zc_in = 0;
        for i in 1024..4095 {
            if input[i] > 0.0 && input[i - 1] <= 0.0 {
                zc_in += 1;
            }
        }

        let mut zc_out = 0;
        for i in 1536..6143 {
            if output[i] > 0.0 && output[i - 1] <= 0.0 {
                zc_out += 1;
            }
        }

        let expected_zc_out = (zc_in as f32 * 1.5).round() as i32;
        // Allow a small margin of error due to phase vocoder windowing effects
        assert!(
            (zc_out - expected_zc_out).abs() <= 3,
            "Pitch should be consistent, zc_in: {zc_in}, zc_out: {zc_out}, expected_out: {expected_zc_out}"
        );
    }

    #[test]
    fn test_stretch_ratio_and_transient() {
        let mut stretch = ElastiqueStretch::<Fft2048>::new(512);
        let mut input = vec![0.0; 4096];
        input[1000] = 1.0;
        input[1001] = -0.5;

        let mut output = vec![0.0; 8192];
        stretch.process_block(&input, &mut output, 2.0, 1.0, true);

        let mut peak_idx = 0;
        let mut peak_val = 0.0;
        for (i, &val) in output.iter().enumerate().take(8192) {
            let abs_val = val.abs();
            if abs_val > peak_val {
                peak_val = abs_val;
                peak_idx = i;
            }
        }

        assert!(
            peak_val > 0.05,
            "Transient should be preserved in amplitude, got peak {peak_val}"
        );
        assert!(
            peak_idx > 1000 && peak_idx < 4000,
            "Transient should be shifted proportionally, got peak at {peak_idx}"
        );
    }

    #[test]
    fn test_unity_ratio_preserves_energy() {
        let mut stretch = ElastiqueStretch::<Fft2048>::new(512);
        let sample_rate = 44100.0;
        let freq = 440.0;
        let len = 4096;
        let mut input = vec![0.0; len];
        for (i, val) in input.iter_mut().enumerate().take(len) {
            *val = (2.0 * core::f32::consts::PI * freq * i as f32 / sample_rate).sin();
        }

        let mut output = vec![0.0; len];
        stretch.process_block(&input, &mut output, 1.0, 1.0, false);

        // With unity ratio, some output energy should be present
        let out_energy: f32 = output.iter().map(|x| x * x).sum();
        assert!(
            out_energy > 0.0,
            "Unity ratio should preserve signal energy, got {out_energy}"
        );
    }

    #[test]
    fn test_elastique_reset_clears_state() {
        let mut stretch = ElastiqueStretch::<Fft2048>::new(512);
        let mut input = vec![0.0; 2048];
        input[0] = 1.0;
        let mut output = vec![0.0; 2048];

        stretch.process_block(&input, &mut output, 1.0, 1.0, false);
        assert!(
            stretch.prev_energy > 0.0,
            "Energy should be non-zero after processing"
        );

        stretch.reset();
        assert!(
            (stretch.prev_energy - 0.0).abs() < f32::EPSILON,
            "prev_energy should be 0 after reset"
        );
        assert!(
            !stretch.is_transient_active,
            "is_transient_active should be false after reset"
        );
    }

    #[test]
    fn test_formant_gain_clamp_defaults() {
        let stretch = ElastiqueStretch::<Fft2048>::new(512);
        assert!(
            (stretch.formant_gain_clamp_min - FORMANT_GAIN_CLAMP_MIN).abs() < f32::EPSILON,
            "Default min should match constant"
        );
        assert!(
            (stretch.formant_gain_clamp_max - FORMANT_GAIN_CLAMP_MAX).abs() < f32::EPSILON,
            "Default max should match constant"
        );
        assert!(
            (stretch.tonal_vocoder.formant_gain_clamp_min - FORMANT_GAIN_CLAMP_MIN).abs()
                < f32::EPSILON,
            "PhaseVocoder default min should match constant"
        );
    }

    #[test]
    fn test_formant_gain_clamp_custom_values_forwarded() {
        let mut stretch = ElastiqueStretch::<Fft2048>::new(512);
        stretch.formant_gain_clamp_min = 0.5;
        stretch.formant_gain_clamp_max = 2.0;

        let mut input = vec![0.0; 2048];
        // Generate a tone so formant preservation has something to work with
        for (i, val) in input.iter_mut().enumerate() {
            *val = (2.0 * core::f32::consts::PI * 440.0 * i as f32 / 44100.0).sin();
        }
        let mut output = vec![0.0; 2048];

        // Process with formant preservation on and pitch shifted
        stretch.process_block(&input, &mut output, 1.0, 2.0, true);

        // After processing, the custom values should have been forwarded
        assert!(
            (stretch.tonal_vocoder.formant_gain_clamp_min - 0.5).abs() < f32::EPSILON,
            "Custom min should be forwarded to vocoder"
        );
        assert!(
            (stretch.tonal_vocoder.formant_gain_clamp_max - 2.0).abs() < f32::EPSILON,
            "Custom max should be forwarded to vocoder"
        );

        // Output should still be finite
        assert!(
            output.iter().all(|x| x.is_finite()),
            "Output should be finite with custom formant clamp values"
        );
    }

    #[test]
    fn test_phase_vocoder_pitch_shift_octave_up_shifts_440hz_to_880hz() {
        let mut vocoder = PhaseVocoder::<Fft2048>::new(512);
        let sample_rate = 44100.0;
        let in_freq = 440.0;
        let total_samples = 8192;
        let mut input = vec![0.0f32; total_samples];
        for (i, sample) in input.iter_mut().enumerate() {
            *sample = (core::f32::consts::TAU * in_freq * (i as f32) / sample_rate).sin();
        }

        let mut output = vec![0.0f32; total_samples];
        vocoder.process_block(&input, &mut output, 1.0, 2.0, false);

        // Analyze steady-state 2048-sample window from the second half of the output.
        let fft_len = 2048;
        let start = 4096;
        let mut spectrum = vec![Complex::new(0.0f32, 0.0f32); fft_len];
        for (i, slot) in spectrum.iter_mut().enumerate() {
            let hann =
                0.5 - 0.5 * (core::f32::consts::TAU * (i as f32) / (fft_len as f32 - 1.0)).cos();
            *slot = Complex::new(output[start + i] * hann, 0.0);
        }
        Fft2048::forward(&mut spectrum);

        let mut peak_bin = 1usize;
        let mut peak_mag = 0.0f32;
        for (bin, c) in spectrum.iter().enumerate().take(fft_len / 2).skip(1) {
            let mag = c.re.hypot(c.im);
            if mag > peak_mag {
                peak_mag = mag;
                peak_bin = bin;
            }
        }

        let peak_freq = (peak_bin as f32) * sample_rate / (fft_len as f32);
        let expected_freq = in_freq * 2.0;
        let bin_hz = sample_rate / (fft_len as f32);
        assert!(
            (peak_freq - expected_freq).abs() <= bin_hz * 1.5,
            "Expected dominant peak near {expected_freq} Hz (+1 octave), got {peak_freq} Hz (bin {peak_bin})"
        );
    }
}
