//! YIN pitch detection algorithm.
//!
//! This module implements the YIN algorithm for estimating the fundamental frequency (F0)
//! of an audio signal.
//!
//! Reference: De Cheveigné, A., & Kawahara, H. (2002). YIN, a fundamental frequency
//! estimator for speech and music. The Journal of the Acoustical Society of America,
//! 111(4), 1917-1930.

use alloc::vec::Vec;

use num_complex::Complex;

use crate::{
    dsp::microfft_wrapper::{Fft4096, FftImpl},
    fast_math::ext::FastMathExt,
};

/// Default threshold for absolute thresholding in YIN.
pub const DEFAULT_YIN_THRESHOLD: f32 = 0.15;
/// Minimum half-period CMNDF residual above which sub-octave disambiguation checks `2*tau`/`3*tau`.
const SUB_OCTAVE_DISAMBIG_MIN_CMNDF: f32 = 0.065;
/// Maximum ratio `cmndf[mult * tau] / cmndf[tau]` required to promote `mult * tau` as true period.
const SUB_OCTAVE_DEPTH_RATIO: f32 = 0.35;

/// Simultaneous lag count processed per inner loop pass on AVX-512F, AVX2+FMA, and `AArch64` NEON.
#[cfg(any(
    all(feature = "std", any(target_arch = "x86", target_arch = "x86_64")),
    all(target_arch = "aarch64", any(feature = "std", target_feature = "neon"))
))]
const QUAD_TAU_STEP: usize = 4;
/// `f32` lane width of a single 512-bit `AVX-512F` vector (`zmm`).
#[cfg(all(feature = "std", any(target_arch = "x86", target_arch = "x86_64")))]
const AVX512_LANES: usize = 16;
/// `f32` lane width of a single 256-bit `AVX2` vector (`ymm`).
#[cfg(all(feature = "std", any(target_arch = "x86", target_arch = "x86_64")))]
const AVX2_LANES: usize = 8;
/// `f32` lane width of a single 128-bit `AArch64 NEON` vector (`float32x4_t`).
#[cfg(all(target_arch = "aarch64", any(feature = "std", target_feature = "neon")))]
const NEON_LANES: usize = 4;
/// `f32` lane width of portable `wide::f32x8` vectors.
#[cfg(any(
    test,
    not(all(not(feature = "std"), target_arch = "aarch64", target_feature = "neon"))
))]
const PORTABLE_LANES: usize = 8;
/// Simultaneous lag count processed per inner loop pass in the portable `wide::f32x8` kernel.
#[cfg(any(
    test,
    not(all(not(feature = "std"), target_arch = "aarch64", target_feature = "neon"))
))]
const DUAL_TAU_STEP: usize = 2;

/// Estimates multiple fundamental frequencies (F0) of the given audio samples.
/// This uses a spectral peak picking algorithm with harmonic suppression for polyphonic audio.
#[must_use]
pub fn detect_multipitch_spectral(
    samples: &[f32],
    sample_rate: f32,
    min_freq: f32,
    max_freq: f32,
    max_notes: usize,
    threshold_db: f32,
) -> Vec<f32> {
    let fft_size = 4096;
    if samples.len() < fft_size {
        return alloc::vec![];
    }

    let mut complex_buf = alloc::vec![Complex::new(0.0, 0.0); 4096];
    for i in 0..fft_size {
        let window = 0.5
            - 0.5
                * crate::fast_math::fast_cos(
                    core::f32::consts::PI * 2.0 * (i as f32) / (fft_size as f32 - 1.0),
                );
        complex_buf[i] = Complex::new(samples[i] * window, 0.0);
    }

    Fft4096::forward(&mut complex_buf);

    let peaks = find_spectral_peaks(
        &complex_buf,
        sample_rate,
        fft_size,
        min_freq,
        max_freq,
        threshold_db,
    );
    filter_harmonics(peaks, max_notes)
}

/// Finds spectral peaks above the threshold, returning (frequency, `magnitude_db`) pairs
/// sorted by magnitude (descending).
fn find_spectral_peaks(
    complex_buf: &[Complex<f32>],
    sample_rate: f32,
    fft_size: usize,
    min_freq: f32,
    max_freq: f32,
    threshold_db: f32,
) -> Vec<(f32, f32)> {
    let half = fft_size / 2;
    let freq_per_bin = sample_rate / fft_size as f32;
    let min_bin = (min_freq / freq_per_bin) as usize;
    let max_bin = ((max_freq / freq_per_bin) as usize).min(half - 2);

    let mut magnitudes = alloc::vec![0.0f32; half];
    let mut max_mag = 0.0_f32;
    for i in 0..half {
        let re = complex_buf[i].re;
        let im = complex_buf[i].im;
        let mag = (re * re + im * im).fast_sqrt();
        magnitudes[i] = mag;
        if mag > max_mag {
            max_mag = mag;
        }
    }

    if max_mag < 1e-6 {
        return alloc::vec![];
    }

    let mut peaks = Vec::new();
    for i in min_bin..=max_bin {
        if i > 0 && magnitudes[i] > magnitudes[i - 1] && magnitudes[i] > magnitudes[i + 1] {
            let mag_db = 20.0 * (magnitudes[i] / max_mag).fast_log10();
            if mag_db > threshold_db {
                let alpha = magnitudes[i - 1];
                let beta = magnitudes[i];
                let gamma = magnitudes[i + 1];
                let denom = alpha - 2.0 * beta + gamma;
                let p = if denom.abs() > 1e-6 {
                    0.5 * (alpha - gamma) / denom
                } else {
                    0.0
                };
                let freq = (i as f32 + p) * freq_per_bin;
                peaks.push((freq, mag_db));
            }
        }
    }

    peaks.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
    peaks
}

/// Filters out harmonic overtones, keeping only fundamental frequencies.
fn filter_harmonics(peaks: Vec<(f32, f32)>, max_notes: usize) -> Vec<f32> {
    let mut filtered_freqs = Vec::new();
    for (freq, _mag) in peaks {
        let mut is_harmonic = false;
        for &fundamental in &filtered_freqs {
            let ratio = freq / fundamental;
            let nearest_int = libm::roundf(ratio);
            if (ratio - nearest_int).abs() < 0.05 && nearest_int > 1.0 {
                is_harmonic = true;
                break;
            }
        }
        if !is_harmonic {
            filtered_freqs.push(freq);
            if filtered_freqs.len() >= max_notes {
                break;
            }
        }
    }
    filtered_freqs
}

