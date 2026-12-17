//! YIN/pYIN pitch detection and 13-scale pitch quantization for [`super::PitchLockNode`].

use alloc::{vec, vec::Vec};
use core::num::NonZeroUsize;

use microfft::real::{rfft_1024, rfft_2048, rfft_4096, rfft_8192};

use super::{
    MAX_HARMONY_VOICES, MAX_PITCH_CANDIDATES, PITCH_LOCK_MODE_MELODY, PITCH_LOCK_MODE_SCALE,
    PitchLockNode, SCALE_INTERVALS, TAU_SEARCH_MARGIN,
};
use crate::fast_math::{FastMathExt, ext::MissingFloatExt, semitone_ratio};

#[cfg(feature = "std")]
const DEFAULT_YIN_FFT_CAP: usize = 8_192;
#[cfg(not(feature = "std"))]
const DEFAULT_YIN_FFT_CAP: usize = 2_048;

#[cfg(feature = "std")]
const DEFAULT_YIN_PREFIX_CAP: usize = 4_608;
#[cfg(not(feature = "std"))]
const DEFAULT_YIN_PREFIX_CAP: usize = 1_537;

/// Maximum `microfft` RFFT size enabled in `Cargo.toml` (`size-8192`; larger windows use SIMD YIN).
const MAX_YIN_FFT_LEN: usize = 8_192;

/// Minimum lag horizon above which `O(M log M)` Wiener-Khinchin RFFT beats direct `O(N * tau)` SIMD.
const MIN_FFT_YIN_MAX_TAU: usize = 48;
/// Keeps at least `1 / MIN_YIN_WINDOW_DIVISOR` (`20%`) of `signal` as the fixed YIN window `W`.
const MIN_YIN_WINDOW_DIVISOR: usize = 5;
/// Minimum analysis slice length required for parabolic YIN pitch estimation.
const MIN_YIN_SIGNAL_LEN: usize = 4;

/// Pre-allocated real-FFT Wiener-Khinchin autocorrelation buffers (`0` RT allocations up to `192 kHz`).
#[derive(Debug, Clone)]
pub(super) struct YinFftScratch {
    real_buf: Vec<f32>,
    power_buf: Vec<f32>,
    prefix_sq: Vec<f64>,
}

impl YinFftScratch {
    #[must_use]
    pub(super) fn new_preallocated() -> Self {
        Self {
            real_buf: vec![0.0_f32; DEFAULT_YIN_FFT_CAP],
            power_buf: vec![0.0_f32; DEFAULT_YIN_FFT_CAP],
            prefix_sq: vec![0.0_f64; DEFAULT_YIN_PREFIX_CAP],
        }
    }

    pub(super) fn clear(&mut self) {
        self.real_buf.fill(0.0);
        self.power_buf.fill(0.0);
        self.prefix_sq.fill(0.0);
    }
}

impl PitchLockNode {
    /// YIN/pYIN pitch detection algorithm (test convenience wrapper).
    #[cfg(test)]
    #[inline(always)]
    pub(super) fn detect_pitch(
        signal: &[f32],
        sample_rate: f32,
        yin_buffer: &mut Vec<f32>,
        previous_tau: Option<NonZeroUsize>,
    ) -> Option<f32> {
        Self::detect_pitch_with_reference(signal, sample_rate, yin_buffer, previous_tau, 0.0)
    }

    #[cfg(test)]
    #[inline(always)]
    pub(super) fn detect_pitch_with_reference(
        signal: &[f32],
        sample_rate: f32,
        yin_buffer: &mut Vec<f32>,
        previous_tau: Option<NonZeroUsize>,
        reference_pitch_hz: f32,
    ) -> Option<f32> {
        let mut scratch = YinFftScratch::new_preallocated();
        Self::detect_pitch_with_scratch(
            signal,
            sample_rate,
            yin_buffer,
            &mut scratch,
            previous_tau,
            reference_pitch_hz,
        )
    }

