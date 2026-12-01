//! Formant-preserving spectral-envelope warp engine (`Complex Pro` mode).
//!
//! Extracts the true vocal-tract spectral envelope `E[k]` via pitch-adaptive iterative
//! True-Envelope cepstral liftering seeded from the harmonic-peak-bridged log spectrum
//! (Bartlett fallback for non-2048-point inputs), whitens the STFT magnitudes
//! `W[k] = |X[k]| / E[k]`, and reapplies the shifted formant envelope
//! `E[k * alpha^(1 - formant_preserve)]` at synthesis time.

use crate::{
    fast_math::ext::FastMathExt,
    modules::warp::{
        WarpKernel,
        complex_pv::{ComplexPolyphonicPhaseVocoderKernel, PV_FFT_SIZE, PV_NUM_BINS},
    },
};

/// Half-window radius in STFT bins for fallback envelope extraction on non-2048 lengths.
const PEAK_BRIDGE_RADIUS: usize = 4;
/// Half-window radius in STFT bins for fallback Bartlett log-spectrum smoothing.
const SMOOTH_RADIUS: usize = 3;
/// Minimum magnitude floor to avoid log(0) singularities.
const MAG_FLOOR: f32 = 1e-7;
/// Maximum allowed formant re-coloring gain to prevent noise-floor amplification.
const MAX_FORMANT_GAIN_RATIO: f32 = 24.0;
/// Subtle vocal-tract aspiration texture floor preserving formant peaks between wide harmonics.
const VOCAL_TEXTURE_FLOOR_GAIN: f32 = 0.08;

/// Iterative Röbel-Rodet True-Envelope cepstral passes removing residual harmonic ripple.
const TRUE_ENV_PASSES: usize = 3;
/// Relative dynamic-range floor below frame peak for cepstral log-magnitude computation (`-80 dB`).
const LOG_PEAK_REL_FLOOR: f32 = 1.0e-4;
/// Shortest pitch period searched by the cepstral pitch detector, in quefrency samples
/// (`~2.8 kHz` at 44.1 kHz). Above this, harmonics are too sparse to carry a formant envelope.
const CEPSTRAL_PITCH_QUEFRENCY_MIN: usize = 16;
/// Longest pitch period searched by the cepstral pitch detector, in quefrency samples
/// (`~86 Hz` at 44.1 kHz, 4-bin harmonic spacing). Below this the 2048-point Hann main lobe
/// (`±2` bins) no longer resolves individual harmonics, so the spectrum is its own envelope.
const CEPSTRAL_PITCH_QUEFRENCY_MAX: usize = PV_FFT_SIZE / 4;
/// Half-width (quefrency samples) of the box integrating the rahmonic peak before the voicing
/// decision: a harmonic comb spanning a few kHz yields a `~10`-sample-wide rahmonic, whereas
/// noise cepstra are uncorrelated sample to sample.
const CEPSTRAL_PEAK_INTEGRATION_HALF_WIDTH: usize = 2;
/// Minimum ratio of the box-integrated rahmonic peak to its noise-equivalent RMS
/// (`search-range RMS × sqrt(taps)`) for a frame to count as voiced; the maximum over the
/// `~500`-sample search range of white or lowpassed noise frames measures `< 4.0`, a vowel `> 12`.
const CEPSTRAL_PITCH_PROMINENCE_MIN: f32 = 5.0;
/// Hann-tapered lifter cutoff (quefrency samples) for unvoiced frames (`~345 Hz` resolution at
/// 44.1 kHz, roughly one vocal-tract formant bandwidth).
const CEPSTRAL_LIFTER_CUTOFF_UNVOICED: usize = 128;
/// Half-width (bins) of the Hann analysis main lobe added to the harmonic peak-bridging radius.
const HANN_MAIN_LOBE_HALF_WIDTH_BINS: usize = 1;
/// Clamp range for liftered log-envelope values before exponentiation.
const LOG_ENV_CLAMP: f32 = 20.0;