/// Estimates the fundamental frequency (F0) of the given audio samples using the YIN algorithm.
///
/// # Arguments
///
/// * `samples` - The audio samples to process.
/// * `sample_rate` - The sampling rate of the audio in Hz.
/// * `min_freq` - The minimum expected frequency in Hz.
/// * `max_freq` - The maximum expected frequency in Hz.
/// * `threshold` - The absolute threshold for step 3 (typically around 0.1 to 0.15).
///
/// # Returns
///
/// The estimated fundamental frequency in Hz, or `None` if no pitch was detected.
#[must_use]
pub fn detect_pitch_yin(
    samples: &[f32],
    sample_rate: f32,
    min_freq: f32,
    max_freq: f32,
    threshold: f32,
) -> Option<f32> {
    let (_, max_tau, _) = yin_search_geometry(samples.len(), sample_rate, min_freq, max_freq)?;
    let mut yin_buf = alloc::vec![0.0_f32; max_tau];
    detect_pitch_yin_in_place(
        samples,
        sample_rate,
        min_freq,
        max_freq,
        threshold,
        &mut yin_buf,
    )
}

/// Zero-allocation YIN F0 estimator operating in-place over caller-supplied `yin_buf`.
#[must_use]
fn detect_pitch_yin_in_place(
    samples: &[f32],
    sample_rate: f32,
    min_freq: f32,
    max_freq: f32,
    threshold: f32,
    yin_buf: &mut [f32],
) -> Option<f32> {
    let (min_tau, max_tau, window_size) =
        yin_search_geometry(samples.len(), sample_rate, min_freq, max_freq)?;
    if yin_buf.len() < max_tau {
        return None;
    }
    let work = &mut yin_buf[..max_tau];
    compute_yin_difference_into(samples, window_size, max_tau - 1, work);
    normalize_cmndf_in_place(work);
    let tau = find_best_tau(work, min_tau, max_tau, threshold)?;
    let better_tau = interpolate_tau(work, tau, max_tau);

    let freq = sample_rate / better_tau;
    if freq.is_finite() && freq >= min_freq && freq <= max_freq {
        Some(freq)
    } else {
        None
    }
}

/// Validates YIN parameters and returns `(min_tau, max_tau, window_size)`.
#[inline]
const fn yin_search_geometry(
    sample_count: usize,
    sample_rate: f32,
    min_freq: f32,
    max_freq: f32,
) -> Option<(usize, usize, usize)> {
    if sample_rate <= 0.0
        || min_freq <= 0.0
        || max_freq < min_freq
        || !sample_rate.is_finite()
        || !min_freq.is_finite()
        || !max_freq.is_finite()
    {
        return None;
    }
    let min_tau = (sample_rate / max_freq) as usize;
    let max_tau = (sample_rate / min_freq) as usize;
    let Some(double_max_tau) = max_tau.checked_mul(2) else {
        return None;
    };
    if max_tau == 0 || min_tau >= max_tau || sample_count < double_max_tau {
        return None;
    }
    let rem = sample_count - max_tau;
    let window_size = if rem < double_max_tau {
        rem
    } else {
        double_max_tau
    };
    Some((min_tau, max_tau, window_size))
}

/// Computes the unnormalized YIN squared-difference function
/// `out_diff[tau] = sum_{j=0..window_len} (signal[j] - signal[j + tau])^2`
/// for `tau in 1..=eff_max_tau` (with `out_diff[0] = 0.0`) using zero heap allocations and
/// runtime-dispatched `AVX-512F` (16-wide), `AVX2+FMA` (8-wide), `AArch64 NEON` (4-wide), or
/// portable `wide::f32x8` SIMD.
pub(crate) fn compute_yin_difference_into(
    signal: &[f32],
    window_len: usize,
    max_tau: usize,
    out_diff: &mut [f32],
) {
    let Some(first) = out_diff.first_mut() else {
        return;
    };
    *first = 0.0;
    let eff_max_tau = max_tau
        .min(out_diff.len().saturating_sub(1))
        .min(signal.len().saturating_sub(window_len));
    if eff_max_tau == 0 {
        return;
    }
    if window_len == 0 {
        out_diff[1..=eff_max_tau].fill(0.0);
        return;
    }
    compute_yin_difference_range_into(signal, window_len, 1, eff_max_tau, out_diff);
}

/// Computes `out_diff[tau] = sum_{j=0..window_len} (signal[j] - signal[j + tau])^2` for
/// `tau in start_tau.max(1)..=eff_end_tau` without touching elements outside that range.
pub(crate) fn compute_yin_difference_range_into(
    signal: &[f32],
    window_len: usize,
    start_tau: usize,
    end_tau: usize,
    out_diff: &mut [f32],
) {
    let first_tau = start_tau.max(1);
    let eff_end_tau = end_tau
        .min(out_diff.len().saturating_sub(1))
        .min(signal.len().saturating_sub(window_len));
    if first_tau > eff_end_tau {
        return;
    }
    if window_len == 0 {
        out_diff[first_tau..=eff_end_tau].fill(0.0);
        return;
    }

    #[cfg(all(feature = "std", any(target_arch = "x86", target_arch = "x86_64")))]
    {
        if std::is_x86_feature_detected!("avx512f") {
            // SAFETY: Runtime check verified `avx512f`; `1 <= first_tau <= eff_end_tau`,
            // `eff_end_tau < out_diff.len()`, and `eff_end_tau + window_len <= signal.len()`.
            unsafe {
                yin_diff_range_avx512(signal, window_len, first_tau, eff_end_tau, out_diff);
            }
            return;
        }
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
            // SAFETY: Runtime check verified `avx2` + `fma`; `1 <= first_tau <= eff_end_tau`,
            // `eff_end_tau < out_diff.len()`, and `eff_end_tau + window_len <= signal.len()`.
            unsafe {
                yin_diff_range_avx2_fma(signal, window_len, first_tau, eff_end_tau, out_diff);
            }
            return;
        }
    }

    #[cfg(all(feature = "std", target_arch = "aarch64"))]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: Runtime check verified `neon`; `1 <= first_tau <= eff_end_tau`,
        // `eff_end_tau < out_diff.len()`, and `eff_end_tau + window_len <= signal.len()`.
        unsafe {
            yin_diff_range_neon(signal, window_len, first_tau, eff_end_tau, out_diff);
        }
        return;
    }

    #[cfg(all(not(feature = "std"), target_arch = "aarch64", target_feature = "neon"))]
    {
        // SAFETY: Compile-time `neon` is enabled on `aarch64`; `1 <= first_tau <= eff_end_tau`,
        // `eff_end_tau < out_diff.len()`, and `eff_end_tau + window_len <= signal.len()`.
        unsafe {
            yin_diff_range_neon(signal, window_len, first_tau, eff_end_tau, out_diff);
        }
    }

    #[cfg(not(all(not(feature = "std"), target_arch = "aarch64", target_feature = "neon")))]
    yin_diff_range_portable(signal, window_len, first_tau, eff_end_tau, out_diff);
}