    /// YIN/pYIN pitch detection using pre-allocated Wiener-Khinchin FFT autocorrelation scratch.
    ///
    /// When `reference_pitch_hz > 20.0`, the search range is anchored within ±5.5 semitones
    /// (`[0.72 * tau_ref, 1.38 * tau_ref]`) so formant harmonics (`2 * f0`, `3 * f0`) or
    /// sub-harmonics (`0.5 * f0`) on synthesized/monotonized vocals can never cause octave jumps.
    /// When `previous_tau` is provided on unconstrained signals, the narrow search is attempted
    /// first and automatically falls back to the full `[55 Hz, 950 Hz]` range if no confident
    /// voiced minimum is found.
    pub(super) fn detect_pitch_with_scratch(
        signal: &[f32],
        sample_rate: f32,
        yin_buffer: &mut Vec<f32>,
        scratch: &mut YinFftScratch,
        previous_tau: Option<NonZeroUsize>,
        reference_pitch_hz: f32,
    ) -> Option<f32> {
        let n = signal.len();
        if n < MIN_YIN_SIGNAL_LEN || !sample_rate.is_finite() || sample_rate <= 0.0 {
            return None;
        }
        let max_signal_tau = n.saturating_sub((n / MIN_YIN_WINDOW_DIVISOR).max(1));
        let (full_min_tau, full_max_tau) =
            if reference_pitch_hz.is_finite() && reference_pitch_hz > 20.0 {
                let ref_tau = sample_rate / reference_pitch_hz.clamp(40.0, 1200.0);
                let lo = ((ref_tau * 0.72) as usize).max(2);
                let hi = (libm::ceilf(ref_tau * 1.38) as usize).min(max_signal_tau);
                (lo, hi)
            } else {
                Self::compute_tau_range(sample_rate, max_signal_tau, None)
            };

        let (min_tau, max_tau) = if reference_pitch_hz.is_finite() && reference_pitch_hz > 20.0 {
            (full_min_tau, full_max_tau)
        } else {
            Self::compute_tau_range(sample_rate, max_signal_tau, previous_tau)
        };

        if min_tau >= max_tau {
            return None;
        }
        let needed_max = full_max_tau.max(max_tau);
        if yin_buffer.len() <= needed_max {
            #[cfg(feature = "std")]
            let in_rt = crate::safety::is_in_real_time_context();
            #[cfg(not(feature = "std"))]
            let in_rt = false;
            if needed_max < yin_buffer.capacity() || !in_rt {
                yin_buffer.resize(needed_max + 1, 0.0);
            }
        }
        let max_buf_tau = yin_buffer.len().saturating_sub(1);
        let full_max_tau = full_max_tau.min(max_buf_tau).min(max_signal_tau);
        let max_tau = max_tau.min(full_max_tau);
        if min_tau >= max_tau {
            return None;
        }

        let window_len = n - (full_max_tau - 1);
        let mut running_sum = 0.0_f32;
        let fft_state = Self::try_prepare_yin_fft(signal, scratch, full_max_tau);
        if let Some(fft_len) = fft_state {
            yin_buffer[0] = 1.0;
            Self::normalize_yin_from_fft(
                n,
                fft_len,
                scratch,
                yin_buffer,
                1,
                max_tau,
                &mut running_sum,
            );
        } else {
            Self::compute_and_normalize_yin_range(
                signal,
                window_len,
                yin_buffer,
                1,
                max_tau,
                &mut running_sum,
            );
        }

        let mut best_tau = Self::find_yin_candidates(yin_buffer, min_tau, max_tau);
        if best_tau == 0
            && previous_tau.is_some()
            && (min_tau > full_min_tau || max_tau < full_max_tau)
        {
            if max_tau < full_max_tau {
                if let Some(fft_len) = fft_state {
                    Self::normalize_yin_from_fft(
                        n,
                        fft_len,
                        scratch,
                        yin_buffer,
                        max_tau.max(1),
                        full_max_tau,
                        &mut running_sum,
                    );
                } else {
                    Self::compute_and_normalize_yin_range(
                        signal,
                        window_len,
                        yin_buffer,
                        max_tau.max(1),
                        full_max_tau,
                        &mut running_sum,
                    );
                }
            }
            best_tau = Self::find_yin_candidates_excluding_narrow(
                yin_buffer,
                full_min_tau,
                min_tau,
                max_tau,
                full_max_tau,
            );
            if best_tau > 0 && Self::is_genuine_periodic_tau(signal, best_tau) {
                if fft_state.is_some() {
                    Self::refine_yin_triplet_exact(
                        signal,
                        yin_buffer,
                        scratch,
                        best_tau,
                        full_max_tau,
                    );
                }
                return Some(
                    sample_rate / Self::interpolate_yin_pitch(yin_buffer, best_tau, full_max_tau),
                );
            }
        }
        if best_tau > 0 && Self::is_genuine_periodic_tau(signal, best_tau) {
            if fft_state.is_some() {
                Self::refine_yin_triplet_exact(signal, yin_buffer, scratch, best_tau, max_tau);
            }
            Some(sample_rate / Self::interpolate_yin_pitch(yin_buffer, best_tau, max_tau))
        } else {
            None
        }
    }

    /// Rejects spurious `d(tau) ≈ 0` minima caused by localized transients or plosive onsets
    /// where `signal[..n - tau]` or `signal[tau..]` is silent rather genuinely periodic.
    fn is_genuine_periodic_tau(signal: &[f32], tau: usize) -> bool {
        let n = signal.len();
        if tau == 0 || tau >= n {
            return false;
        }
        let count = n - tau;
        let a_slice = &signal[..count];
        let b_slice = &signal[tau..tau + count];
        let (a8, a_tail) = a_slice.as_chunks::<8>();
        let (b8, b_tail) = b_slice.as_chunks::<8>();
        let mut acc_a = wide::f32x8::ZERO;
        let mut acc_b = wide::f32x8::ZERO;
        let mut acc_dot = wide::f32x8::ZERO;
        for (&av, &bv) in a8.iter().zip(b8) {
            let va = wide::f32x8::from(av);
            let vb = wide::f32x8::from(bv);
            acc_a = va.mul_add(va, acc_a);
            acc_b = vb.mul_add(vb, acc_b);
            acc_dot = va.mul_add(vb, acc_dot);
        }
        let mut e_a = acc_a.reduce_add();
        let mut e_b = acc_b.reduce_add();
        let mut dot = acc_dot.reduce_add();
        for (&a, &b) in a_tail.iter().zip(b_tail) {
            e_a = a.fast_mul_add(a, e_a);
            e_b = b.fast_mul_add(b, e_b);
            dot = a.fast_mul_add(b, dot);
        }
        let min_energy = 1.0e-7 * (count as f32);
        if e_a <= min_energy || e_b <= min_energy {
            return false;
        }
        if e_a.min(e_b) < 0.08 * e_a.max(e_b) {
            return false;
        }
        let denom = (e_a * e_b).fast_sqrt();
        denom > 0.0 && (dot / denom) >= 0.50
    }