/// Per-frame True-Envelope lifter plan derived from the cepstral pitch estimate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TrueEnvelopePlan {
    /// Hann-tapered cepstral lifter cutoff in quefrency samples (`== pitch period` when voiced,
    /// so the first rahmonic lands exactly on the taper zero and the effective cepstral order is
    /// `~period / 2`, the Röbel-Rodet optimum `sr / (2 f0)`).
    lifter_cutoff: usize,
    /// Half-width in bins of the harmonic peak-bridging max filter seeding the iteration
    /// (`0` for unvoiced frames, which have no inter-harmonic valleys to bridge).
    bridge_radius: usize,
}

impl TrueEnvelopePlan {
    const UNVOICED: Self = Self {
        lifter_cutoff: CEPSTRAL_LIFTER_CUTOFF_UNVOICED,
        bridge_radius: 0,
    };

    /// Builds the plan for a voiced frame with the given pitch period in quefrency samples.
    const fn voiced(pitch_period: usize) -> Self {
        let harmonic_spacing_bins = PV_FFT_SIZE.div_ceil(pitch_period);
        Self {
            lifter_cutoff: pitch_period,
            bridge_radius: harmonic_spacing_bins.div_ceil(2) + HANN_MAIN_LOBE_HALF_WIDTH_BINS,
        }
    }
}

/// Estimates the pitch period (quefrency samples) from a real cepstrum, or `None` when no
/// sufficiently prominent rahmonic peak exists (unvoiced / noise frame).
fn estimate_cepstral_pitch_period(cepstrum: &[f32]) -> Option<usize> {
    let half = CEPSTRAL_PEAK_INTEGRATION_HALF_WIDTH;
    let taps = 2 * half + 1;
    let search = &cepstrum[CEPSTRAL_PITCH_QUEFRENCY_MIN..=CEPSTRAL_PITCH_QUEFRENCY_MAX];
    let energy: f32 = search.iter().map(|&c| c * c).sum();
    let rms = libm::sqrtf(energy / (search.len() as f32));
    if rms <= 0.0 || !rms.is_finite() {
        return None;
    }
    let mut best_q = CEPSTRAL_PITCH_QUEFRENCY_MIN;
    let mut best_sum = f32::NEG_INFINITY;
    for q in CEPSTRAL_PITCH_QUEFRENCY_MIN..=CEPSTRAL_PITCH_QUEFRENCY_MAX {
        let integrated: f32 = cepstrum[(q - half)..=(q + half)].iter().sum();
        if integrated > best_sum {
            best_sum = integrated;
            best_q = q;
        }
    }
    let noise_equivalent_rms = rms * libm::sqrtf(taps as f32);
    (best_sum > CEPSTRAL_PITCH_PROMINENCE_MIN * noise_equivalent_rms).then_some(best_q)
}

/// Writes the log-magnitude spectrum of `mag` (floored at `LOG_PEAK_REL_FLOOR` below the frame
/// peak) into `log_mag`, returning `false` when the frame is silent.
fn log_magnitude_spectrum(mag: &[f32], log_mag: &mut [f32]) -> bool {
    let mut peak = MAG_FLOOR;
    for &m in mag {
        if m.is_finite() && m > peak {
            peak = m;
        }
    }
    if peak <= MAG_FLOOR * 2.0 {
        return false;
    }
    let floor = (peak * LOG_PEAK_REL_FLOOR).max(MAG_FLOOR);
    for (slot, &m) in log_mag.iter_mut().zip(mag) {
        let bounded = if m.is_finite() { m.max(floor) } else { floor };
        *slot = libm::logf(bounded);
    }
    true
}

/// Loads a real half-spectrum (`0..PV_NUM_BINS`) as a Hermitian-symmetric 2048-point FFT input.
fn load_symmetric_real_spectrum(half_spectrum: &[f32], fft_re: &mut [f32], fft_im: &mut [f32]) {
    fft_re[..PV_NUM_BINS].copy_from_slice(&half_spectrum[..PV_NUM_BINS]);
    fft_im[..PV_FFT_SIZE].fill(0.0);
    for k in 1..(PV_NUM_BINS - 1) {
        fft_re[PV_FFT_SIZE - k] = half_spectrum[k];
    }
}

