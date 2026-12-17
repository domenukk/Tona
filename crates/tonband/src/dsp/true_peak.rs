//! True-peak (inter-sample peak) estimation, shared by the master-bus maximizer and the
//! offline loudness meters so the limiter targets exactly what the meters report.
//!
//! The estimator follows ITU-R BS.1770-4 Annex 2: 4× oversampling with a windowed-sinc
//! polyphase interpolator. The kernel is longer than the 12-tap-per-phase reference so the
//! interpolation stays flat up to ~0.45·fs; short kernels (or cubic interpolation) droop at
//! high frequencies and under-read the peaks of bright material such as hats and cymbals.

use crate::dsp::sinc_interp::{const_bessel_i0, const_sinc, const_sqrt};

/// Oversampling factor of the true-peak estimate (BS.1770-4 requires at least 4×).
pub const TRUE_PEAK_OVERSAMPLING: usize = 4;
/// Taps per interpolation phase.
pub const TRUE_PEAK_TAPS: usize = 32;
/// Samples between pushing a sample and the interpolated points around it being evaluated.
pub const TRUE_PEAK_LATENCY_SAMPLES: usize = TRUE_PEAK_TAPS / 2;
/// Kaiser window shape (≈ 80 dB stop-band rejection).
const TRUE_PEAK_KAISER_BETA: f64 = 8.0;
/// Fractional phases evaluated between two native samples (phase 0 is the sample itself).
const INTERPOLATED_PHASES: usize = TRUE_PEAK_OVERSAMPLING - 1;
/// Subnormal / denormal flush threshold (`-600 dBFS`) preventing soft-float/microcode traps.
const SUBNORMAL_FLUSH_THRESHOLD: f32 = 1.0e-30;
/// Minimum curvature denominator for 3-point parabolic sub-sample peak refinement.
const PARABOLIC_DENOM_MIN: f32 = 1.0e-6;
/// Half-grid clamp (`[-0.5, 0.5]`) bounding parabolic vertex offset around a 4x sample.
const PARABOLIC_DELTA_LIMIT: f32 = 0.5;
/// Scale factor (`1 / 4`) in the parabolic vertex amplitude formula `yc + 0.25 * (yl - yr) * delta`.
const PARABOLIC_QUARTER_SCALE: f32 = 0.25;
/// Exact worst-case amplitude amplification (`5 / 4`) of 3-point parabolic extremum refinement.
const PARABOLIC_MAX_GAIN: f64 = 1.25;
/// Relative IEEE-754 rounding headroom on [`PHASE_L1_UPPER_BOUND`] (`+0.05%` = `> 4,000` `f32` ULPs).
const PHASE_L1_SAFETY_FACTOR: f64 = 1.0005;
/// Number of 8-sample max-tracking buckets covering [`TRUE_PEAK_TAPS`] (`32 / 8 = 4`).
const HIST_BUCKET_COUNT: usize = TRUE_PEAK_TAPS / 8;
/// Shift (`log2(8)`) mapping a ring index `0..32` to its 8-sample max-tracking bucket.
const HIST_BUCKET_SHIFT: usize = 3;
/// Samples per max-tracking bucket.
const HIST_BUCKET_LEN: usize = 1 << HIST_BUCKET_SHIFT;

#[inline(always)]
#[must_use]
fn refine_parabolic_peak(yl: f32, yc: f32, yr: f32) -> f32 {
    let base = yc.abs();
    let is_local_extremum =
        (yc > 0.0 && yc >= yl && yc >= yr) || (yc < 0.0 && yc <= yl && yc <= yr);
    if !is_local_extremum {
        return base;
    }
    let denom = 2.0 * (2.0 * yc - yl - yr);
    if denom.abs() <= PARABOLIC_DENOM_MIN {
        return base;
    }
    let num = yl - yr;
    let delta = (num / denom).clamp(-PARABOLIC_DELTA_LIMIT, PARABOLIC_DELTA_LIMIT);
    (yc + PARABOLIC_QUARTER_SCALE * num * delta).abs().max(base)
}