    /// Computes the tau search range, optionally narrowing around a previous detection.
    fn compute_tau_range(
        sample_rate: f32,
        n: usize,
        previous_tau: Option<NonZeroUsize>,
    ) -> (usize, usize) {
        const BASE_MIN_FREQ_HZ: f32 = 52.0;
        const BASE_MAX_FREQ_HZ: f32 = 950.0;
        let full_min_tau = ((sample_rate / BASE_MAX_FREQ_HZ) as usize).max(1);
        let full_max_tau = ((sample_rate / BASE_MIN_FREQ_HZ) as usize).min(n);

        if let Some(prev) = previous_tau {
            let prev_val = prev.get();
            let narrow_min =
                ((prev_val as f32 * (1.0 - TAU_SEARCH_MARGIN)) as usize).max(full_min_tau);
            let narrow_max =
                ((prev_val as f32 * (1.0 + TAU_SEARCH_MARGIN)) as usize).min(full_max_tau);
            (narrow_min, narrow_max)
        } else {
            (full_min_tau, full_max_tau)
        }
    }

    /// Computes RMS of `signal` using 2-way `wide::f32x8` FMA accumulation.
    #[inline]
    #[must_use]
    pub(super) fn slice_rms(signal: &[f32]) -> f32 {
        if signal.is_empty() {
            return 0.0;
        }
        let (chunks, rem) = signal.as_chunks::<16>();
        let mut acc0 = wide::f32x8::ZERO;
        let mut acc1 = wide::f32x8::ZERO;
        for c in chunks {
            let (v, _) = c.as_chunks::<8>();
            let v0 = wide::f32x8::from(v[0]);
            let v1 = wide::f32x8::from(v[1]);
            acc0 = v0.mul_add(v0, acc0);
            acc1 = v1.mul_add(v1, acc1);
        }
        let mut sum = (acc0 + acc1).reduce_add();
        for &x in rem {
            sum = x.fast_mul_add(x, sum);
        }
        (sum / (signal.len() as f32)).fast_sqrt()
    }

    /// Prepares exact zero-padded Wiener-Khinchin real-FFT autocorrelation in `scratch` when
    /// `n + full_max_tau` fits in a supported power-of-two RFFT (`1024..=8192`, `0` RT allocs).
    fn try_prepare_yin_fft(
        signal: &[f32],
        scratch: &mut YinFftScratch,
        full_max_tau: usize,
    ) -> Option<usize> {
        let n = signal.len();
        if full_max_tau < MIN_FFT_YIN_MAX_TAU || n < 32 {
            return None;
        }
        let min_fft = n.checked_add(full_max_tau)?.checked_next_power_of_two()?;
        let fft_len = min_fft.max(1024);
        if fft_len > MAX_YIN_FFT_LEN {
            return None;
        }

        #[cfg(feature = "std")]
        let in_rt = crate::safety::is_in_real_time_context();
        #[cfg(not(feature = "std"))]
        let in_rt = false;

        if scratch.real_buf.len() < fft_len {
            if fft_len <= scratch.real_buf.capacity() || !in_rt {
                scratch.real_buf.resize(fft_len, 0.0);
            } else {
                return None;
            }
        }
        if scratch.power_buf.len() < fft_len {
            if fft_len <= scratch.power_buf.capacity() || !in_rt {
                scratch.power_buf.resize(fft_len, 0.0);
            } else {
                return None;
            }
        }
        if scratch.prefix_sq.len() <= n {
            let needed_prefix = n + 1;
            if needed_prefix <= scratch.prefix_sq.capacity() || !in_rt {
                scratch.prefix_sq.resize(needed_prefix, 0.0);
            } else {
                return None;
            }
        }

        let mut mean_acc = 0.0_f64;
        for &raw_s in signal {
            if !raw_s.is_finite() {
                return None;
            }
            mean_acc += f64::from(raw_s);
        }
        let mean = (mean_acc / (n as f64)) as f32;

        let rbuf = &mut scratch.real_buf[..fft_len];
        scratch.prefix_sq[0] = 0.0;
        let mut sq_acc = 0.0_f64;
        for (idx, &raw_s) in signal.iter().enumerate() {
            let clean = raw_s - mean;
            rbuf[idx] = clean;
            let sf = f64::from(clean);
            sq_acc += sf * sf;
            scratch.prefix_sq[idx + 1] = sq_acc;
        }
        if sq_acc <= 1.0e-12 * (n as f64) {
            rbuf.fill(0.0);
            scratch.power_buf[..fft_len].fill(0.0);
            scratch.prefix_sq[..=n].fill(0.0);
            return Some(fft_len);
        }
        rbuf[n..].fill(0.0);

        let half = fft_len / 2;
        let bins = Self::dispatch_real_fft(fft_len, rbuf)?;
        let pbuf = &mut scratch.power_buf[..fft_len];
        pbuf[0] = bins[0].re * bins[0].re;
        pbuf[half] = bins[0].im * bins[0].im;
        for k in 1..half {
            let p = bins[k].re.fast_mul_add(bins[k].re, bins[k].im * bins[k].im);
            pbuf[k] = p;
            pbuf[fft_len - k] = p;
        }

        // Because `P[k] = |X[k]|^2` is real and even (`P[M - k] == P[k]`), `rfft(P)[tau].re == M * R[tau]`
        // for `0 <= tau < M / 2` (and `rfft(P)[0].im == M * R[M / 2]`).
        let corr_bins = Self::dispatch_real_fft(fft_len, pbuf)?;
        debug_assert_eq!(corr_bins.len(), half);
        Some(fft_len)
    }