/// Morphological max filter over `±radius` bins bridging harmonic peaks in the log spectrum.
fn bridge_harmonic_peaks(log_mag: &[f32], bridged: &mut [f32], radius: usize) {
    let n = PV_NUM_BINS;
    for (k, slot) in bridged.iter_mut().enumerate().take(n) {
        let start = k.saturating_sub(radius);
        let end = (k + radius).min(n - 1);
        *slot = log_mag[start..=end]
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
    }
}

/// Applies a symmetric Hann-tapered low-quefrency lifter (`|q| < cutoff`) to a real cepstrum.
fn apply_hann_lifter(cepstrum_re: &mut [f32], cepstrum_im: &mut [f32], cutoff: usize) {
    let inv_cutoff = core::f32::consts::PI / (cutoff as f32);
    cepstrum_im[0] = 0.0;
    for q in 1..cutoff {
        let w = f32::midpoint(1.0, libm::cosf((q as f32) * inv_cutoff));
        cepstrum_re[q] *= w;
        cepstrum_im[q] = 0.0;
        cepstrum_re[PV_FFT_SIZE - q] *= w;
        cepstrum_im[PV_FFT_SIZE - q] = 0.0;
    }
    cepstrum_re[cutoff..=(PV_FFT_SIZE - cutoff)].fill(0.0);
    cepstrum_im[cutoff..=(PV_FFT_SIZE - cutoff)].fill(0.0);
}

/// Extracts the smooth vocal-tract spectral envelope `E[k]` (`0..PV_NUM_BINS`) via
/// pitch-adaptive iterative True-Envelope real-cepstrum liftering.
///
/// Zero-allocation `E[k] = exp(FFT(lifter(IFFT(log|X[k]|))))` (Röbel & Rodet 2005) using the
/// caller's pre-allocated 2048-point `fft_re`/`fft_im` buffers (`M40.2`).
/// The lifter cutoff follows the cepstral pitch period of each frame so neighbouring formants
/// (e.g. `F1 = 730 Hz` / `F2 = 1090 Hz`) stay resolved while harmonic ripple is rejected, and the
/// iteration is seeded from the harmonic-peak-bridged log spectrum so the envelope converges onto
/// the harmonic tips instead of the inter-harmonic noise floor.
pub fn extract_cepstral_spectral_envelope_with_fft<F>(
    mag: &[f32],
    env_out: &mut [f32],
    log_mag_scratch: &mut [f32],
    fft_re: &mut [f32],
    fft_im: &mut [f32],
    mut run_fft_2048: F,
) where
    F: FnMut(&mut [f32], &mut [f32], bool),
{
    if mag.len() < PV_NUM_BINS
        || env_out.len() < PV_NUM_BINS
        || log_mag_scratch.len() < PV_NUM_BINS
        || fft_re.len() < PV_FFT_SIZE
        || fft_im.len() < PV_FFT_SIZE
    {
        extract_spectral_envelope(mag, env_out, log_mag_scratch);
        return;
    }
    let mag = &mag[..PV_NUM_BINS];
    let reference = &mut log_mag_scratch[..PV_NUM_BINS];
    let env = &mut env_out[..PV_NUM_BINS];
    if !log_magnitude_spectrum(mag, reference) {
        env.fill(MAG_FLOOR);
        return;
    }

    // Pass 0: real cepstrum of the raw log spectrum drives the pitch-adaptive lifter plan.
    load_symmetric_real_spectrum(reference, fft_re, fft_im);
    run_fft_2048(fft_re, fft_im, true);
    let plan = estimate_cepstral_pitch_period(fft_re)
        .map_or(TrueEnvelopePlan::UNVOICED, TrueEnvelopePlan::voiced);

    // Seed: harmonic-peak-bridged log spectrum becomes both the reference and the first iterate.
    if plan.bridge_radius > 0 {
        bridge_harmonic_peaks(reference, env, plan.bridge_radius);
        reference.copy_from_slice(env);
    } else {
        env.copy_from_slice(reference);
    }

    for pass in 0..TRUE_ENV_PASSES {
        load_symmetric_real_spectrum(env, fft_re, fft_im);
        run_fft_2048(fft_re, fft_im, true);
        apply_hann_lifter(fft_re, fft_im, plan.lifter_cutoff);
        run_fft_2048(fft_re, fft_im, false);

        let is_final = pass + 1 == TRUE_ENV_PASSES;
        for ((slot, &smoothed), &reference_log) in
            env.iter_mut().zip(fft_re.iter()).zip(reference.iter())
        {
            *slot = if is_final {
                libm::expf(smoothed.clamp(-LOG_ENV_CLAMP, LOG_ENV_CLAMP)).max(MAG_FLOOR)
            } else {
                reference_log.max(smoothed)
            };
        }
    }
}

