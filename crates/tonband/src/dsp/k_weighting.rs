//! Shared ITU-R BS.1770 / EBU R128 K-weighting filter.
//!
//! Loudness measurement (LUFS) requires the signal to be pre-filtered with the
//! two-stage **K-weighting** filter defined by ITU-R BS.1770:
//!
//! 1. **Stage 1** — a high-shelf "head" pre-filter that models the acoustic
//!    effect of a listener's head.
//! 2. **Stage 2** — the "RLB" (Revised Low-frequency B-curve) high-pass filter.
//!
//! The digital biquad coefficients depend on the sample rate. Historically the
//! engine hard-coded coefficients for 48 kHz only, which biases loudness readings
//! at any other rate (the CLI renders at 44.1 kHz by default). This module
//! computes the coefficients for an **arbitrary sample rate** from the analog
//! prototype via the bilinear transform, and provides a small stateful
//! [`KWeightingFilter`] so every consumer (in-graph metering and offline
//! analysis) shares one correct implementation (DRY).
//!
//! All computation is `#![no_std]`-safe and pure `f32`: it uses `libm::tanf`
//! with precomputed BS.1770 high-shelf gain constants so Cortex-M33 hardware
//! single-precision FPU executes coefficient updates with zero soft-float calls.

/// Stage-1 high-shelf centre frequency (Hz), analog prototype (BS.1770).
const STAGE1_F0: f32 = 1_681.974_5;
/// Precomputed Stage-1 high-shelf linear gain `10^(3.999843853973347 / 20)` (BS.1770).
const STAGE1_VH: f32 = 1.584_864_7;
/// Precomputed Stage-1 shelf mid-gain `STAGE1_VH^0.4996667741545416` (BS.1770).
const STAGE1_VB: f32 = 1.258_720_9;
/// Inverse of Stage-1 high-shelf Q (`1 / 0.7071752369554196`, BS.1770).
const STAGE1_INV_Q: f32 = 1.0 / 0.707_175_25;

/// Stage-2 RLB high-pass centre frequency (Hz), analog prototype (BS.1770).
const STAGE2_F0: f32 = 38.135_47;
/// Inverse of Stage-2 RLB high-pass Q (`1 / 0.5003270373238773`, BS.1770).
const STAGE2_INV_Q: f32 = 1.0 / 0.500_327_05;
/// Default fallback sample rate when caller supplies non-finite or `<= 0` Hz.
const DEFAULT_K_WEIGHTING_SAMPLE_RATE_HZ: f32 = 48_000.0;

/// Denormalized-state flush threshold, matching other engine biquads.
const DENORMAL_THRESHOLD: f32 = 1e-25;

/// Coefficients for a single normalized biquad section (denominator `a0 = 1`).
///
/// The difference equation is
/// `y[n] = b0·x[n] + b1·x[n-1] + b2·x[n-2] − a1·y[n-1] − a2·y[n-2]`,
/// i.e. `a1`/`a2` are the *signed* normalized denominator coefficients (matching
/// the ITU reference tables, where `a1` is negative for these filters).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KWeightingCoeffs {
    /// Feedforward coefficient for `x[n]`.
    pub b0: f32,
    /// Feedforward coefficient for `x[n-1]`.
    pub b1: f32,
    /// Feedforward coefficient for `x[n-2]`.
    pub b2: f32,
    /// Signed feedback coefficient for `y[n-1]`.
    pub a1: f32,
    /// Signed feedback coefficient for `y[n-2]`.
    pub a2: f32,
}

impl Default for KWeightingCoeffs {
    /// Identity (passthrough) coefficients.
    fn default() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }
}

/// Computes the stage-1 high-shelf K-weighting biquad coefficients for `fs` Hz in pure `f32`.
fn stage1_coeffs(fs: f32) -> KWeightingCoeffs {
    let k = crate::fast_math::tan_svf_f32(core::f32::consts::PI * STAGE1_F0 / fs);
    let k2 = k * k;
    let k_over_q = k * STAGE1_INV_Q;
    let inv_a0 = 1.0 / (1.0 + k_over_q + k2);
    let vb_k_over_q = STAGE1_VB * k_over_q;
    KWeightingCoeffs {
        b0: (STAGE1_VH + vb_k_over_q + k2) * inv_a0,
        b1: (2.0 * (k2 - STAGE1_VH)) * inv_a0,
        b2: (STAGE1_VH - vb_k_over_q + k2) * inv_a0,
        a1: (2.0 * (k2 - 1.0)) * inv_a0,
        a2: (1.0 - k_over_q + k2) * inv_a0,
    }
}