/// Finishes scalar remainder `j_start..window_len` across 4 consecutive lags `tau..tau+4`.
#[cfg(any(
    all(feature = "std", any(target_arch = "x86", target_arch = "x86_64")),
    all(target_arch = "aarch64", any(feature = "std", target_feature = "neon"))
))]
#[inline(always)]
fn finish_quad_tau_tail(
    signal: &[f32],
    window_len: usize,
    tau: usize,
    j_start: usize,
    mut sums: [f32; QUAD_TAU_STEP],
    out_diff: &mut [f32],
) {
    let mut j = j_start;
    while j < window_len {
        let x = signal[j];
        let d0 = x - signal[j + tau];
        let d1 = x - signal[j + tau + 1];
        let d2 = x - signal[j + tau + 2];
        let d3 = x - signal[j + tau + 3];
        sums[0] = d0.mul_add(d0, sums[0]);
        sums[1] = d1.mul_add(d1, sums[1]);
        sums[2] = d2.mul_add(d2, sums[2]);
        sums[3] = d3.mul_add(d3, sums[3]);
        j += 1;
    }
    out_diff[tau..tau + QUAD_TAU_STEP].copy_from_slice(&sums);
}

/// Finishes scalar remainder `j_start..window_len` for a single lag `tau`.
#[cfg(any(
    all(feature = "std", any(target_arch = "x86", target_arch = "x86_64")),
    all(target_arch = "aarch64", any(feature = "std", target_feature = "neon"))
))]
#[inline(always)]
fn finish_single_tau_tail(
    signal: &[f32],
    window_len: usize,
    tau: usize,
    j_start: usize,
    mut sum: f32,
) -> f32 {
    let mut j = j_start;
    while j < window_len {
        let d = signal[j] - signal[j + tau];
        sum = d.mul_add(d, sum);
        j += 1;
    }
    sum
}

/// 4-lag × 16-wide `AVX-512F` squared-difference sweep (loads `signal[j..j+16]` once per 4 lags).
///
/// # Safety
/// Caller must ensure `avx512f` is available, `window_len >= 1`, `1 <= first_tau <= eff_end_tau`,
/// `eff_end_tau < out_diff.len()`, and `eff_end_tau + window_len <= signal.len()`.
#[cfg(all(feature = "std", any(target_arch = "x86", target_arch = "x86_64")))]
#[target_feature(enable = "avx512f")]
unsafe fn yin_diff_range_avx512(
    signal: &[f32],
    window_len: usize,
    first_tau: usize,
    eff_end_tau: usize,
    out_diff: &mut [f32],
) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _mm512_fmadd_ps, _mm512_loadu_ps, _mm512_reduce_add_ps, _mm512_setzero_ps, _mm512_sub_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _mm512_fmadd_ps, _mm512_loadu_ps, _mm512_reduce_add_ps, _mm512_setzero_ps, _mm512_sub_ps,
    };

    let ptr = signal.as_ptr();
    let mut tau = first_tau;
    while tau + (QUAD_TAU_STEP - 1) <= eff_end_tau {
        let mut j = 0usize;
        // SAFETY: `tau + 3 <= eff_end_tau`, so for every `j + 16 <= window_len`,
        // `j + 16 <= signal.len()` and `(tau + 3) + j + 16 <= eff_end_tau + window_len <= signal.len()`.
        let sums = unsafe {
            let p_t0 = ptr.add(tau);
            let p_t1 = ptr.add(tau + 1);
            let p_t2 = ptr.add(tau + 2);
            let p_t3 = ptr.add(tau + 3);
            let mut acc0 = _mm512_setzero_ps();
            let mut acc1 = _mm512_setzero_ps();
            let mut acc2 = _mm512_setzero_ps();
            let mut acc3 = _mm512_setzero_ps();
            while j + AVX512_LANES <= window_len {
                let x = _mm512_loadu_ps(ptr.add(j));
                let d0 = _mm512_sub_ps(x, _mm512_loadu_ps(p_t0.add(j)));
                let d1 = _mm512_sub_ps(x, _mm512_loadu_ps(p_t1.add(j)));
                let d2 = _mm512_sub_ps(x, _mm512_loadu_ps(p_t2.add(j)));
                let d3 = _mm512_sub_ps(x, _mm512_loadu_ps(p_t3.add(j)));
                acc0 = _mm512_fmadd_ps(d0, d0, acc0);
                acc1 = _mm512_fmadd_ps(d1, d1, acc1);
                acc2 = _mm512_fmadd_ps(d2, d2, acc2);
                acc3 = _mm512_fmadd_ps(d3, d3, acc3);
                j += AVX512_LANES;
            }
            [
                _mm512_reduce_add_ps(acc0),
                _mm512_reduce_add_ps(acc1),
                _mm512_reduce_add_ps(acc2),
                _mm512_reduce_add_ps(acc3),
            ]
        };
        finish_quad_tau_tail(signal, window_len, tau, j, sums, out_diff);
        tau += QUAD_TAU_STEP;
    }

    while tau <= eff_end_tau {
        let mut j = 0usize;
        // SAFETY: `tau + j + 16 <= eff_end_tau + window_len <= signal.len()` across all loop steps.
        let s = unsafe {
            let p_t = ptr.add(tau);
            let mut acc = _mm512_setzero_ps();
            while j + AVX512_LANES <= window_len {
                let d = _mm512_sub_ps(_mm512_loadu_ps(ptr.add(j)), _mm512_loadu_ps(p_t.add(j)));
                acc = _mm512_fmadd_ps(d, d, acc);
                j += AVX512_LANES;
            }
            _mm512_reduce_add_ps(acc)
        };
        out_diff[tau] = finish_single_tau_tail(signal, window_len, tau, j, s);
        tau += 1;
    }
}