/// Extracts the smooth spectral envelope `E[k]` from STFT bin magnitudes `mag`.
///
/// Uses a two-stage True-Envelope estimator:
/// 1. Local harmonic peak bridging over `±PEAK_BRIDGE_RADIUS` bins in the log-magnitude domain
///    to connect harmonic tips without dipping into inter-harmonic zeroes.
/// 2. Zero-phase two-pass symmetric moving-average (triangular/Bartlett) smoothing over
///    `±SMOOTH_RADIUS` bins to extract the smooth formant resonances (`F_1`, `F_2`, `F_3`).
pub fn extract_spectral_envelope(mag: &[f32], env_out: &mut [f32], scratch: &mut [f32]) {
    let n = mag.len().min(env_out.len()).min(scratch.len());
    if n == 0 {
        return;
    }

    // Stage 1: Local morphological peak-bridging in log-magnitude domain
    for (k, slot) in scratch.iter_mut().enumerate().take(n) {
        let start = k.saturating_sub(PEAK_BRIDGE_RADIUS);
        let end = (k + PEAK_BRIDGE_RADIUS).min(n - 1);
        let mut max_m = MAG_FLOOR;
        for &val in &mag[start..=end] {
            if val > max_m {
                max_m = val;
            }
        }
        *slot = libm::logf(max_m);
    }

    // Stage 2a: First boxcar pass (scratch -> env_out)
    for (k, slot) in env_out.iter_mut().enumerate().take(n) {
        let start = k.saturating_sub(SMOOTH_RADIUS);
        let end = (k + SMOOTH_RADIUS).min(n - 1);
        let mut sum = 0.0f32;
        for &val in &scratch[start..=end] {
            sum += val;
        }
        *slot = sum / ((end - start + 1) as f32);
    }

    // Stage 2b: Second boxcar pass (env_out -> scratch) + exponentiation back to linear magnitude
    for (k, slot) in scratch.iter_mut().enumerate().take(n) {
        let start = k.saturating_sub(SMOOTH_RADIUS);
        let end = (k + SMOOTH_RADIUS).min(n - 1);
        let mut sum = 0.0f32;
        for &val in &env_out[start..=end] {
            sum += val;
        }
        let smoothed_log = sum / ((end - start + 1) as f32);
        *slot = libm::expf(smoothed_log).max(MAG_FLOOR);
    }

    env_out[..n].copy_from_slice(&scratch[..n]);
}