/// Builds the DC-normalised Kaiser-windowed sinc phases at compile time.
///
/// Tap `t` multiplies the sample `TRUE_PEAK_TAPS - 1 - t` pushes ago; phase `p` interpolates
/// the point `(p + 1) / TRUE_PEAK_OVERSAMPLING` of the way from the sample
/// `TRUE_PEAK_LATENCY_SAMPLES` pushes ago towards its successor.
const fn build_phases() -> [[f32; TRUE_PEAK_TAPS]; INTERPOLATED_PHASES] {
    let mut phases = [[0.0_f32; TRUE_PEAK_TAPS]; INTERPOLATED_PHASES];
    let half_width = TRUE_PEAK_LATENCY_SAMPLES as f64;
    let inv_i0_beta = 1.0 / const_bessel_i0(TRUE_PEAK_KAISER_BETA);
    let mut phase_index = 0;
    while phase_index < INTERPOLATED_PHASES {
        let fraction = (phase_index + 1) as f64 / TRUE_PEAK_OVERSAMPLING as f64;
        let mut raw = [0.0_f64; TRUE_PEAK_TAPS];
        let mut sum = 0.0_f64;
        let mut tap = 0;
        while tap < TRUE_PEAK_TAPS {
            let offset = tap as f64 - (half_width - 1.0) - fraction;
            let norm = offset / half_width;
            let arg_sq = 1.0 - norm * norm;
            let window = if arg_sq <= 0.0 {
                0.0
            } else {
                const_bessel_i0(TRUE_PEAK_KAISER_BETA * const_sqrt(arg_sq)) * inv_i0_beta
            };
            raw[tap] = const_sinc(offset) * window;
            sum += raw[tap];
            tap += 1;
        }
        let mut tap = 0;
        while tap < TRUE_PEAK_TAPS {
            phases[phase_index][tap] = (raw[tap] / sum) as f32;
            tap += 1;
        }
        phase_index += 1;
    }
    phases
}

/// Compile-time interpolation phases.
const TRUE_PEAK_PHASES: [[f32; TRUE_PEAK_TAPS]; INTERPOLATED_PHASES] = build_phases();

/// Exact compile-time L1 norm (`max_p sum_k |h[p][k]|`) across all fractional phases.
const fn compute_max_phase_l1_gain() -> f64 {
    let mut max_l1 = 1.0_f64;
    let mut p = 0;
    while p < INTERPOLATED_PHASES {
        let mut l1 = 0.0_f64;
        let mut k = 0;
        while k < TRUE_PEAK_TAPS {
            let v = TRUE_PEAK_PHASES[p][k] as f64;
            l1 += if v < 0.0 { -v } else { v };
            k += 1;
        }
        if l1 > max_l1 {
            max_l1 = l1;
        }
        p += 1;
    }
    max_l1
}

/// Exact L1 gain bound (`max_p ||h_p||_1`) of the 4× Kaiser-sinc polyphase interpolator.
pub const MAX_PHASE_L1_GAIN: f32 = compute_max_phase_l1_gain() as f32;

/// Strict mathematical upper bound on `inter_sample_peak / max_window_abs`, combining
/// [`MAX_PHASE_L1_GAIN`] with `PARABOLIC_MAX_GAIN` (`5/4`) and IEEE-754 rounding margin.
pub const PHASE_L1_UPPER_BOUND: f32 =
    (compute_max_phase_l1_gain() * PARABOLIC_MAX_GAIN * PHASE_L1_SAFETY_FACTOR) as f32;