/// 4-lag × 8-wide `AVX2+FMA` squared-difference sweep (loads `signal[j..j+8]` once per 4 lags).
///
/// # Safety
/// Caller must ensure `avx2` and `fma` are available, `window_len >= 1`,
/// `1 <= first_tau <= eff_end_tau < out_diff.len()`, and `eff_end_tau + window_len <= signal.len()`.
#[cfg(all(feature = "std", any(target_arch = "x86", target_arch = "x86_64")))]
#[target_feature(enable = "avx2,fma")]
unsafe fn yin_diff_range_avx2_fma(
    signal: &[f32],
    window_len: usize,
    first_tau: usize,
    eff_end_tau: usize,
    out_diff: &mut [f32],
) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _mm_add_ps, _mm_add_ss, _mm_cvtss_f32, _mm_movehl_ps, _mm_shuffle_ps, _mm_storeu_ps,
        _mm256_castps256_ps128, _mm256_extractf128_ps, _mm256_fmadd_ps, _mm256_hadd_ps,
        _mm256_loadu_ps, _mm256_setzero_ps, _mm256_sub_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _mm_add_ps, _mm_add_ss, _mm_cvtss_f32, _mm_movehl_ps, _mm_shuffle_ps, _mm_storeu_ps,
        _mm256_castps256_ps128, _mm256_extractf128_ps, _mm256_fmadd_ps, _mm256_hadd_ps,
        _mm256_loadu_ps, _mm256_setzero_ps, _mm256_sub_ps,
    };

    let ptr = signal.as_ptr();
    let mut tau = first_tau;
    while tau + (QUAD_TAU_STEP - 1) <= eff_end_tau {
        let mut j = 0usize;
        let mut sums = [0.0_f32; QUAD_TAU_STEP];
        // SAFETY: `tau + 3 <= eff_end_tau`, so `(tau + 3) + j + 8 <= eff_end_tau + window_len <= signal.len()`,
        // and `sums` holds exactly 4 contiguous `f32` lanes for `_mm_storeu_ps`.
        unsafe {
            let p_t0 = ptr.add(tau);
            let p_t1 = ptr.add(tau + 1);
            let p_t2 = ptr.add(tau + 2);
            let p_t3 = ptr.add(tau + 3);
            let mut acc0 = _mm256_setzero_ps();
            let mut acc1 = _mm256_setzero_ps();
            let mut acc2 = _mm256_setzero_ps();
            let mut acc3 = _mm256_setzero_ps();
            while j + AVX2_LANES <= window_len {
                let x = _mm256_loadu_ps(ptr.add(j));
                let d0 = _mm256_sub_ps(x, _mm256_loadu_ps(p_t0.add(j)));
                let d1 = _mm256_sub_ps(x, _mm256_loadu_ps(p_t1.add(j)));
                let d2 = _mm256_sub_ps(x, _mm256_loadu_ps(p_t2.add(j)));
                let d3 = _mm256_sub_ps(x, _mm256_loadu_ps(p_t3.add(j)));
                acc0 = _mm256_fmadd_ps(d0, d0, acc0);
                acc1 = _mm256_fmadd_ps(d1, d1, acc1);
                acc2 = _mm256_fmadd_ps(d2, d2, acc2);
                acc3 = _mm256_fmadd_ps(d3, d3, acc3);
                j += AVX2_LANES;
            }
            let pair01 = _mm256_hadd_ps(acc0, acc1);
            let pair23 = _mm256_hadd_ps(acc2, acc3);
            let quad = _mm256_hadd_ps(pair01, pair23);
            let reduced = _mm_add_ps(
                _mm256_castps256_ps128(quad),
                _mm256_extractf128_ps::<1>(quad),
            );
            _mm_storeu_ps(sums.as_mut_ptr(), reduced);
        }
        finish_quad_tau_tail(signal, window_len, tau, j, sums, out_diff);
        tau += QUAD_TAU_STEP;
    }

    while tau <= eff_end_tau {
        let mut j = 0usize;
        // SAFETY: `tau + j + 8 <= eff_end_tau + window_len <= signal.len()` across all loop steps.
        let s = unsafe {
            let p_t = ptr.add(tau);
            let mut acc = _mm256_setzero_ps();
            while j + AVX2_LANES <= window_len {
                let d = _mm256_sub_ps(_mm256_loadu_ps(ptr.add(j)), _mm256_loadu_ps(p_t.add(j)));
                acc = _mm256_fmadd_ps(d, d, acc);
                j += AVX2_LANES;
            }
            let lo = _mm256_castps256_ps128(acc);
            let hi = _mm256_extractf128_ps::<1>(acc);
            let s4 = _mm_add_ps(lo, hi);
            let s2 = _mm_add_ps(s4, _mm_movehl_ps(s4, s4));
            let s1 = _mm_add_ss(s2, _mm_shuffle_ps::<0x55>(s2, s2));
            _mm_cvtss_f32(s1)
        };
        out_diff[tau] = finish_single_tau_tail(signal, window_len, tau, j, s);
        tau += 1;
    }
}