/// Whitens STFT magnitudes `W[k] = |X[k]| / E[k]` and reapplies the formant envelope
/// `E[k_out * alpha^(1 - formant_preserve)]` for synthesis.
///
/// Since STFT bin `k` is mapped to output frequency bin `k_out = alpha * k`
/// after pitch resampling by `alpha = pitch_ratio`, evaluating the target envelope
/// at `k_env = k * alpha^formant_preserve` places
/// `E[k_out * alpha^(-(1 - formant_preserve))]` at output bin `k_out`.
pub fn apply_formant_preservation_to_spectrum(
    mag: &[f32],
    env: &[f32],
    synth_mag: &mut [f32],
    pitch_ratio: f32,
    formant_preserve: f32,
    include_texture_floor: bool,
) {
    let n = mag
        .len()
        .min(env.len())
        .min(synth_mag.len())
        .min(PV_NUM_BINS);
    if n == 0 {
        return;
    }

    let alpha = pitch_ratio.clamp(0.125, 8.0);
    let preserve = formant_preserve.clamp(0.0, 1.0);
    let env_scale = libm::powf(alpha, preserve);

    for k in 0..n {
        let orig_env = env[k].max(MAG_FLOOR);
        // Whiten magnitude: W[k] = |X[k]| / E[k]
        let whitened = (mag[k] / orig_env).min(MAX_FORMANT_GAIN_RATIO);

        // Lookup formant envelope at target synthesis coordinate
        let target_bin = (k as f32) * env_scale;
        let target_env = sample_envelope_linear(env, n, target_bin);

        let mut new_mag = whitened * target_env;
        if include_texture_floor && alpha > 1.05 {
            let floor_mag = VOCAL_TEXTURE_FLOOR_GAIN * target_env;
            if new_mag < floor_mag {
                new_mag = floor_mag;
            }
        }
        synth_mag[k] = new_mag;
    }
}

#[inline]
fn sample_envelope_linear(env: &[f32], len: usize, bin_pos: f32) -> f32 {
    if bin_pos <= 0.0 {
        return env[0];
    }
    let max_idx = (len - 1) as f32;
    if bin_pos >= max_idx {
        return env[len - 1];
    }
    let idx0 = bin_pos.fast_floor() as usize;
    let idx1 = (idx0 + 1).min(len - 1);
    let frac = bin_pos - (idx0 as f32);
    env[idx0] + frac * (env[idx1] - env[idx0])
}

/// Formant-preserving vocal and texture warp kernel (`Complex Pro` mode).
#[derive(Debug, Clone)]
pub struct FormantTextureWarpKernel {
    /// Underlying 2048-point phase-locked STFT phase vocoder.
    pub pv_kernel: ComplexPolyphonicPhaseVocoderKernel,
    /// Continuous formant preservation factor in `[0.0, 1.0]` (`1.0` = full preservation).
    pub formant_preserve_amount: f32,
}

impl Default for FormantTextureWarpKernel {
    fn default() -> Self {
        Self::new()
    }
}

impl FormantTextureWarpKernel {
    /// Creates a new `FormantTextureWarpKernel` with full formant preservation (`1.0`).
    #[must_use]
    pub fn new() -> Self {
        let mut pv_kernel = ComplexPolyphonicPhaseVocoderKernel::new();
        pv_kernel.formant_preserve_amount = 1.0;
        pv_kernel.enable_texture_floor = true;
        Self {
            pv_kernel,
            formant_preserve_amount: 1.0,
        }
    }

    /// Sets the continuous formant preservation factor (`0.0..=1.0`).
    pub const fn set_formant_preserve_amount(&mut self, amount: f32) {
        let clamped = amount.clamp(0.0, 1.0);
        self.formant_preserve_amount = clamped;
        self.pv_kernel.formant_preserve_amount = clamped;
    }
}

impl WarpKernel for FormantTextureWarpKernel {
    fn reset(&mut self) {
        self.pv_kernel.reset();
    }

    fn process_block(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        time_ratios: (f32, f32),
        pitch_ratios: (f32, f32),
        _formant_preserve: bool,
    ) {
        self.pv_kernel.formant_preserve_amount = self.formant_preserve_amount;
        self.pv_kernel.enable_texture_floor = true;
        self.pv_kernel
            .process_block(input, output, time_ratios, pitch_ratios, true);
    }
}