    #[inline]
    fn dispatch_real_fft(fft_len: usize, buf: &mut [f32]) -> Option<&mut [microfft::Complex32]> {
        match fft_len {
            1024 => Some(&mut rfft_1024(buf.first_chunk_mut::<1024>()?)[..]),
            2048 => Some(&mut rfft_2048(buf.first_chunk_mut::<2048>()?)[..]),
            4096 => Some(&mut rfft_4096(buf.first_chunk_mut::<4096>()?)[..]),
            8192 => Some(&mut rfft_8192(buf.first_chunk_mut::<8192>()?)[..]),
            _ => None,
        }
    }

    /// Evaluates YIN Steps 1–2 in `O(end_tau - start_tau)` scalar operations from prepared RFFT autocorrelation,
    /// caching cumulative `running_sum` in `scratch.real_buf[tau]` for exact 3-point parabolic refinement.
    fn normalize_yin_from_fft(
        n: usize,
        fft_len: usize,
        scratch: &mut YinFftScratch,
        yin_buffer: &mut [f32],
        start_tau: usize,
        end_tau: usize,
        running_sum: &mut f32,
    ) {
        let half = fft_len / 2;
        let limit = end_tau.min(yin_buffer.len()).min(n).min(half + 1);
        let inv_m = 1.0_f64 / (fft_len as f64);
        let total_sq = scratch.prefix_sq[n];
        for (tau, slot) in yin_buffer
            .iter_mut()
            .enumerate()
            .take(limit)
            .skip(start_tau)
        {
            let count = n - tau;
            let raw_corr = if tau == half {
                scratch.power_buf[1]
            } else {
                scratch.power_buf[2 * tau]
            };
            let r_tau = f64::from(raw_corr) * inv_m;
            let sum_sq = (scratch.prefix_sq[count] + (total_sq - scratch.prefix_sq[tau])
                - 2.0 * r_tau)
                .max(0.0);
            let d = (sum_sq / (count as f64)) as f32;
            *running_sum += d;
            scratch.real_buf[tau] = *running_sum;
            *slot = if *running_sum > 0.0 {
                d * (tau as f32) / *running_sum
            } else {
                1.0
            };
        }
    }

    /// Refines `(best_tau - 1, best_tau, best_tau + 1)` with exact SIMD `yin_diff_at_tau` (`3` lags total)
    /// so parabolic sub-sample interpolation matches time-domain `f32` precision to `< 0.01` cents.
    fn refine_yin_triplet_exact(
        signal: &[f32],
        yin_buffer: &mut [f32],
        scratch: &YinFftScratch,
        best_tau: usize,
        max_tau: usize,
    ) {
        let lo = best_tau.saturating_sub(1).max(1);
        let hi = (best_tau + 1)
            .min(max_tau.saturating_sub(1))
            .min(scratch.real_buf.len().saturating_sub(1));
        for (tau, (yin_slot, &cum_sum)) in yin_buffer
            .iter_mut()
            .zip(&scratch.real_buf)
            .enumerate()
            .take(hi + 1)
            .skip(lo)
        {
            if cum_sum > 0.0 {
                let exact_d = Self::yin_diff_at_tau(signal, tau);
                *yin_slot = exact_d * (tau as f32) / cum_sum;
            }
        }
    }