/// 4-lag × 4-wide `AArch64 NEON` squared-difference sweep (loads `signal[j..j+4]` once per 4 lags).
///
/// # Safety
/// Caller must ensure `neon` is available, `window_len >= 1`, `1 <= first_tau <= eff_end_tau`,
/// `eff_end_tau < out_diff.len()`, and `eff_end_tau + window_len <= signal.len()`.
#[cfg(all(target_arch = "aarch64", any(feature = "std", target_feature = "neon")))]
#[target_feature(enable = "neon")]
unsafe fn yin_diff_range_neon(
    signal: &[f32],
    window_len: usize,
    first_tau: usize,
    eff_end_tau: usize,
    out_diff: &mut [f32],
) {
    use core::arch::aarch64::{vaddvq_f32, vdupq_n_f32, vfmaq_f32, vld1q_f32, vsubq_f32};

    let ptr = signal.as_ptr();
    let mut tau = first_tau;
    while tau + (QUAD_TAU_STEP - 1) <= eff_end_tau {
        let mut j = 0usize;
        // SAFETY: `tau + 3 <= eff_end_tau`, so `(tau + 3) + j + 4 <= eff_end_tau + window_len <= signal.len()`.
        let sums = unsafe {
            let p_t0 = ptr.add(tau);
            let p_t1 = ptr.add(tau + 1);
            let p_t2 = ptr.add(tau + 2);
            let p_t3 = ptr.add(tau + 3);
            let mut acc0 = vdupq_n_f32(0.0);
            let mut acc1 = vdupq_n_f32(0.0);
            let mut acc2 = vdupq_n_f32(0.0);
            let mut acc3 = vdupq_n_f32(0.0);
            while j + NEON_LANES <= window_len {
                let x = vld1q_f32(ptr.add(j));
                let d0 = vsubq_f32(x, vld1q_f32(p_t0.add(j)));
                let d1 = vsubq_f32(x, vld1q_f32(p_t1.add(j)));
                let d2 = vsubq_f32(x, vld1q_f32(p_t2.add(j)));
                let d3 = vsubq_f32(x, vld1q_f32(p_t3.add(j)));
                acc0 = vfmaq_f32(acc0, d0, d0);
                acc1 = vfmaq_f32(acc1, d1, d1);
                acc2 = vfmaq_f32(acc2, d2, d2);
                acc3 = vfmaq_f32(acc3, d3, d3);
                j += NEON_LANES;
            }
            [
                vaddvq_f32(acc0),
                vaddvq_f32(acc1),
                vaddvq_f32(acc2),
                vaddvq_f32(acc3),
            ]
        };
        finish_quad_tau_tail(signal, window_len, tau, j, sums, out_diff);
        tau += QUAD_TAU_STEP;
    }

    while tau <= eff_end_tau {
        let mut j = 0usize;
        // SAFETY: `tau + j + 4 <= eff_end_tau + window_len <= signal.len()` across all loop steps.
        let s = unsafe {
            let p_t = ptr.add(tau);
            let mut acc = vdupq_n_f32(0.0);
            while j + NEON_LANES <= window_len {
                let d = vsubq_f32(vld1q_f32(ptr.add(j)), vld1q_f32(p_t.add(j)));
                acc = vfmaq_f32(acc, d, d);
                j += NEON_LANES;
            }
            vaddvq_f32(acc)
        };
        out_diff[tau] = finish_single_tau_tail(signal, window_len, tau, j, s);
        tau += 1;
    }
}

/// Safe portable dual-lag × 8-wide `wide::f32x8` kernel for `no_std` MCUs, `wasm32`, and fallback hosts.
#[cfg(any(
    test,
    not(all(not(feature = "std"), target_arch = "aarch64", target_feature = "neon"))
))]
fn yin_diff_range_portable(
    signal: &[f32],
    window_len: usize,
    first_tau: usize,
    eff_end_tau: usize,
    out_diff: &mut [f32],
) {
    let (x_chunks, x_tail) = signal[..window_len].as_chunks::<PORTABLE_LANES>();
    let mut tau = first_tau;
    while tau < eff_end_tau {
        let (y0_chunks, y0_tail) = signal[tau..tau + window_len].as_chunks::<PORTABLE_LANES>();
        let (y1_chunks, y1_tail) =
            signal[tau + 1..tau + 1 + window_len].as_chunks::<PORTABLE_LANES>();
        let mut acc0 = wide::f32x8::ZERO;
        let mut acc1 = wide::f32x8::ZERO;
        for ((&xv, &yv0), &yv1) in x_chunks.iter().zip(y0_chunks).zip(y1_chunks) {
            let x = wide::f32x8::from(xv);
            let d0 = x - wide::f32x8::from(yv0);
            let d1 = x - wide::f32x8::from(yv1);
            acc0 += d0 * d0;
            acc1 += d1 * d1;
        }
        let mut s0 = acc0.reduce_add();
        let mut s1 = acc1.reduce_add();
        for ((&x, &y0), &y1) in x_tail.iter().zip(y0_tail).zip(y1_tail) {
            let d0 = x - y0;
            let d1 = x - y1;
            s0 += d0 * d0;
            s1 += d1 * d1;
        }
        out_diff[tau] = s0;
        out_diff[tau + 1] = s1;
        tau += DUAL_TAU_STEP;
    }

    if tau <= eff_end_tau {
        let (y_chunks, y_tail) = signal[tau..tau + window_len].as_chunks::<PORTABLE_LANES>();
        let mut acc = wide::f32x8::ZERO;
        for (&xv, &yv) in x_chunks.iter().zip(y_chunks) {
            let d = wide::f32x8::from(xv) - wide::f32x8::from(yv);
            acc += d * d;
        }
        let mut s = acc.reduce_add();
        for (&x, &y) in x_tail.iter().zip(y_tail) {
            let d = x - y;
            s += d * d;
        }
        out_diff[tau] = s;
    }
}

/// Step 2: Converts unnormalized squared differences in `buf` into the CMNDF in-place.
fn normalize_cmndf_in_place(buf: &mut [f32]) {
    let Some((first, rest)) = buf.split_first_mut() else {
        return;
    };
    *first = 1.0;
    let mut running_sum = 0.0_f32;
    for (idx, slot) in rest.iter_mut().enumerate() {
        let diff_tau = *slot;
        running_sum += diff_tau;
        let tau = (idx + 1) as f32;
        *slot = if running_sum.is_finite() && running_sum > f32::EPSILON {
            diff_tau / (running_sum / tau)
        } else {
            1.0
        };
    }
}