/// Computes the stage-2 RLB high-pass K-weighting biquad coefficients for `fs` Hz in pure `f32`.
fn stage2_coeffs(fs: f32) -> KWeightingCoeffs {
    let k = crate::fast_math::tan_svf_f32(core::f32::consts::PI * STAGE2_F0 / fs);
    let k2 = k * k;
    let k_over_q = k * STAGE2_INV_Q;
    let inv_den = 1.0 / (1.0 + k_over_q + k2);
    KWeightingCoeffs {
        b0: 1.0,
        b1: -2.0,
        b2: 1.0,
        a1: (2.0 * (k2 - 1.0)) * inv_den,
        a2: (1.0 - k_over_q + k2) * inv_den,
    }
}

/// Computes the full two-stage K-weighting biquad coefficients for `sample_rate`.
///
/// Returns `(stage1, stage2)` where `stage1` is the high-shelf pre-filter and
/// `stage2` is the RLB high-pass. Non-finite or non-positive sample rates fall
/// back to 48 kHz to keep the returned coefficients valid and stable.
#[must_use]
pub fn k_weighting_coeffs(sample_rate: f32) -> (KWeightingCoeffs, KWeightingCoeffs) {
    let fs = if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate
    } else {
        DEFAULT_K_WEIGHTING_SAMPLE_RATE_HZ
    };
    (stage1_coeffs(fs), stage2_coeffs(fs))
}

/// A stateful, single-channel two-stage K-weighting filter (BS.1770).
///
/// Construct with [`KWeightingFilter::new`] for a given sample rate, feed samples
/// through [`KWeightingFilter::process`], and reset history with
/// [`KWeightingFilter::reset`]. Use [`KWeightingFilter::set_sample_rate`] to
/// recompute coefficients when the rate changes (cheap no-op if unchanged).
#[derive(Debug, Clone)]
pub struct KWeightingFilter {
    stage1: KWeightingCoeffs,
    stage2: KWeightingCoeffs,
    sample_rate: f32,
    // Stage-1 delay line.
    s1_x1: f32,
    s1_x2: f32,
    s1_y1: f32,
    s1_y2: f32,
    // Stage-2 delay line.
    s2_x1: f32,
    s2_x2: f32,
    s2_y1: f32,
    s2_y2: f32,
}

impl Default for KWeightingFilter {
    /// Creates a filter initialized for 48 kHz with cleared history.
    fn default() -> Self {
        Self::new(48_000.0)
    }
}

impl KWeightingFilter {
    /// Creates a K-weighting filter with coefficients computed for `sample_rate`.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let (stage1, stage2) = k_weighting_coeffs(sample_rate);
        Self {
            stage1,
            stage2,
            sample_rate,
            s1_x1: 0.0,
            s1_x2: 0.0,
            s1_y1: 0.0,
            s1_y2: 0.0,
            s2_x1: 0.0,
            s2_x2: 0.0,
            s2_y1: 0.0,
            s2_y2: 0.0,
        }
    }

    /// Recomputes coefficients for `sample_rate` if it differs from the current
    /// rate. Filter history is preserved so this is safe to call every block.
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        if sample_rate != self.sample_rate {
            let (stage1, stage2) = k_weighting_coeffs(sample_rate);
            self.stage1 = stage1;
            self.stage2 = stage2;
            self.sample_rate = sample_rate;
        }
    }

    /// Clears the filter's internal delay lines without changing coefficients.
    pub const fn reset(&mut self) {
        self.s1_x1 = 0.0;
        self.s1_x2 = 0.0;
        self.s1_y1 = 0.0;
        self.s1_y2 = 0.0;
        self.s2_x1 = 0.0;
        self.s2_x2 = 0.0;
        self.s2_y1 = 0.0;
        self.s2_y2 = 0.0;
    }

    /// Filters one sample through both K-weighting stages and returns the result.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        // Stage 1: high-shelf pre-filter.
        let y1 = self.stage1.b0 * x + self.stage1.b1 * self.s1_x1 + self.stage1.b2 * self.s1_x2
            - self.stage1.a1 * self.s1_y1
            - self.stage1.a2 * self.s1_y2;
        self.s1_x2 = self.s1_x1;
        self.s1_x1 = x;
        self.s1_y2 = self.s1_y1;
        self.s1_y1 = flush_denormal(y1);

        // Stage 2: RLB high-pass.
        let y2 = self.stage2.b0 * y1 + self.stage2.b1 * self.s2_x1 + self.stage2.b2 * self.s2_x2
            - self.stage2.a1 * self.s2_y1
            - self.stage2.a2 * self.s2_y2;
        self.s2_x2 = self.s2_x1;
        self.s2_x1 = y1;
        self.s2_y2 = self.s2_y1;
        self.s2_y1 = flush_denormal(y2);

        y2
    }
}