    /// Computes the mean squared difference at lag `tau` using 4-way unrolled `wide::f32x8` SIMD.
    #[inline(always)]
    #[must_use]
    pub(super) fn yin_diff_at_tau(signal: &[f32], tau: usize) -> f32 {
        let n = signal.len();
        if tau >= n {
            return 0.0;
        }
        let count = n - tau;
        let a_slice = &signal[..count];
        let b_slice = &signal[tau..tau + count];
        let (a_chunks, a_rem) = a_slice.as_chunks::<32>();
        let (b_chunks, b_rem) = b_slice.as_chunks::<32>();

        let mut acc0 = wide::f32x8::ZERO;
        let mut acc1 = wide::f32x8::ZERO;
        let mut acc2 = wide::f32x8::ZERO;
        let mut acc3 = wide::f32x8::ZERO;

        for (ac, bc) in a_chunks.iter().zip(b_chunks) {
            let (a8, _) = ac.as_chunks::<8>();
            let (b8, _) = bc.as_chunks::<8>();
            let d0 = wide::f32x8::from(a8[0]) - wide::f32x8::from(b8[0]);
            let d1 = wide::f32x8::from(a8[1]) - wide::f32x8::from(b8[1]);
            let d2 = wide::f32x8::from(a8[2]) - wide::f32x8::from(b8[2]);
            let d3 = wide::f32x8::from(a8[3]) - wide::f32x8::from(b8[3]);
            acc0 = d0.mul_add(d0, acc0);
            acc1 = d1.mul_add(d1, acc1);
            acc2 = d2.mul_add(d2, acc2);
            acc3 = d3.mul_add(d3, acc3);
        }

        let (ar8, ar_tail) = a_rem.as_chunks::<8>();
        let (br8, br_tail) = b_rem.as_chunks::<8>();
        for (&av, &bv) in ar8.iter().zip(br8) {
            let d = wide::f32x8::from(av) - wide::f32x8::from(bv);
            acc0 = d.mul_add(d, acc0);
        }

        let mut sum = ((acc0 + acc1) + (acc2 + acc3)).reduce_add();
        for (&x, &y) in ar_tail.iter().zip(br_tail) {
            let delta = x - y;
            sum += delta * delta;
        }
        sum / (count as f32)
    }

    /// Fused YIN Steps 1–2 over `start_tau..end_tau`, dispatching the zero-alloc hardware-SIMD
    /// [`crate::pitch_detection::compute_yin_difference_into`] kernel and incrementally updating
    /// `running_sum` so narrow-search misses continue from `max_tau` without recomputing `1..max_tau`.
    fn compute_and_normalize_yin_range(
        signal: &[f32],
        window_len: usize,
        yin_buffer: &mut [f32],
        start_tau: usize,
        end_tau: usize,
        running_sum: &mut f32,
    ) {
        let limit = end_tau.min(yin_buffer.len()).min(signal.len());
        if limit <= 1 || start_tau >= limit {
            if let Some(first) = yin_buffer.first_mut() {
                *first = 1.0;
            }
            return;
        }
        let last_tau = limit - 1;
        if start_tau <= 1 {
            crate::pitch_detection::compute_yin_difference_into(
                signal,
                window_len,
                last_tau,
                &mut yin_buffer[..limit],
            );
            yin_buffer[0] = 1.0;
        } else {
            crate::pitch_detection::compute_yin_difference_range_into(
                signal,
                window_len,
                start_tau,
                last_tau,
                &mut yin_buffer[..limit],
            );
        }
        for (tau, slot) in yin_buffer
            .iter_mut()
            .enumerate()
            .take(limit)
            .skip(start_tau.max(1))
        {
            let d = *slot;
            *running_sum += d;
            *slot = if running_sum.is_finite() && *running_sum > 0.0 {
                d / (*running_sum / (tau as f32))
            } else {
                1.0
            };
        }
    }

    /// Scans only `[full_min..narrow_min]` and `[narrow_max - 1..full_max)` when `[narrow_min..narrow_max)`
    /// already missed both the absolute threshold (`0.16`) and voiced floor (`0.36`).
    fn find_yin_candidates_excluding_narrow(
        yin_buffer: &[f32],
        full_min: usize,
        narrow_min: usize,
        narrow_max: usize,
        full_max: usize,
    ) -> usize {
        const THRESHOLD: f32 = 0.16;
        const MAX_VOICED_APERIODICITY: f32 = 0.36;
        let low_end = (narrow_min + 1).min(full_max);
        let high_start = narrow_max.saturating_sub(1).max(low_end);
        let ranges = [(full_min, low_end), (high_start, full_max)];

        let mut candidates = [(0usize, 0.0f32); MAX_PITCH_CANDIDATES];
        let mut candidate_count = 0;

        for (r_start, r_end) in ranges {
            if r_start >= r_end {
                continue;
            }
            for tau in r_start..r_end {
                if yin_buffer[tau] < THRESHOLD {
                    let is_local_min = !(tau > 0 && yin_buffer[tau - 1] < yin_buffer[tau]
                        || tau + 1 < full_max && yin_buffer[tau + 1] < yin_buffer[tau]);
                    if is_local_min && candidate_count < MAX_PITCH_CANDIDATES {
                        candidates[candidate_count] = (tau, yin_buffer[tau]);
                        candidate_count += 1;
                    }
                }
            }
        }

        if candidate_count > 0 {
            let (first_tau, first_val) = candidates[0];
            if first_val > 0.02 {
                for &(cand_tau, cand_val) in &candidates[1..candidate_count] {
                    let ratio = cand_tau as f32 / (first_tau.max(1) as f32);
                    if (1.92..=2.08).contains(&ratio) && cand_val < first_val * 0.75 {
                        return cand_tau;
                    }
                }
            }
            return first_tau;
        }

        let mut best_tau = 0;
        let mut min_val = f32::MAX;
        for (r_start, r_end) in ranges {
            if r_start >= r_end {
                continue;
            }
            for (tau, &val) in yin_buffer.iter().enumerate().take(r_end).skip(r_start) {
                if val < min_val {
                    min_val = val;
                    best_tau = tau;
                }
            }
        }
        if min_val < MAX_VOICED_APERIODICITY {
            best_tau
        } else {
            0
        }
    }