/// Steps 3: Absolute thresholding to find the best lag.
fn find_best_tau(cmndf: &[f32], min_tau: usize, max_tau: usize, threshold: f32) -> Option<usize> {
    if min_tau >= max_tau || max_tau > cmndf.len() {
        return None;
    }
    // Try to find a value below threshold
    let mut tau_found = None;
    for (tau, &cmndf_tau) in cmndf.iter().enumerate().take(max_tau).skip(min_tau) {
        if cmndf_tau < threshold {
            tau_found = Some(tau);
            break;
        }
    }

    let tau = if let Some(t) = tau_found {
        // Find the first local minimum after falling below threshold
        let mut min_t = t;
        for search_t in t..max_tau {
            if cmndf[search_t] < cmndf[min_t] {
                min_t = search_t;
            } else if search_t > min_t {
                break;
            }
        }
        // Sub-octave fundamental disambiguation: when F1 sits on the 2nd or 3rd harmonic
        // (common on open/back human vowels like /oʊ/ and /ɑː/), `min_t` lands at `T0/2` or `T0/3`
        // with an incomplete odd-harmonic dip (`> SUB_OCTAVE_DISAMBIG_MIN_CMNDF`) while the true
        // fundamental `2*min_t` / `3*min_t` has a >2.8x deeper CMNDF minimum.
        let first_val = cmndf[min_t];
        if first_val > SUB_OCTAVE_DISAMBIG_MIN_CMNDF {
            for mult in [2_usize, 3] {
                let sub_center = min_t * mult;
                let lo = sub_center.saturating_sub(min_t / 12 + 2).max(min_tau);
                let hi = (sub_center + min_t / 12 + 3).min(max_tau);
                if lo < hi {
                    let mut best_sub = lo;
                    for s in lo..hi {
                        if cmndf[s] < cmndf[best_sub] {
                            best_sub = s;
                        }
                    }
                    if cmndf[best_sub] < first_val * SUB_OCTAVE_DEPTH_RATIO {
                        min_t = best_sub;
                        break;
                    }
                }
            }
        }
        min_t
    } else {
        // Global minimum fallback
        let mut min_t = min_tau;
        for t in min_tau..max_tau {
            if cmndf[t] < cmndf[min_t] {
                min_t = t;
            }
        }
        if cmndf[min_t].partial_cmp(&1.0) != Some(core::cmp::Ordering::Less) {
            return None;
        }
        min_t
    };

    if tau == 0 || tau >= max_tau {
        None
    } else {
        Some(tau)
    }
}