/// Streaming single-channel 4× true-peak interpolator.
#[derive(Debug, Clone)]
pub struct TruePeakInterpolator {
    /// Mirrored ring buffer: every sample is stored twice so the newest `TRUE_PEAK_TAPS`
    /// samples are always one contiguous slice.
    history: [f32; 2 * TRUE_PEAK_TAPS],
    /// Maximum `|sample|` inside each 8-sample sub-slice of `history[0..TRUE_PEAK_TAPS]`.
    bucket_max: [f32; HIST_BUCKET_COUNT],
    /// Slot the next sample is written to.
    write_index: usize,
    /// Consecutive zero samples written (capped at `TRUE_PEAK_TAPS as u8`).
    silent_run: u8,
}

impl Default for TruePeakInterpolator {
    fn default() -> Self {
        Self::new()
    }
}

impl TruePeakInterpolator {
    /// Creates an interpolator with silent history.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            history: [0.0; 2 * TRUE_PEAK_TAPS],
            bucket_max: [0.0; HIST_BUCKET_COUNT],
            write_index: 0,
            silent_run: TRUE_PEAK_TAPS as u8,
        }
    }

    /// Clears the history.
    pub const fn reset(&mut self) {
        *self = Self::new();
    }

    /// Returns `true` when all [`TRUE_PEAK_TAPS`] history slots hold exact `0.0`.
    #[inline(always)]
    #[must_use]
    pub const fn is_silent(&self) -> bool {
        self.silent_run >= TRUE_PEAK_TAPS as u8
    }

    /// Pushes one sample and returns the largest magnitude among the pushed sample and the
    /// interpolated points following the sample [`TRUE_PEAK_LATENCY_SAMPLES`] pushes ago.
    #[inline(always)]
    pub fn push(&mut self, sample: f32) -> f32 {
        self.push_with_threshold(sample, 0.0)
    }

    /// Pushes one sample, skipping the 3 polyphase FIR dot products whenever the mathematical
    /// L1 upper bound `max_window_abs * PHASE_L1_UPPER_BOUND <= current_peak` proves no
    /// inter-sample peak can exceed `current_peak`.
    #[inline(always)]
    pub fn push_with_threshold(&mut self, sample: f32, current_peak: f32) -> f32 {
        let sample = if sample.is_finite() && sample.abs() >= SUBNORMAL_FLUSH_THRESHOLD {
            sample
        } else {
            0.0
        };
        if sample == 0.0 && self.is_silent() {
            return 0.0;
        }
        let new_abs = sample.abs();
        let idx = self.write_index;
        let old_abs = self.history[idx].abs();
        self.history[idx] = sample;
        self.history[idx + TRUE_PEAK_TAPS] = sample;

        let bucket = idx >> HIST_BUCKET_SHIFT;
        if new_abs >= self.bucket_max[bucket] {
            self.bucket_max[bucket] = new_abs;
        } else if old_abs >= self.bucket_max[bucket] {
            let base = bucket << HIST_BUCKET_SHIFT;
            let mut m = 0.0_f32;
            for &v in &self.history[base..base + HIST_BUCKET_LEN] {
                m = m.max(v.abs());
            }
            self.bucket_max[bucket] = m;
        }

        if sample == 0.0 {
            self.silent_run = self.silent_run.saturating_add(1).min(TRUE_PEAK_TAPS as u8);
            if self.is_silent() {
                self.bucket_max = [0.0; HIST_BUCKET_COUNT];
            }
        } else {
            self.silent_run = 0;
        }

        self.write_index = (idx + 1) & (TRUE_PEAK_TAPS - 1);

        let max_hist_abs = self.bucket_max[0]
            .max(self.bucket_max[1])
            .max(self.bucket_max[2])
            .max(self.bucket_max[3]);
        if current_peak > 0.0 && max_hist_abs * PHASE_L1_UPPER_BOUND <= current_peak {
            return new_abs;
        }

        let window = &self.history[self.write_index..self.write_index + TRUE_PEAK_TAPS];
        let (p0, p1, p2) = {
            #[cfg(feature = "simd")]
            {
                use wide::f32x8;
                let (w_chunks, _) = window.as_chunks::<8>();
                let (p0_chunks, _) = TRUE_PEAK_PHASES[0].as_chunks::<8>();
                let (p1_chunks, _) = TRUE_PEAK_PHASES[1].as_chunks::<8>();
                let (p2_chunks, _) = TRUE_PEAK_PHASES[2].as_chunks::<8>();
                let w0 = f32x8::from_array(w_chunks[0]);
                let w1 = f32x8::from_array(w_chunks[1]);
                let w2 = f32x8::from_array(w_chunks[2]);
                let w3 = f32x8::from_array(w_chunks[3]);
                let acc0 = w0 * f32x8::from_array(p0_chunks[0])
                    + w1 * f32x8::from_array(p0_chunks[1])
                    + w2 * f32x8::from_array(p0_chunks[2])
                    + w3 * f32x8::from_array(p0_chunks[3]);
                let acc1 = w0 * f32x8::from_array(p1_chunks[0])
                    + w1 * f32x8::from_array(p1_chunks[1])
                    + w2 * f32x8::from_array(p1_chunks[2])
                    + w3 * f32x8::from_array(p1_chunks[3]);
                let acc2 = w0 * f32x8::from_array(p2_chunks[0])
                    + w1 * f32x8::from_array(p2_chunks[1])
                    + w2 * f32x8::from_array(p2_chunks[2])
                    + w3 * f32x8::from_array(p2_chunks[3]);
                (acc0.reduce_add(), acc1.reduce_add(), acc2.reduce_add())
            }
            #[cfg(not(feature = "simd"))]
            {
                use crate::fast_math::FastMathExt;
                let mut sum0 = 0.0_f32;
                let mut sum1 = 0.0_f32;
                let mut sum2 = 0.0_f32;
                let h0 = &TRUE_PEAK_PHASES[0];
                let h1 = &TRUE_PEAK_PHASES[1];
                let h2 = &TRUE_PEAK_PHASES[2];
                for k in 0..TRUE_PEAK_LATENCY_SAMPLES {
                    let mirror = TRUE_PEAK_TAPS - 1 - k;
                    let wl = window[k];
                    let wr = window[mirror];
                    sum0 = wl.fast_mul_add(h0[k], wr.fast_mul_add(h0[mirror], sum0));
                    sum1 = (wl + wr).fast_mul_add(h1[k], sum1);
                    sum2 = wl.fast_mul_add(h2[k], wr.fast_mul_add(h2[mirror], sum2));
                }
                (sum0, sum1, sum2)
            }
        };
        let y0 = window[TRUE_PEAK_LATENCY_SAMPLES - 1];
        let y4 = window[TRUE_PEAK_LATENCY_SAMPLES];
        let phase_max = p0.abs().max(p1.abs()).max(p2.abs());
        let grid_max = y0.abs().max(y4.abs());
        let inter_sample_peak = if phase_max > grid_max {
            refine_parabolic_peak(y0, p0, p1)
                .max(refine_parabolic_peak(p0, p1, p2))
                .max(refine_parabolic_peak(p1, p2, y4))
        } else {
            phase_max
        };
        let detected = new_abs.max(inter_sample_peak);
        debug_assert!(
            detected <= max_hist_abs * PHASE_L1_UPPER_BOUND + SUBNORMAL_FLUSH_THRESHOLD,
            "detected true peak {detected} exceeded L1 bound {}",
            max_hist_abs * PHASE_L1_UPPER_BOUND
        );
        detected
    }
}