    /// Steps 3–4: Find the fundamental period candidate using YIN's first-local-minimum
    /// absolute threshold rule (`THRESHOLD = 0.16`) plus a sub-octave fundamental check
    /// so strong 2nd-harmonic vowel formants (`F1 ≈ 2 * f0`) never trigger octave-high errors.
    fn find_yin_candidates(yin_buffer: &[f32], min_tau: usize, max_tau: usize) -> usize {
        const THRESHOLD: f32 = 0.16;
        const MAX_VOICED_APERIODICITY: f32 = 0.36;
        let mut candidates = [(0usize, 0.0f32); MAX_PITCH_CANDIDATES];
        let mut candidate_count = 0;

        for tau in min_tau..max_tau {
            if yin_buffer[tau] < THRESHOLD {
                let is_local_min = !(tau > 0 && yin_buffer[tau - 1] < yin_buffer[tau]
                    || tau + 1 < max_tau && yin_buffer[tau + 1] < yin_buffer[tau]);

                if is_local_min && candidate_count < MAX_PITCH_CANDIDATES {
                    candidates[candidate_count] = (tau, yin_buffer[tau]);
                    candidate_count += 1;
                }
            }
        }

        if candidate_count > 0 {
            // YIN Step 4: pick the FIRST local minimum (smallest tau = highest fundamental),
            // UNLESS `first_tau` is only a partial 2nd-harmonic dip (`first_val > 0.02`) and a
            // candidate near `2 * tau` has a substantially deeper true-fundamental dip.
            let (first_tau, first_val) = candidates[0];
            if first_val > 0.02 {
                for &(cand_tau, cand_val) in &candidates[1..candidate_count] {
                    let ratio = cand_tau as f32 / (first_tau.max(1) as f32);
                    if (1.92..=2.08).contains(&ratio) && cand_val < first_val * 0.75 {
                        return cand_tau;
                    }
                }
            }
            return first_tau;
        }

        // Fallback: find the absolute minimum only if the signal is genuinely voiced (`< 0.36`).
        let mut best_tau = 0;
        let mut min_val = f32::MAX;
        for (tau, &val) in yin_buffer.iter().enumerate().take(max_tau).skip(min_tau) {
            if val < min_val {
                min_val = val;
                best_tau = tau;
            }
        }
        if min_val < MAX_VOICED_APERIODICITY {
            best_tau
        } else {
            0
        }
    }

    /// Energy-compensated 2-band spectral tilt filter for formant preservation during pitch shifts.
    ///
    /// Splits the signal around ~950 Hz (`low_lp` chest/vowel-height $`F_1`$ band vs `high_hp`
    /// $`F_2/F_3`$ articulation band) and applies reciprocal gain compensation so upward shifts
    /// retain chest warmth without "chipmunk" thinness and downward shifts retain $`F_2/F_3`$
    /// vowel intelligibility without hollowing out the fundamental.
    #[inline]
    pub(super) fn apply_formant_tilt(
        sample: f32,
        filter_state: &mut f32,
        shift_semitones: f32,
        formant_shift: f32,
        preserve: bool,
        sample_rate: f32,
    ) -> f32 {
        const FORMANT_SPLIT_HZ: f32 = 950.0;
        const FORMANT_DENORMAL_FLOOR: f32 = 1.0e-30;
        let clean = if sample.is_finite() { sample } else { 0.0 };
        if !filter_state.is_finite() || filter_state.abs() < FORMANT_DENORMAL_FLOOR {
            *filter_state = 0.0;
        }
        if !preserve && formant_shift.abs() < 1e-4 {
            return clean;
        }
        let effective_shift =
            (if preserve { shift_semitones } else { 0.0 } - formant_shift).clamp(-12.0, 12.0);
        if effective_shift.abs() < 1e-4 {
            return clean;
        }
        let alpha_lp = (1.0
            - libm::expf(-core::f32::consts::TAU * FORMANT_SPLIT_HZ / sample_rate.max(8_000.0)))
        .clamp(0.01, 0.75);
        let next_state = *filter_state + alpha_lp * (clean - *filter_state);
        *filter_state = if next_state.is_finite() && next_state.abs() >= FORMANT_DENORMAL_FLOOR {
            next_state
        } else {
            0.0
        };
        let low_band = *filter_state;
        let high_band = clean - low_band;

        let norm = (effective_shift / 12.0).clamp(-1.0, 1.0);
        let low_gain = (1.0 + 0.34 * norm).clamp(0.70, 1.38);
        let high_gain = (1.0 - 0.26 * norm).clamp(0.72, 1.34);
        low_band * low_gain + high_band * high_gain
    }

    /// Parabolic interpolation around the best tau for sub-sample accuracy.
    fn interpolate_yin_pitch(yin_buffer: &[f32], best_tau: usize, max_tau: usize) -> f32 {
        let s0 = if best_tau > 0 {
            yin_buffer[best_tau - 1]
        } else {
            yin_buffer[best_tau]
        };
        let s1 = yin_buffer[best_tau];
        let s2 = if best_tau + 1 < max_tau {
            yin_buffer[best_tau + 1]
        } else {
            yin_buffer[best_tau]
        };

        let denom = s0 + s2 - 2.0 * s1;
        let mut better_tau = best_tau as f32;
        if denom.abs() > 1.0e-6 {
            better_tau += ((s0 - s2) / (2.0 * denom)).clamp(-0.5, 0.5);
        }
        better_tau
    }