/// Step 4: Parabolic interpolation for sub-sample accuracy.
const fn interpolate_tau(cmndf: &[f32], tau: usize, max_tau: usize) -> f32 {
    let mut better_tau = tau as f32;
    if tau > 0 && tau + 1 < max_tau {
        let alpha = cmndf[tau - 1];
        let beta = cmndf[tau];
        let gamma = cmndf[tau + 1];

        let denom: f32 = 2.0 * (alpha - 2.0 * beta + gamma);
        if denom.abs() > f32::EPSILON {
            let p = (alpha - gamma) / denom;
            better_tau += p;
        }
    }
    better_tau
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use core::f32::consts::PI;

    use super::*;

    fn generate_sine_wave(freq: f32, sample_rate: f32, duration_secs: f32) -> Vec<f32> {
        let num_samples = (sample_rate * duration_secs) as usize;
        let mut samples = vec![0.0; num_samples];
        for (i, sample) in samples.iter_mut().enumerate() {
            let t = i as f32 / sample_rate;
            *sample = (2.0 * PI * freq * t).sin();
        }
        samples
    }

    #[test]
    fn test_yin_440hz() {
        let sample_rate = 44100.0;
        let freq = 440.0;
        let samples = generate_sine_wave(freq, sample_rate, 0.5);

        let detected = detect_pitch_yin(&samples, sample_rate, 20.0, 2000.0, DEFAULT_YIN_THRESHOLD);

        assert!(detected.is_some());
        let detected_freq = detected.unwrap();
        #[cfg(feature = "std")]
        println!("Detected: {detected_freq}, Expected: {freq}");
        assert!((detected_freq - freq).abs() < 1.0); // Allow 1 Hz tolerance
    }

    #[test]
    fn test_yin_110hz() {
        let sample_rate = 44100.0;
        let freq = 110.0;
        let samples = generate_sine_wave(freq, sample_rate, 0.5);

        let detected = detect_pitch_yin(&samples, sample_rate, 20.0, 2000.0, DEFAULT_YIN_THRESHOLD);

        assert!(detected.is_some());
        let detected_freq = detected.unwrap();
        #[cfg(feature = "std")]
        println!("Detected: {detected_freq}, Expected: {freq}");
        assert!((detected_freq - freq).abs() < 1.0); // Allow 1 Hz tolerance
    }

    #[test]
    fn test_pitch_detection_edge_cases() {
        // Empty slice
        let empty: &[f32] = &[];
        let detected = detect_pitch_yin(empty, 44100.0, 20.0, 2000.0, DEFAULT_YIN_THRESHOLD);
        assert!(detected.is_none());

        // Extremely short impulse
        let mut short_impulse = vec![0.0; 64];
        short_impulse[10] = 1.0;
        short_impulse[11] = -1.0;
        let detected =
            detect_pitch_yin(&short_impulse, 44100.0, 20.0, 2000.0, DEFAULT_YIN_THRESHOLD);
        // It shouldn't panic, but might not detect pitch
        assert!(detected.is_none() || detected.unwrap() > 0.0);

        // All zeroes (silent malformed chunk)
        let silence = vec![0.0; 1024];
        let detected = detect_pitch_yin(&silence, 44100.0, 20.0, 2000.0, DEFAULT_YIN_THRESHOLD);
        assert!(detected.is_none());

        // Malformed / Infinity chunks
        let nan_buf = vec![f32::NAN; 1024];
        let detected = detect_pitch_yin(&nan_buf, 44100.0, 20.0, 2000.0, DEFAULT_YIN_THRESHOLD);
        // We expect it not to panic. It likely returns None since logic will fail.
        assert!(detected.is_none() || detected.unwrap() >= 0.0);

        // One single sample
        let single = vec![1.0; 1];
        let detected = detect_pitch_yin(&single, 44100.0, 20.0, 2000.0, DEFAULT_YIN_THRESHOLD);
        assert!(detected.is_none());
    }

    #[test]
    fn test_spectral_440hz() {
        let sample_rate = 44100.0;
        let freq = 440.0;
        let samples = generate_sine_wave(freq, sample_rate, 0.5);
        let detected =
            detect_multipitch_spectral(&samples[..4096], sample_rate, 50.0, 2000.0, 6, -20.0);
        #[cfg(feature = "std")]
        println!("Detected freqs: {detected:?}");
        assert_ne!(detected.len(), 0);
        // Allow tolerance for bin size (44100/4096 ≈ 10.76 Hz)
        assert!(
            (detected[0] - freq).abs() < 15.0,
            "Detected: {}, Expected: {}",
            detected[0],
            freq
        );
    }

    fn naive_scalar_yin_diff(signal: &[f32], window_len: usize, max_tau: usize, out: &mut [f32]) {
        let Some(first) = out.first_mut() else {
            return;
        };
        *first = 0.0;
        let eff_max = max_tau
            .min(out.len().saturating_sub(1))
            .min(signal.len().saturating_sub(window_len));
        for (tau, slot) in out.iter_mut().enumerate().take(eff_max + 1).skip(1) {
            let mut sum = 0.0_f32;
            for j in 0..window_len {
                let d = signal[j] - signal[j + tau];
                sum += d * d;
            }
            *slot = sum;
        }
    }

    fn assert_diff_parity(actual: &[f32], expected: &[f32], window_len: usize, max_tau: usize) {
        assert_eq!(actual.len(), expected.len());
        for (tau, (&got, &exp)) in actual.iter().zip(expected).enumerate() {
            if exp.is_nan() {
                assert!(
                    got.is_nan(),
                    "w={window_len}, max_tau={max_tau}, tau={tau}: expected NaN, got {got}"
                );
                continue;
            }
            if exp == 0.0 {
                assert_eq!(
                    got, 0.0,
                    "w={window_len}, max_tau={max_tau}, tau={tau}: expected 0.0, got {got}"
                );
                continue;
            }
            let rel_err = (got - exp).abs() / exp.abs().max(1.0e-6);
            assert!(
                rel_err < 1.0e-5,
                "w={window_len}, max_tau={max_tau}, tau={tau}: got={got}, exp={exp}, rel_err={rel_err:.3e}"
            );
        }
    }

    #[test]
    fn test_yin_difference_simd_parity_across_sizes_and_kernels() {
        const SENTINEL: f32 = -42.5;
        const SMALL_SIZES: [usize; 10] = [0, 1, 3, 7, 15, 16, 17, 31, 63, 65];
        const LARGE_SIZES: [usize; 3] = [513, 768, 1536];
        const ALL_TAUS: [usize; 13] = [0, 1, 3, 7, 15, 16, 17, 31, 63, 65, 513, 768, 1536];

        let raw_signal: Vec<f32> = (0..3_200)
            .map(|i| {
                let x = i as f32;
                0.62 * libm::sinf(0.0713 * x)
                    + 0.31 * libm::cosf(0.1931 * x + 0.4)
                    + 0.14 * libm::sinf(0.5179 * x - 1.1)
            })
            .collect();

        // Exhaustive small/prime/boundary grid including unaligned slice offset `+3`.
        let unaligned = &raw_signal[3..];
        for &w in &SMALL_SIZES {
            for &mt in &SMALL_SIZES {
                let mut got = vec![SENTINEL; mt + 3];
                let mut exp = vec![SENTINEL; mt + 3];
                compute_yin_difference_into(unaligned, w, mt, &mut got);
                naive_scalar_yin_diff(unaligned, w, mt, &mut exp);
                assert_diff_parity(&got, &exp, w, mt);

                if w > 0 && mt > 0 {
                    let mut port = vec![SENTINEL; mt + 3];
                    port[0] = 0.0;
                    yin_diff_range_portable(unaligned, w, 1, mt, &mut port);
                    assert_diff_parity(&port, &exp, w, mt);
                }
            }
        }

        // Large production windows (`513`, `768`, `1536`) across odd/prime/large lags + all ISA paths.
        for &w in &LARGE_SIZES {
            for &mt in &ALL_TAUS {
                let tail_taus = if mt <= 65 || w == mt || (w == 1536 && mt >= 513) {
                    mt
                } else {
                    continue;
                };
                let mut got = vec![SENTINEL; tail_taus + 2];
                let mut exp = vec![SENTINEL; tail_taus + 2];
                compute_yin_difference_into(&raw_signal[1..], w, tail_taus, &mut got);
                naive_scalar_yin_diff(&raw_signal[1..], w, tail_taus, &mut exp);
                assert_diff_parity(&got, &exp, w, tail_taus);

                if tail_taus > 0 {
                    let mut port = vec![SENTINEL; tail_taus + 2];
                    port[0] = 0.0;
                    yin_diff_range_portable(&raw_signal[1..], w, 1, tail_taus, &mut port);
                    assert_diff_parity(&port, &exp, w, tail_taus);

                    #[cfg(all(feature = "std", any(target_arch = "x86", target_arch = "x86_64")))]
                    if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma")
                    {
                        let mut avx2 = vec![SENTINEL; tail_taus + 2];
                        avx2[0] = 0.0;
                        // SAFETY: Runtime check verified `avx2` + `fma` and slice bounds hold.
                        unsafe {
                            yin_diff_range_avx2_fma(&raw_signal[1..], w, 1, tail_taus, &mut avx2);
                        }
                        assert_diff_parity(&avx2, &exp, w, tail_taus);
                    }

                    #[cfg(all(feature = "std", any(target_arch = "x86", target_arch = "x86_64")))]
                    if std::is_x86_feature_detected!("avx512f") {
                        let mut avx512 = vec![SENTINEL; tail_taus + 2];
                        avx512[0] = 0.0;
                        // SAFETY: Runtime check verified `avx512f` and slice bounds hold.
                        unsafe {
                            yin_diff_range_avx512(&raw_signal[1..], w, 1, tail_taus, &mut avx512);
                        }
                        assert_diff_parity(&avx512, &exp, w, tail_taus);
                    }

                    #[cfg(all(feature = "std", target_arch = "aarch64"))]
                    if std::arch::is_aarch64_feature_detected!("neon") {
                        let mut neon = vec![SENTINEL; tail_taus + 2];
                        neon[0] = 0.0;
                        // SAFETY: Runtime check verified `neon` and slice bounds hold.
                        unsafe {
                            yin_diff_range_neon(&raw_signal[1..], w, 1, tail_taus, &mut neon);
                        }
                        assert_diff_parity(&neon, &exp, w, tail_taus);
                    }
                }
            }
        }

        // Incremental sub-range split (`1..=17` then `18..=65`) must match full `1..=65`.
        let mut split = vec![SENTINEL; 68];
        let mut full = vec![SENTINEL; 68];
        compute_yin_difference_into(unaligned, 513, 17, &mut split[..18]);
        compute_yin_difference_range_into(unaligned, 513, 18, 65, &mut split);
        compute_yin_difference_into(unaligned, 513, 65, &mut full);
        assert_diff_parity(&split, &full, 513, 65);
    }

    #[test]
    fn test_yin_difference_silent_dc_nan_and_clamp_safety() {
        // Empty / oversized / usize::MAX clamp checks (zero panics, exact clamping).
        let mut empty_out: [f32; 0] = [];
        compute_yin_difference_into(&[1.0, 2.0], 1, 4, &mut empty_out);
        let mut one_out = [9.0_f32; 1];
        compute_yin_difference_into(&[1.0, 2.0], 1, 4, &mut one_out);
        assert_eq!(one_out[0], 0.0);

        let short_sig = [1.0_f32, -1.0, 2.0, -2.0, 0.5];
        let mut clamped = [7.0_f32; 8];
        compute_yin_difference_into(&short_sig, 3, 99, &mut clamped);
        assert_eq!(clamped[0], 0.0);
        assert!((clamped[1] - 29.0).abs() < 1.0e-5);
        assert!((clamped[2] - 4.25).abs() < 1.0e-5);
        assert_eq!(&clamped[3..], &[7.0; 5]);

        let mut max_clamp = [5.0_f32; 4];
        compute_yin_difference_into(&short_sig, usize::MAX, usize::MAX, &mut max_clamp);
        assert_eq!(max_clamp, [0.0, 5.0, 5.0, 5.0]);

        // Zero-length window fills `0..=eff_max_tau` with exact zeros.
        let mut zero_win = [3.0_f32; 5];
        compute_yin_difference_into(&short_sig, 0, 3, &mut zero_win);
        assert_eq!(zero_win, [0.0, 0.0, 0.0, 0.0, 3.0]);

        // Silence and constant DC produce exact 0.0 differences and `None` pitch.
        let dc = vec![0.375_f32; 2_048];
        let mut dc_diff = vec![1.0_f32; 257];
        compute_yin_difference_into(&dc, 768, 256, &mut dc_diff);
        assert!(dc_diff.iter().all(|&v| v == 0.0));
        assert!(detect_pitch_yin(&dc, 48_000.0, 50.0, 1_800.0, DEFAULT_YIN_THRESHOLD).is_none());

        // Sparse NaN and +/-Infinity propagation matches scalar without panicking.
        let mut nonfinite = vec![0.25_f32; 160];
        nonfinite[75] = f32::NAN;
        nonfinite[91] = f32::INFINITY;
        let mut nf_got = vec![0.0_f32; 34];
        let mut nf_exp = vec![0.0_f32; 34];
        compute_yin_difference_into(&nonfinite, 65, 33, &mut nf_got);
        naive_scalar_yin_diff(&nonfinite, 65, 33, &mut nf_exp);
        for (&got_v, &exp_v) in nf_got.iter().zip(&nf_exp) {
            assert_eq!(got_v.is_nan(), exp_v.is_nan());
            assert_eq!(got_v.is_infinite(), exp_v.is_infinite());
        }
        let inf_buf = vec![f32::INFINITY; 4_096];
        assert!(
            detect_pitch_yin(&inf_buf, 48_000.0, 50.0, 2_000.0, DEFAULT_YIN_THRESHOLD).is_none()
        );
    }

    #[test]
    fn test_yin_f0_accuracy_55hz_to_1760hz_and_192khz() {
        const TEST_FREQS_HZ: [f32; 9] = [
            55.0, 82.41, 110.0, 164.81, 220.0, 440.0, 659.25, 880.0, 1760.0,
        ];
        for &sr in &[44_100.0_f32, 48_000.0, 192_000.0] {
            let max_tau = (sr / 45.0) as usize;
            let mut scratch = vec![0.0_f32; max_tau];
            let frames = max_tau * 3 + 64;
            for &freq in &TEST_FREQS_HZ {
                let signal: Vec<f32> = (0..frames)
                    .map(|i| {
                        let phase = core::f32::consts::TAU * freq * (i as f32) / sr;
                        0.65 * libm::sinf(phase)
                            + 0.25 * libm::sinf(2.0 * phase)
                            + 0.10 * libm::sinf(3.0 * phase)
                    })
                    .collect();
                let f0 = detect_pitch_yin_in_place(
                    &signal,
                    sr,
                    45.0,
                    2_200.0,
                    DEFAULT_YIN_THRESHOLD,
                    &mut scratch,
                )
                .expect("should detect clean harmonic F0 across 55..1760 Hz");
                let cents = (1_200.0 * libm::log2f(f0 / freq)).abs();
                assert!(
                    cents < 5.0,
                    "sr={sr} Hz, expected={freq} Hz, got={f0:.3} Hz ({cents:.3} cents)"
                );
            }
        }
    }
}