/// Running sample peak and true peak of one channel.
#[derive(Debug, Clone, Default)]
pub struct TruePeakTracker {
    interpolator: TruePeakInterpolator,
    true_peak: f32,
    sample_peak: f32,
}

impl TruePeakTracker {
    /// Creates a tracker with silent history.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            interpolator: TruePeakInterpolator::new(),
            true_peak: 0.0,
            sample_peak: 0.0,
        }
    }

    /// Forgets the history and the peaks.
    pub const fn reset(&mut self) {
        *self = Self::new();
    }

    /// Measures one sample.
    #[inline]
    pub fn push(&mut self, sample: f32) {
        self.true_peak = self.true_peak.max(
            self.interpolator
                .push_with_threshold(sample, self.true_peak),
        );
        self.sample_peak = self.sample_peak.max(sample.abs());
    }

    /// Largest absolute sample so far.
    #[must_use]
    pub const fn sample_peak(&self) -> f32 {
        self.sample_peak
    }

    /// True peak so far, including the inter-sample points after the newest sample (as if
    /// the signal ended with silence). Does not disturb the running state.
    #[must_use]
    pub fn flushed_true_peak(&self) -> f32 {
        let mut interpolator = self.interpolator.clone();
        (0..TRUE_PEAK_LATENCY_SAMPLES).fold(self.true_peak, |peak, _| {
            peak.max(interpolator.push_with_threshold(0.0, peak))
        })
    }
}