    /// Find nearest note frequency in standard 12-TET.
    #[must_use]
    pub fn nearest_note_freq(freq: f32) -> f32 {
        Self::quantize_freq_to_scale(freq, 0, 0)
    }

    /// Quantize a continuous MIDI note number to the nearest scale degree in `(root, scale)`.
    #[must_use]
    pub fn quantize_midi_to_scale(midi_note: f32, root: u8, scale_idx: u8) -> f32 {
        const MIN_SAFE_MIDI: f32 = -128.0;
        const MAX_SAFE_MIDI: f32 = 255.0;
        if !midi_note.is_finite() {
            return 0.0;
        }
        let safe_midi = midi_note.clamp(MIN_SAFE_MIDI, MAX_SAFE_MIDI);
        let intervals = SCALE_INTERVALS
            .get(scale_idx as usize)
            .copied()
            .unwrap_or(SCALE_INTERVALS[0]);
        if intervals.len() >= 12 {
            return MissingFloatExt::round(safe_midi);
        }
        let root_semi = f32::from(root % 12);
        let rel = safe_midi - root_semi;
        let base_octave = MissingFloatExt::floor(rel / 12.0);
        let mut best_midi = MissingFloatExt::round(safe_midi);
        let mut best_dist = f32::MAX;

        for oct_offset in -1..=1 {
            let oct = base_octave + oct_offset as f32;
            for &deg in intervals {
                let candidate = root_semi + oct * 12.0 + f32::from(deg);
                let dist = (candidate - safe_midi).abs();
                if dist < best_dist {
                    best_dist = dist;
                    best_midi = candidate;
                }
            }
        }
        best_midi
    }

    /// Quantize a frequency (Hz) to the nearest scale degree in `(root, scale)`.
    #[must_use]
    pub fn quantize_freq_to_scale(freq: f32, root: u8, scale_idx: u8) -> f32 {
        if !freq.is_finite() || freq <= 0.0 {
            return 0.0;
        }
        let ratio = freq / crate::constants::DEFAULT_REFERENCE_FREQUENCY;
        if !ratio.is_finite() || ratio <= 0.0 {
            return 0.0;
        }
        let midi_note = crate::constants::SEMITONES_PER_OCTAVE * ratio.fast_log2()
            + crate::constants::A4_MIDI_NOTE;
        if !midi_note.is_finite() {
            return 0.0;
        }
        let nearest_midi = Self::quantize_midi_to_scale(midi_note, root, scale_idx);
        let snapped_hz = crate::theory::midi_to_freq(f64::from(nearest_midi)) as f32;
        if snapped_hz.is_finite() && snapped_hz > 0.0 {
            snapped_hz
        } else {
            0.0
        }
    }

    /// Resolves the target frequency (Hz) for the lead voice given the current mode and MIDI state.
    #[must_use]
    pub(super) fn resolve_target_pitch_hz(&self, detected_hz: f32) -> f32 {
        let transpose_ratio = if self.state.pitch_shift.abs() > 1e-4 {
            semitone_ratio(self.state.pitch_shift)
        } else {
            1.0
        };

        if self.state.mode == PITCH_LOCK_MODE_MELODY {
            let target_note_ch = self
                .active_notes
                .iter()
                .rev()
                .flatten()
                .next()
                .map(|&(n, ch, _)| (n, ch))
                .or(self.last_midi_note);

            if self.state.reference_pitch < 0.0 {
                let bend = target_note_ch.map_or(0.0, |(_, ch)| {
                    self.channel_bend_semitones[(ch as usize) & 0x0F]
                });
                let total_semitones = bend + self.state.pitch_shift;
                return if detected_hz > 0.0 {
                    if total_semitones.abs() > 1e-4 {
                        detected_hz * semitone_ratio(total_semitones)
                    } else {
                        detected_hz
                    }
                } else {
                    0.0
                };
            }

            if let Some((note, ch)) = target_note_ch {
                let bend = self.channel_bend_semitones[(ch as usize) & 0x0F];
                let midi_f = f32::from(note) + bend + self.state.pitch_shift;
                return crate::theory::midi_to_freq(f64::from(midi_f)) as f32;
            }
            if detected_hz > 0.0 {
                Self::quantize_freq_to_scale(detected_hz, self.state.root, self.state.scale)
                    * transpose_ratio
            } else {
                0.0
            }
        } else {
            if detected_hz <= 0.0 {
                return 0.0;
            }
            if self.state.mode == PITCH_LOCK_MODE_SCALE && self.active_note_count() > 0 {
                let detected_midi = crate::constants::SEMITONES_PER_OCTAVE
                    * (detected_hz / crate::constants::DEFAULT_REFERENCE_FREQUENCY).fast_log2()
                    + crate::constants::A4_MIDI_NOTE;
                let base_oct = MissingFloatExt::floor(detected_midi / 12.0);
                let mut best_midi = detected_midi;
                let mut best_dist = f32::MAX;
                for slot in self.active_notes.iter().flatten() {
                    let pc = f32::from(slot.0 % 12);
                    for oct_off in -1..=1 {
                        let cand = (base_oct + oct_off as f32) * 12.0 + pc;
                        let d = (cand - detected_midi).abs();
                        if d < best_dist {
                            best_dist = d;
                            best_midi = cand;
                        }
                    }
                }
                return crate::theory::midi_to_freq(f64::from(best_midi + self.state.pitch_shift))
                    as f32;
            }

            Self::quantize_freq_to_scale(detected_hz, self.state.root, self.state.scale)
                * transpose_ratio
        }
    }