/// Flushes tiny values to zero to prevent denormal-number CPU stalls.
#[inline]
fn flush_denormal(v: f32) -> f32 {
    if v.abs() < DENORMAL_THRESHOLD { 0.0 } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Canonical 48 kHz stage-1 reference coefficients (ITU-R BS.1770 / pyloudnorm).
    const REF_48K_S1: KWeightingCoeffs = KWeightingCoeffs {
        b0: 1.535_124_9,
        b1: -2.691_696_2,
        b2: 1.198_392_9,
        a1: -1.690_659_3,
        a2: 0.732_480_8,
    };
    /// Canonical 48 kHz stage-2 reference coefficients (ITU-R BS.1770).
    const REF_48K_S2: KWeightingCoeffs = KWeightingCoeffs {
        b0: 1.0,
        b1: -2.0,
        b2: 1.0,
        a1: -1.990_047_5,
        a2: 0.990_072_25,
    };

    fn assert_close(a: f32, b: f32, tol: f32, what: &str) {
        assert!(
            (a - b).abs() <= tol,
            "{what}: got {a}, expected {b} (tol {tol})"
        );
    }

    fn assert_coeffs_close(got: KWeightingCoeffs, want: KWeightingCoeffs, tol: f32, what: &str) {
        assert_close(got.b0, want.b0, tol, what);
        assert_close(got.b1, want.b1, tol, what);
        assert_close(got.b2, want.b2, tol, what);
        assert_close(got.a1, want.a1, tol, what);
        assert_close(got.a2, want.a2, tol, what);
    }

    #[test]
    fn coeffs_match_canonical_48k_reference() {
        let (s1, s2) = k_weighting_coeffs(48_000.0);
        assert_coeffs_close(s1, REF_48K_S1, 1e-5, "stage1@48k");
        assert_coeffs_close(s2, REF_48K_S2, 1e-5, "stage2@48k");
    }

    #[test]
    fn coeffs_correct_at_44100() {
        // Reference values computed independently (findings §PART 3).
        let expected_s1 = KWeightingCoeffs {
            b0: 1.531_03,
            b1: -2.651_40,
            b2: 1.169_08,
            a1: -1.663_66,
            a2: 0.712_65,
        };
        let (s1, s2) = k_weighting_coeffs(44_100.0);
        assert_coeffs_close(s1, expected_s1, 1e-3, "stage1@44.1k");
        // Stage-2 numerator is always the ideal differentiator [1, -2, 1].
        assert_close(s2.b0, 1.0, 1e-6, "stage2@44.1k b0");
        assert_close(s2.b1, -2.0, 1e-6, "stage2@44.1k b1");
        assert_close(s2.b2, 1.0, 1e-6, "stage2@44.1k b2");
        assert_close(s2.a1, -1.989_18, 1e-3, "stage2@44.1k a1");
        assert_close(s2.a2, 0.989_20, 1e-3, "stage2@44.1k a2");
    }

    #[test]
    fn coeffs_are_sample_rate_dependent() {
        // Proves the coefficients actually change with sample rate (the bug fix).
        let (s1_48, _) = k_weighting_coeffs(48_000.0);
        let (s1_44, _) = k_weighting_coeffs(44_100.0);
        assert!(
            (s1_48.a1 - s1_44.a1).abs() > 1e-3,
            "stage-1 a1 should differ between 48k and 44.1k"
        );
    }

    #[test]
    fn invalid_sample_rate_falls_back_to_48k() {
        let (s1_bad, _) = k_weighting_coeffs(0.0);
        assert_coeffs_close(s1_bad, REF_48K_S1, 1e-5, "stage1 fallback");
        let (s1_nan, _) = k_weighting_coeffs(f32::NAN);
        assert_coeffs_close(s1_nan, REF_48K_S1, 1e-5, "stage1 nan fallback");
    }

    #[test]
    fn filter_set_sample_rate_updates_coeffs() {
        let mut f = KWeightingFilter::new(48_000.0);
        let before = f.stage1;
        f.set_sample_rate(44_100.0);
        assert!(
            before != f.stage1,
            "coeffs should change after set_sample_rate"
        );
        // No-op path: setting the same rate keeps coeffs identical.
        let same = f.stage1;
        f.set_sample_rate(44_100.0);
        assert_eq!(same, f.stage1);
    }

    #[test]
    fn filter_is_high_pass_removes_dc() {
        // A DC input should be strongly attenuated by the RLB high-pass stage.
        let mut f = KWeightingFilter::new(48_000.0);
        let mut last = 0.0;
        for _ in 0..48_000 {
            last = f.process(1.0);
        }
        assert!(last.abs() < 0.05, "DC should be attenuated, got {last}");
    }

    #[test]
    fn filter_reset_clears_state() {
        let mut f = KWeightingFilter::new(48_000.0);
        for _ in 0..100 {
            let sample = f.process(0.5);
            assert!(sample.is_finite());
        }
        f.reset();
        // First sample after reset equals b0 * x (no history contribution).
        let y = f.process(1.0);
        assert_close(y, f.stage1.b0, 1e-6, "post-reset first sample");
    }

    #[test]
    fn f32_coeffs_match_itu_bs1770_f64_reference_and_frequency_response() {
        const RATES: [f64; 4] = [44_100.0, 48_000.0, 96_000.0, 192_000.0];
        for fs in RATES {
            let (s1, s2) = k_weighting_coeffs(fs as f32);
            // Reference f64 bilinear transform from ITU-R BS.1770-4 analog prototype.
            let vh = libm::pow(10.0, 3.999_843_853_973_347 / 20.0);
            let vb = libm::pow(vh, 0.499_666_774_154_541_6);
            let k1 = libm::tan(core::f64::consts::PI * 1_681.974_450_955_533 / fs);
            let q1 = 0.707_175_236_955_419_6;
            let a0_1 = 1.0 + k1 / q1 + k1 * k1;
            let ref_s1 = KWeightingCoeffs {
                b0: ((vh + vb * k1 / q1 + k1 * k1) / a0_1) as f32,
                b1: (2.0 * (k1 * k1 - vh) / a0_1) as f32,
                b2: ((vh - vb * k1 / q1 + k1 * k1) / a0_1) as f32,
                a1: (2.0 * (k1 * k1 - 1.0) / a0_1) as f32,
                a2: ((1.0 - k1 / q1 + k1 * k1) / a0_1) as f32,
            };
            let k2 = libm::tan(core::f64::consts::PI * 38.135_470_876_024_44 / fs);
            let q2 = 0.500_327_037_323_877_3;
            let den2 = 1.0 + k2 / q2 + k2 * k2;
            let ref_s2 = KWeightingCoeffs {
                b0: 1.0,
                b1: -2.0,
                b2: 1.0,
                a1: (2.0 * (k2 * k2 - 1.0) / den2) as f32,
                a2: ((1.0 - k2 / q2 + k2 * k2) / den2) as f32,
            };
            assert_coeffs_close(s1, ref_s1, 1e-5, "stage1 f32 vs f64 BS.1770");
            assert_coeffs_close(s2, ref_s2, 1e-5, "stage2 f32 vs f64 BS.1770");
        }

        // Verify steady-state BS.1770-4 K-weighting magnitude at 48 kHz:
        // ~0 dB at 1 kHz (+0.69 dB shelf slope) and ~+4.0 dB at 10 kHz.
        let measure_db = |freq_hz: f32| -> f32 {
            let mut filter = KWeightingFilter::new(48_000.0);
            let omega = 2.0 * core::f32::consts::PI * freq_hz / 48_000.0;
            let mut sum_sq = 0.0_f64;
            let settle = 4_800_usize;
            let window = 4_800_usize;
            for n in 0..(settle + window) {
                let x = libm::sinf(omega * n as f32);
                let y = filter.process(x);
                if n >= settle {
                    sum_sq += f64::from(y) * f64::from(y);
                }
            }
            let rms = libm::sqrt(sum_sq / window as f64);
            (20.0 * libm::log10(rms / core::f64::consts::FRAC_1_SQRT_2)) as f32
        };
        let gain_1k_db = measure_db(1_000.0);
        let gain_10k_db = measure_db(10_000.0);
        assert!(
            (gain_1k_db - 0.69).abs() < 0.05,
            "1 kHz K-weighting gain should be ~+0.69 dB, got {gain_1k_db:.3} dB"
        );
        assert!(
            (gain_10k_db - 4.0).abs() < 0.15,
            "10 kHz K-weighting high-shelf should be ~+4.0 dB, got {gain_10k_db:.3} dB"
        );
    }
}