/// True peak of an interleaved block, continuing one interpolator per channel.
///
/// The channel count is `detectors.len()`; trailing partial frames are ignored.
pub fn interleaved_true_peak(samples: &[f32], detectors: &mut [TruePeakInterpolator]) -> f32 {
    if detectors.is_empty() {
        return 0.0;
    }
    let mut peak = 0.0_f32;
    for frame in samples.chunks_exact(detectors.len()) {
        for (&sample, detector) in frame.iter().zip(detectors.iter_mut()) {
            peak = peak.max(detector.push_with_threshold(sample, peak));
        }
    }
    peak
}

/// True peak of one channel of an interleaved block that is silent outside the block.
#[must_use]
pub fn isolated_channel_true_peak(samples: &[f32], channels: usize, channel: usize) -> f32 {
    let mut detector = TruePeakInterpolator::new();
    let block_peak = samples
        .iter()
        .skip(channel)
        .step_by(channels.max(1))
        .fold(0.0_f32, |peak, &sample| {
            peak.max(detector.push_with_threshold(sample, peak))
        });
    (0..TRUE_PEAK_LATENCY_SAMPLES).fold(block_peak, |peak, _| {
        peak.max(detector.push_with_threshold(0.0, peak))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_RATE: f32 = 44_100.0;
    const SETTLE_SAMPLES: usize = 4 * TRUE_PEAK_TAPS;
    const TEST_SAMPLES: usize = 8_192;

    /// Peak the interpolator reports for a unit sine at `frequency` and starting `phase`.
    fn measured_sine_peak(frequency: f32, phase: f32) -> f32 {
        let mut interpolator = TruePeakInterpolator::new();
        let step = core::f32::consts::TAU * frequency / SAMPLE_RATE;
        (0..TEST_SAMPLES)
            .map(|i| interpolator.push(libm::sinf(phase + step * i as f32)))
            .skip(SETTLE_SAMPLES)
            .fold(0.0, f32::max)
    }

    #[test]
    fn phases_are_dc_normalised() {
        for phase in &TRUE_PEAK_PHASES {
            let sum: f32 = phase.iter().sum();
            assert!((sum - 1.0).abs() < 1e-5, "phase DC gain {sum}");
        }
    }

    #[test]
    fn midpoint_phase_is_symmetric() {
        let midpoint = &TRUE_PEAK_PHASES[INTERPOLATED_PHASES / 2];
        for tap in 0..TRUE_PEAK_TAPS {
            let mirrored = midpoint[TRUE_PEAK_TAPS - 1 - tap];
            assert!(
                (midpoint[tap] - mirrored).abs() < 1e-6,
                "tap {tap} asymmetric"
            );
        }
    }

    /// A worst-case-phase sine whose samples straddle the crest must read within 0.1 dB of
    /// its true amplitude across the audible band; cubic or short-sinc estimators fail this
    /// above ~12 kHz by up to ~0.7 dB.
    #[test]
    fn reads_inter_sample_peaks_accurately_up_to_eighteen_khz() {
        const MAX_ERROR_DB: f32 = 0.1;
        for frequency in [1_000.0, 5_512.5, 11_025.0, 15_000.0, 18_000.0] {
            let step = core::f32::consts::TAU * frequency / SAMPLE_RATE;
            // Start half a sample before the crest so no native sample lands on it.
            let phase = core::f32::consts::FRAC_PI_2 - 0.5 * step;
            let peak = measured_sine_peak(frequency, phase);
            let error_db = 20.0 * libm::log10f(peak);
            assert!(
                error_db.abs() < MAX_ERROR_DB,
                "{frequency} Hz read {error_db:+.3} dB from the true peak"
            );
        }
    }

    #[test]
    fn native_sample_is_reported_without_latency() {
        let mut interpolator = TruePeakInterpolator::new();
        assert!((interpolator.push(0.75) - 0.75).abs() < f32::EPSILON);
    }

    #[test]
    fn l1_bound_skip_is_bit_exact_with_unconditional_fir_on_multitone_and_transients() {
        for phase in &TRUE_PEAK_PHASES {
            let exact_l1: f32 = phase.iter().map(|c| c.abs()).sum();
            assert!(
                MAX_PHASE_L1_GAIN + 1e-6 >= exact_l1,
                "MAX_PHASE_L1_GAIN {MAX_PHASE_L1_GAIN} < exact phase L1 {exact_l1}"
            );
            assert!(
                PHASE_L1_UPPER_BOUND >= exact_l1 * 1.25,
                "PHASE_L1_UPPER_BOUND {PHASE_L1_UPPER_BOUND} must cover 1.25x parabolic gain over {exact_l1}"
            );
        }

        let len = 8_192usize;
        let mut signal = alloc::vec::Vec::with_capacity(len);
        for i in 0..len {
            let t = i as f32 / SAMPLE_RATE;
            let multitone = 0.35 * libm::sinf(core::f32::consts::TAU * 997.0 * t)
                + 0.28 * libm::sinf(core::f32::consts::TAU * 7_310.0 * t + 0.7)
                + 0.22 * libm::sinf(core::f32::consts::TAU * 16_450.0 * t + 1.3);
            let transient = if i == 512 || i == 513 {
                0.95
            } else if (2_000..2_512).contains(&i) {
                0.0
            } else {
                multitone * (1.0 - 0.6 * (i as f32 / len as f32))
            };
            signal.push(transient);
        }

        // Compare chunked block true-peak tracking (with L1 skip + silent skip) against
        // unconditional push(sample) (threshold = 0.0) on every single sample.
        let mut ref_det = TruePeakInterpolator::new();
        let mut opt_det = TruePeakInterpolator::new();
        for chunk in signal.chunks(256) {
            let ref_blk_peak = chunk.iter().fold(0.0_f32, |pk, &s| {
                pk.max(ref_det.push_with_threshold(s, 0.0))
            });
            let opt_blk_peak = interleaved_true_peak(chunk, core::slice::from_mut(&mut opt_det));
            let db_diff = (20.0 * libm::log10f(opt_blk_peak.max(1e-20))
                - 20.0 * libm::log10f(ref_blk_peak.max(1e-20)))
            .abs();
            assert_eq!(
                opt_blk_peak.to_bits(),
                ref_blk_peak.to_bits(),
                "L1-skipped block peak {opt_blk_peak:.8} != unconditional FIR peak {ref_blk_peak:.8} ({db_diff:.6} dBTP)"
            );
        }

        let mut silent_det = TruePeakInterpolator::new();
        assert!(silent_det.is_silent());
        assert_eq!(silent_det.push(0.0).to_bits(), 0.0_f32.to_bits());
        assert!(silent_det.is_silent());
    }
}