    /// Collects up to `MAX_HARMONY_VOICES` target MIDI notes for `Chord` (`#chord`) mode.
    #[must_use]
    pub(super) fn collect_chord_target_midis(
        &self,
        detected_hz: f32,
    ) -> ([f32; MAX_HARMONY_VOICES], usize) {
        let mut out = [0.0f32; MAX_HARMONY_VOICES];
        let mut count = 0usize;
        let ref_midi_opt = if self.state.reference_pitch > 20.0 {
            Some(
                crate::constants::SEMITONES_PER_OCTAVE
                    * (self.state.reference_pitch / crate::constants::DEFAULT_REFERENCE_FREQUENCY)
                        .fast_log2()
                    + crate::constants::A4_MIDI_NOTE,
            )
        } else {
            None
        };

        for slot in self.active_notes.iter().flatten() {
            if count < MAX_HARMONY_VOICES {
                let (note, ch, _vel) = *slot;
                let bend = self.channel_bend_semitones[(ch as usize) & 0x0F];
                let mut m = f32::from(note) + bend + self.state.pitch_shift;
                if let Some(ref_m) = ref_midi_opt {
                    for _ in 0..8 {
                        if m - ref_m > 7.5 {
                            m -= 12.0;
                        } else if ref_m - m > 7.5 {
                            m += 12.0;
                        } else {
                            break;
                        }
                    }
                }
                out[count] = m;
                count += 1;
            }
        }

        if count > 0 {
            out[..count].sort_unstable_by(f32::total_cmp);
            return (out, count);
        }

        if detected_hz <= 0.0 {
            return (out, 0);
        }

        let detected_midi = crate::constants::SEMITONES_PER_OCTAVE
            * (detected_hz / crate::constants::DEFAULT_REFERENCE_FREQUENCY).fast_log2()
            + crate::constants::A4_MIDI_NOTE;
        let root_midi =
            Self::quantize_midi_to_scale(detected_midi, self.state.root, self.state.scale)
                + self.state.pitch_shift;

        let intervals = SCALE_INTERVALS
            .get(self.state.scale as usize)
            .copied()
            .unwrap_or(SCALE_INTERVALS[0]);

        if intervals.len() == 7 {
            let root_semi = i32::from(self.state.root % 12);
            let note_semi = (MissingFloatExt::round(root_midi - self.state.pitch_shift) as i32
                - root_semi)
                .rem_euclid(12) as u8;
            let Some(deg_idx) = intervals.iter().position(|&d| d == note_semi) else {
                out[0] = root_midi;
                out[1] = root_midi + 4.0;
                out[2] = root_midi + 7.0;
                return (out, 3);
            };
            let third_deg = deg_idx + 2;
            let fifth_deg = deg_idx + 4;
            let third_semi = f32::from(intervals[third_deg % 7]) + 12.0 * ((third_deg / 7) as f32)
                - f32::from(intervals[deg_idx]);
            let fifth_semi = f32::from(intervals[fifth_deg % 7]) + 12.0 * ((fifth_deg / 7) as f32)
                - f32::from(intervals[deg_idx]);
            out[0] = root_midi;
            out[1] = root_midi + third_semi;
            out[2] = root_midi + fifth_semi;
        } else if intervals.len() >= 3 && intervals.len() < 12 {
            let len = intervals.len();
            let root_semi = i32::from(self.state.root % 12);
            let note_semi = (MissingFloatExt::round(root_midi - self.state.pitch_shift) as i32
                - root_semi)
                .rem_euclid(12) as u8;
            let Some(deg_idx) = intervals.iter().position(|&d| d == note_semi) else {
                out[0] = root_midi;
                out[1] = root_midi + 4.0;
                out[2] = root_midi + 7.0;
                return (out, 3);
            };
            let mut best_third = 4.0_f32;
            let mut best_third_err = f32::MAX;
            let mut best_fifth = 7.0_f32;
            let mut best_fifth_err = f32::MAX;
            for step in 1..len {
                let idx = deg_idx + step;
                let semi = f32::from(intervals[idx % len]) + 12.0 * ((idx / len) as f32)
                    - f32::from(intervals[deg_idx]);
                let e3 = (semi - 3.5).abs();
                if (2.0..=5.5).contains(&semi) && e3 < best_third_err {
                    best_third_err = e3;
                    best_third = semi;
                }
                let e5 = (semi - 7.0).abs();
                if (6.0..=9.5).contains(&semi) && e5 < best_fifth_err {
                    best_fifth_err = e5;
                    best_fifth = semi;
                }
            }
            out[0] = root_midi;
            out[1] = root_midi + best_third;
            out[2] = root_midi + best_fifth;
        } else {
            out[0] = root_midi;
            out[1] = root_midi + 4.0;
            out[2] = root_midi + 7.0;
        }
        (out, 3)
    }
}
